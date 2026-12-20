use crate::{ChangeDecoder, ChangeEvent};

#[cfg(not(target_family = "wasm"))]
mod feed {
    use super::{ChangeDecoder, ChangeEvent};
    use crate::{EditClient, EditError, request_error};
    use std::io::{BufRead, BufReader, Read};
    use std::time::Duration;

    /// One long-lived subscription. `next_event` blocks until the host sends an event
    /// or a keep-alive; callers run it on a worker thread.
    pub struct ChangeFeed {
        source: BufReader<Box<dyn Read + Send>>,
        decoder: ChangeDecoder,
    }

    impl ChangeFeed {
        pub fn next_event(&mut self) -> Result<ChangeEvent, EditError> {
            loop {
                let available = self.source.fill_buf().map_err(|_| EditError::Transport)?;
                if available.is_empty() {
                    return Err(EditError::Transport);
                }
                let length = available
                    .iter()
                    .position(|byte| *byte == b'\n')
                    .map_or(available.len(), |index| index + 1);
                let mut event = None;
                self.decoder
                    .push(&available[..length], |decoded| event = Some(decoded))?;
                self.source.consume(length);
                if let Some(event) = event {
                    return Ok(event);
                }
            }
        }
    }

    impl EditClient {
        /// Reconnect after `after`, asking the host to replay every retained
        /// event this client has not applied yet. The event body is
        /// text/event-stream; exactly one content type is required so an
        /// ordinary JSON response can never be mistaken for a subscription.
        pub fn subscribe_changes_from(&self, after: Option<u64>) -> Result<ChangeFeed, EditError> {
            let config = ureq::Agent::config_builder()
                .proxy(None)
                .max_redirects(0)
                .timeout_global(None)
                .timeout_recv_response(Some(Duration::from_secs(15)))
                .build();
            let http: ureq::Agent = config.into();
            let url = format!("{}/navigation/events", self.origin());
            let request = self.authorize(http.get(url));
            let request = match after {
                Some(after) => request.header("Last-Event-ID", after.to_string()),
                None => request,
            };
            let response = request.call().map_err(request_error)?;
            let mut types = response
                .headers()
                .get_all("Content-Type")
                .iter()
                .filter(|value| value.to_str().ok() == Some("text/event-stream"));
            if types.next().is_none() || types.next().is_some() {
                return Err(EditError::Transport);
            }
            let source: Box<dyn Read + Send> = Box::new(response.into_body().into_reader());
            Ok(ChangeFeed {
                source: BufReader::new(source),
                decoder: ChangeDecoder::default(),
            })
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::io::Cursor;

        fn feed(bytes: &[u8]) -> ChangeFeed {
            ChangeFeed {
                source: BufReader::new(Box::new(Cursor::new(bytes.to_vec()))),
                decoder: ChangeDecoder::default(),
            }
        }

        #[test]
        fn one_event_is_returned_before_a_padded_tail_arrives() {
            let event = ChangeEvent {
                seq: 7,
                board_id: uuid::Uuid::from_u128(1),
                item_id: uuid::Uuid::from_u128(2),
                kind: crate::ChangeKind::ItemRenamed,
                cell: None,
            };
            let mut bytes = format!(
                "event: change\ndata: {}\n\n:",
                serde_json::to_string(&event).unwrap()
            )
            .into_bytes();
            bytes.resize(9000, b' ');
            let mut feed = feed(&bytes);
            assert_eq!(feed.next_event().unwrap(), event);
        }

        #[test]
        fn comments_and_multiline_data_are_ignored_and_joined() {
            let mut feed = feed(b": keep-alive\n\ndata: {\"seq\":3,\"board_id\":\ndata: \"00000000-0000-0000-0000-000000000001\",\"item_id\":\"00000000-0000-0000-0000-000000000002\",\"kind\":\"item_renamed\"}\n\n");
            let event = feed.next_event().unwrap();
            assert_eq!(event.seq, 3);
            assert_eq!(event.kind, crate::ChangeKind::ItemRenamed);
        }

        #[test]
        fn profile_events_decode_across_browser_chunk_boundaries() {
            let event = ChangeEvent {
                seq: 9,
                board_id: uuid::Uuid::nil(),
                item_id: uuid::Uuid::nil(),
                kind: crate::ChangeKind::ProfileTitleChanged,
                cell: None,
            };
            let frame = format!(
                "event: change\r\ndata: {}\r\n\r\n",
                serde_json::to_string(&event).unwrap()
            );
            let mut decoder = ChangeDecoder::default();
            let mut accepted = Vec::new();
            for chunk in frame.as_bytes().chunks(7) {
                decoder.push(chunk, |event| accepted.push(event)).unwrap();
            }
            assert_eq!(accepted, [event]);
        }

        #[test]
        fn a_closed_stream_is_a_transport_failure() {
            let mut feed = feed(b"event: change\ndata: {\"seq\"");
            assert_eq!(feed.next_event(), Err(EditError::Transport));
        }
    }
}

#[cfg(not(target_family = "wasm"))]
pub use feed::ChangeFeed;
