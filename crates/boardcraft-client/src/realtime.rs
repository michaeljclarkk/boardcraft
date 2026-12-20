use crate::{ChangeDecoder, ChangeEvent};

#[cfg(not(target_family = "wasm"))]
mod reconnect {
    use crate::{ChangeEvent, EditClient, EditError};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    /// What happens after a failed connection or a dropped change stream.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum ReconnectAction {
        /// Wait, then subscribe again from the last applied sequence.
        Retry(Duration),
        /// The host rejected the session: stop and ask for sign-in.
        SignIn,
    }

    /// Reconnect state for one change-feed worker. The shell owns the thread,
    /// its stop signal and event delivery; this state owns where to resume and
    /// what a failed connection or dropped stream means.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Reconnect {
        after: Option<u64>,
    }

    impl Reconnect {
        /// Pause after a failed connection or dropped stream before retrying.
        pub const RETRY_DELAY: Duration = Duration::from_secs(1);

        pub const fn new() -> Self {
            Self { after: None }
        }

        /// The sequence the next subscription resumes after, if any.
        pub const fn after(&self) -> Option<u64> {
            self.after
        }

        /// Record an accepted event before handing it to the UI. A later
        /// reconnect asks the host to replay everything after this sequence.
        pub fn applied(&mut self, seq: u64) {
            self.after = Some(seq);
        }

        /// Decide the outcome of a failed connection or dropped stream.
        pub fn failed(&self, error: &EditError) -> ReconnectAction {
            if matches!(error, EditError::SessionRejected) {
                ReconnectAction::SignIn
            } else {
                ReconnectAction::Retry(Self::RETRY_DELAY)
            }
        }
    }

    /// Follow `client`'s change feed on the calling worker thread.
    ///
    /// Each subscription resumes after the last applied sequence. A dropped
    /// stream or failed connection retries after [`Reconnect::RETRY_DELAY`];
    /// a rejected session calls `rejected` once and returns. `on_event`
    /// returning `false`, or the shell raising `stop`, ends the worker without
    /// reporting a rejection.
    pub fn follow_changes(
        client: &EditClient,
        stop: &AtomicBool,
        mut on_event: impl FnMut(ChangeEvent) -> bool,
        mut rejected: impl FnMut(),
    ) {
        let mut reconnect = Reconnect::new();
        while !stop.load(Ordering::Relaxed) {
            let action = match client.subscribe_changes_from(reconnect.after()) {
                Ok(mut feed) => loop {
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    match feed.next_event() {
                        Ok(event) => {
                            reconnect.applied(event.seq);
                            if !on_event(event) {
                                return;
                            }
                        }
                        Err(error) => break reconnect.failed(&error),
                    }
                },
                Err(error) => reconnect.failed(&error),
            };
            match action {
                ReconnectAction::SignIn => {
                    rejected();
                    return;
                }
                ReconnectAction::Retry(delay) => std::thread::sleep(delay),
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn reconnect_resumes_after_the_last_applied_event() {
            let mut reconnect = Reconnect::new();
            assert_eq!(reconnect.after(), None);
            reconnect.applied(7);
            assert_eq!(reconnect.after(), Some(7));
            reconnect.applied(9);
            assert_eq!(reconnect.after(), Some(9));
        }

        #[test]
        fn only_a_rejected_session_stops_for_sign_in() {
            let reconnect = Reconnect::new();
            assert_eq!(
                reconnect.failed(&EditError::SessionRejected),
                ReconnectAction::SignIn
            );
            for error in [
                EditError::Transport,
                EditError::Network,
                EditError::AccessUnavailable,
                EditError::HostFault,
            ] {
                assert_eq!(
                    reconnect.failed(&error),
                    ReconnectAction::Retry(Duration::from_secs(1))
                );
            }
        }

        #[test]
        fn reconnect_keeps_the_last_applied_sequence_across_failures() {
            let mut reconnect = Reconnect::new();
            reconnect.applied(12);
            for error in [EditError::Transport, EditError::Network] {
                assert_eq!(
                    reconnect.failed(&error),
                    ReconnectAction::Retry(Duration::from_secs(1))
                );
                assert_eq!(reconnect.after(), Some(12));
            }
        }

        #[test]
        fn a_stopped_worker_does_not_connect_or_report_rejection() {
            let stop = AtomicBool::new(true);
            let client = EditClient::new(0);
            let mut events = 0;
            let mut rejected = 0;
            follow_changes(
                &client,
                &stop,
                |_| {
                    events += 1;
                    true
                },
                || rejected += 1,
            );
            assert_eq!((events, rejected), (0, 0));
        }
    }
}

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

#[cfg(not(target_family = "wasm"))]
pub use reconnect::{Reconnect, ReconnectAction, follow_changes};
