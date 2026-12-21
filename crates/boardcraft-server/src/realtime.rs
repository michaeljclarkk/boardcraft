//! Accepted-change feed. The host assigns one sequence number under a lock,
//! retains a short history for a client that reconnects after a change, and
//! hands each connection its own reader. Only live, authorized readers receive
//! inline values. Replay contains hints so reconnects use current read access.
use crate::access;
use boardcraft_api::{CellValue, ChangeEvent, ChangeKind, SavedItem, TypedCell};
use boardcraft_board::{BoardId, ItemId, store::StoredItem};
use postgres::{Client, Transaction};
use std::collections::{HashSet, VecDeque};
use std::io::Read;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tiny_http::{Header, Method, Request, Response, StatusCode};
use uuid::Uuid;

const HISTORY: usize = 256;
pub(super) const HEARTBEAT: Duration = Duration::from_secs(10);
/// tiny_http's chunked encoder buffers 8 KiB before it writes. A padded
/// comment line after the event pushes the data line through immediately;
/// SSE readers ignore comment lines.
const FLUSH: usize = 9000;

struct State {
    seq: u64,
    history: VecDeque<(Option<Uuid>, ChangeEvent)>,
    subscribers: Vec<Subscriber>,
}

struct Subscriber {
    account: Uuid,
    /// Opaque session key, revalidated on every board event so revoking a
    /// session stops its feed as well as its requests.
    session: Option<Vec<u8>>,
    board_changes: bool,
    sender: Sender<ChangeEvent>,
}

fn receives(account: Uuid, board_changes: bool, recipient: Option<Uuid>) -> bool {
    recipient.map_or(board_changes, |recipient| recipient == account)
}

#[derive(Clone)]
pub(super) struct Hub {
    pub(super) plugins: Arc<crate::plugins::Registry>,
    pub(super) mail: Option<Arc<crate::conversations::mail::Addresses>>,
    pub(super) table_reads: Arc<boardcraft_board::views::TableReadCache>,
    /// Requests may read concurrently; accepted writes keep one execution lane.
    pub(super) mutations: Arc<Mutex<()>>,
    state: Arc<Mutex<State>>,
}

impl Hub {
    pub(super) fn new() -> Self {
        Self {
            plugins: Arc::default(),
            mail: None,
            table_reads: Arc::default(),
            mutations: Arc::new(Mutex::new(())),
            state: Arc::new(Mutex::new(State {
                seq: 0,
                history: VecDeque::with_capacity(HISTORY),
                subscribers: Vec::new(),
            })),
        }
    }

    /// Publish only after the transaction committed. A subscriber can never
    /// observe a change that the store rolled back.
    pub(super) fn publish_rename(&self, db: &mut Client, board: Uuid, item: Uuid) {
        self.publish_board(db, ChangeKind::ItemRenamed, board, item);
    }

    pub(super) fn publish_cell(
        &self,
        db: &mut Client,
        board: Uuid,
        cell: TypedCell,
        encoded_len: usize,
    ) {
        let item = cell.item_id;
        // Fit the event and envelope in the first 8 KiB SSE chunk. Only send
        // values whose representation is identical for all board readers.
        let inline = encoded_len <= 7 * 1024
            && matches!(
                cell.value,
                CellValue::Text(_)
                    | CellValue::LongText(_)
                    | CellValue::Status(_)
                    | CellValue::Number(_)
                    | CellValue::Rating(_)
                    | CellValue::ColorPicker(_)
                    | CellValue::Checkbox(_)
                    | CellValue::Date(_)
                    | CellValue::Link(_)
                    | CellValue::Email(_)
                    | CellValue::Phone(_)
                    | CellValue::Hour(_)
                    | CellValue::Country(_)
                    | CellValue::Week(_)
                    | CellValue::Location(_)
                    | CellValue::Timeline(_)
                    | CellValue::WorldClock(_)
                    | CellValue::Dropdown(_)
                    | CellValue::Tags(_)
            );
        self.board_change(
            db,
            ChangeKind::CellChanged,
            board,
            item,
            inline.then_some(cell),
        );
    }

    pub(super) fn publish_board(&self, db: &mut Client, kind: ChangeKind, board: Uuid, item: Uuid) {
        self.board_change(db, kind, board, item, None);
    }

    fn board_change(
        &self,
        db: &mut Client,
        kind: ChangeKind,
        board: Uuid,
        item: Uuid,
        cell: Option<TypedCell>,
    ) {
        let audience = access::board_audience(db, board).ok();
        if kind == ChangeKind::ItemRenamed
            && let Some(readers) = &audience
        {
            self.plugins.renamed(board, readers);
        }
        let sessions = self.session_digests();
        let live = access::live_session_digests(db, &sessions).ok();
        self.publish(
            None,
            kind,
            board,
            item,
            audience.as_ref(),
            live.as_ref(),
            cell,
        );
    }

    fn session_digests(&self) -> Vec<Vec<u8>> {
        let state = self.state.lock().expect("event hub");
        let mut sessions: Vec<_> = state
            .subscribers
            .iter()
            .filter_map(|subscriber| subscriber.session.clone())
            .collect();
        sessions.sort_unstable();
        sessions.dedup();
        sessions
    }

    pub(super) fn notifications_changed(&self, account: Uuid, delivered: Option<Uuid>) {
        self.publish(
            Some(account),
            delivered.map_or(
                ChangeKind::NotificationsChanged,
                ChangeKind::NotificationDelivered,
            ),
            Uuid::nil(),
            Uuid::nil(),
            None,
            None,
            None,
        );
    }

    // A removed member is outside the board audience. Invalidate their
    // results without disclosing any former board or item identifiers.
    pub(super) fn publish_search_access(&self, recipient: Option<Uuid>) {
        self.publish(
            recipient,
            ChangeKind::BoardChanged,
            Uuid::nil(),
            Uuid::nil(),
            None,
            None,
            None,
        );
    }

    pub(super) fn publish_profile_title(&self, account: Uuid) {
        self.publish(
            Some(account),
            ChangeKind::ProfileTitleChanged,
            Uuid::nil(),
            Uuid::nil(),
            None,
            None,
            None,
        );
    }

    pub(super) fn publish_my_work_preferences(&self, account: Uuid) {
        self.publish(
            Some(account),
            ChangeKind::MyWorkPreferences,
            Uuid::nil(),
            Uuid::nil(),
            None,
            None,
            None,
        );
    }

    /// A person assigned a new item may not read its board, so their My Work
    /// screen gets its own invalidation. The board itself is published
    /// separately to every current reader.
    pub(super) fn publish_my_work_item(&self, account: Uuid) {
        self.publish(
            Some(account),
            ChangeKind::MyWorkPreferences,
            Uuid::nil(),
            Uuid::nil(),
            None,
            None,
            None,
        );
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "The event hub record carries explicit recipient, scope, board, item and cell data"
    )]
    fn publish(
        &self,
        recipient: Option<Uuid>,
        kind: ChangeKind,
        board_id: Uuid,
        item_id: Uuid,
        audience: Option<&HashSet<Uuid>>,
        live_sessions: Option<&HashSet<Vec<u8>>>,
        cell: Option<TypedCell>,
    ) {
        let mut state = self.state.lock().expect("event hub");
        state.seq += 1;
        let mut event = ChangeEvent {
            seq: state.seq,
            board_id,
            item_id,
            kind,
            cell: None,
        };
        // Reconnecting readers refresh receipts but must never alert for history.
        let mut replay = event.clone();
        if matches!(kind, ChangeKind::NotificationDelivered(_)) {
            replay.kind = ChangeKind::NotificationsChanged;
        }
        state.history.push_back((recipient, replay));
        // On either authorization lookup failure, publish only a hint.
        if audience.is_some() && live_sessions.is_some() {
            event.cell = cell;
        }
        while state.history.len() > HISTORY {
            state.history.pop_front();
        }
        state.subscribers.retain(|subscriber| {
            let recipient_ok = receives(subscriber.account, subscriber.board_changes, recipient);
            // A board event reaches only readers who may read the board now.
            let board_ok = recipient.is_some()
                || audience.is_none_or(|audience| audience.contains(&subscriber.account));
            let session_ok = live_sessions.is_none_or(|live| {
                subscriber
                    .session
                    .as_ref()
                    .is_none_or(|session| live.contains(session))
            });
            !(recipient_ok && board_ok && session_ok)
                || subscriber.sender.send(event.clone()).is_ok()
        });
    }

    fn subscribe(
        &self,
        account: Uuid,
        session: Option<Vec<u8>>,
        board_changes: bool,
        after: Option<u64>,
    ) -> (VecDeque<ChangeEvent>, Receiver<ChangeEvent>) {
        let (sender, receiver) = mpsc::channel();
        let mut state = self.state.lock().expect("event hub");
        state.subscribers.push(Subscriber {
            account,
            session,
            board_changes,
            sender,
        });
        let history = state
            .history
            .iter()
            .filter(|(recipient, event)| {
                receives(account, board_changes, *recipient)
                    && after.is_none_or(|after| event.seq > after)
            })
            .map(|(_, event)| event.clone())
            .collect();
        (history, receiver)
    }
}

/// Validate the bearer, register the reader, then hand the request to a thread.
/// The accept loop stays free to serve board requests while the feed is open.
pub(super) fn route(
    db: &mut Client,
    req: Request,
    path: &str,
    actor: Result<access::Actor, u16>,
    hub: &Hub,
    board_changes: bool,
) {
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    // A reconnecting client asks for everything after the last event it
    // applied.
    let after = last_event_id(&req);
    let session = match &actor {
        Ok(access::Actor::Session(token)) => Some(token.digest_bytes()),
        _ => None,
    };
    let status = match subscribe(db, req.method(), path, query, actor) {
        Ok(account) => {
            let (mut history, changes) = hub.subscribe(account, session, board_changes, after);
            stream(req, move || {
                if let Some(event) = history.pop_front() {
                    return Some(event_frame(&event));
                }
                match changes.recv_timeout(HEARTBEAT) {
                    Ok(event) => Some(event_frame(&event)),
                    Err(RecvTimeoutError::Timeout) => Some(comment_frame("keep-alive")),
                    Err(RecvTimeoutError::Disconnected) => None,
                }
            });
            return;
        }
        Err(status) => status,
    };
    let _ = req.respond(Response::empty(status));
}

/// A malformed cursor is not fatal: the client then receives the retained
/// history, which is at most one board's recent accepted changes.
fn last_event_id(req: &Request) -> Option<u64> {
    let mut values = req
        .headers()
        .iter()
        .filter(|header| header.field.equiv("Last-Event-ID"));
    let value = values.next()?.value.as_str().trim().parse().ok()?;
    values.next().is_none().then_some(value)
}

fn subscribe(
    db: &mut Client,
    method: &Method,
    path: &str,
    query: &str,
    actor: Result<access::Actor, u16>,
) -> Result<Uuid, u16> {
    if method != &Method::Get || path != "/navigation/events" || !query.is_empty() {
        return Err(404);
    }
    let actor = actor?;
    let mut tx = db.transaction().map_err(unavailable)?;
    let account = actor.resolve(&mut tx)?.id;
    tx.commit().map_err(unavailable)?;
    Ok(account)
}

pub(super) fn item_body(
    db: &mut Client,
    method: &Method,
    path: &str,
    query: &str,
    actor: Result<access::Actor, u16>,
) -> Result<Vec<u8>, u16> {
    if method != &Method::Get || !query.is_empty() {
        return Err(404);
    }
    let path: Vec<_> = path.split('/').collect();
    let ["", "navigation", "events", "items", board, item] = path.as_slice() else {
        return Err(404);
    };
    let board = BoardId::new(Uuid::parse_str(board).map_err(|_| 404u16)?).ok_or(404u16)?;
    let item = ItemId::new(Uuid::parse_str(item).map_err(|_| 404u16)?).ok_or(404u16)?;
    let actor = actor?;
    let mut tx = db.transaction().map_err(unavailable)?;
    let account = actor.resolve(&mut tx)?;
    access::authorize(&mut tx, &account, board, access::Operation::SelectedRead)?;
    let row = current_row(&mut tx, board, item)
        .map_err(unavailable)?
        .ok_or(404u16)?;
    tx.commit().map_err(unavailable)?;
    Ok(serde_json::to_vec(&SavedItem {
        group_id: None,
        id: row.id.as_uuid(),
        title: row.title,
        revision: row.revision,
        parent_item_id: row.parent_item_id,
        update_count: row.update_count,
    })
    .expect("serializable item"))
}

/// The same accepted-row predicate as the board read, scoped to one item so a
/// feed event never loads a whole table.
pub(super) fn current_row(
    tx: &mut Transaction<'_>,
    board: BoardId,
    item: ItemId,
) -> Result<Option<StoredItem>, postgres::Error> {
    tx.query_opt(
        "SELECT i.title,i.revision,i.parent_item_id,
                coalesce((SELECT count(*)::int FROM item_updates u WHERE u.board_id=i.board_id AND u.item_id=i.id AND u.parent_id IS NULL AND NOT u.deleted),0) FROM board_items i JOIN board_groups g
         ON (g.board_id,g.id)=(i.board_id,i.group_id)
         WHERE i.board_id=$1 AND i.id=$2 AND g.active AND i.state=0",
        &[&board.as_uuid(), &item.as_uuid()],
    )
    .map(|row| {
        row.map(|row| StoredItem {
            id: item,
            title: row.get(0),
            revision: row.get(1),
            parent_item_id: row.get(2),
            update_count: u32::try_from(row.get::<_, i32>(3)).unwrap_or(0),
        })
    })
}

fn unavailable(_: postgres::Error) -> u16 {
    503
}

pub(super) fn stream(req: Request, next: impl FnMut() -> Option<Vec<u8>> + Send + 'static) {
    let response = Response::new(
        StatusCode(200),
        vec![
            Header::from_bytes("Content-Type", "text/event-stream").expect("header"),
            Header::from_bytes("Cache-Control", "no-store").expect("header"),
        ],
        EventStream {
            next,
            buffer: comment_frame("connected"),
            position: 0,
        },
        None,
        None,
    );
    std::thread::spawn(move || {
        let _ = req.respond(response);
    });
}

struct EventStream<F> {
    next: F,
    buffer: Vec<u8>,
    position: usize,
}

impl<F: FnMut() -> Option<Vec<u8>>> Read for EventStream<F> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        if self.position == self.buffer.len() {
            let Some(frame) = (self.next)() else {
                return Ok(0);
            };
            self.buffer = frame;
            self.position = 0;
        }
        let count = (self.buffer.len() - self.position).min(out.len());
        out[..count].copy_from_slice(&self.buffer[self.position..self.position + count]);
        self.position += count;
        Ok(count)
    }
}

fn event_frame(event: &ChangeEvent) -> Vec<u8> {
    let body = serde_json::to_string(event).expect("serializable change");
    // The blank line ends the event before the padding starts, so the first
    // flushed chunk always contains a complete event. The id line lets a
    // reconnecting reader resume from exactly this sequence number.
    let mut frame = format!("id: {}\nevent: change\ndata: {body}\n\n:", event.seq).into_bytes();
    pad(&mut frame);
    frame.extend_from_slice(b"\n");
    frame
}

pub(super) fn comment_frame(text: &str) -> Vec<u8> {
    let mut frame = format!(": {text}\n:").into_bytes();
    pad(&mut frame);
    frame.extend_from_slice(b"\n");
    frame
}

pub(super) fn pad(frame: &mut Vec<u8>) {
    if frame.len() < FLUSH {
        frame.resize(FLUSH, b' ');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_is_bounded_and_distinct_per_subscriber() {
        let hub = Hub::new();
        for n in 0..(HISTORY + 3) {
            hub.publish(
                None,
                ChangeKind::BoardChanged,
                Uuid::nil(),
                Uuid::from_u128(n as u128),
                None,
                None,
                None,
            );
        }
        let (history, _receiver) = hub.subscribe(Uuid::nil(), None, true, None);
        assert_eq!(history.len(), HISTORY);
        assert_eq!(history.front().expect("oldest").item_id, Uuid::from_u128(3));
        assert_eq!(history.back().expect("newest").seq, (HISTORY + 3) as u64);
    }

    #[test]
    fn a_reconnecting_reader_resumes_after_the_last_applied_sequence() {
        let hub = Hub::new();
        for item in 1..=4 {
            hub.publish(
                None,
                ChangeKind::BoardChanged,
                Uuid::from_u128(9),
                Uuid::from_u128(item),
                None,
                None,
                None,
            );
        }
        let (history, _receiver) = hub.subscribe(Uuid::nil(), None, true, Some(2));
        let items: Vec<_> = history.iter().map(|event| event.item_id).collect();
        assert_eq!(items, [Uuid::from_u128(3), Uuid::from_u128(4)]);
    }

    #[test]
    fn a_board_event_reaches_only_current_readers() {
        let hub = Hub::new();
        let reader = Uuid::from_u128(1);
        let (_, live) = hub.subscribe(reader, None, true, None);
        let denied = HashSet::from([Uuid::from_u128(2)]);
        hub.publish(
            None,
            ChangeKind::BoardChanged,
            Uuid::from_u128(9),
            Uuid::from_u128(3),
            Some(&denied),
            None,
            None,
        );
        assert!(live.try_recv().is_err(), "lost access receives no hint");
        let allowed = HashSet::from([reader]);
        hub.publish(
            None,
            ChangeKind::BoardChanged,
            Uuid::from_u128(9),
            Uuid::from_u128(4),
            Some(&allowed),
            None,
            None,
        );
        assert_eq!(live.try_recv().unwrap().item_id, Uuid::from_u128(4));
    }

    #[test]
    fn live_cell_values_require_authorization_and_never_enter_replay() {
        let hub = Hub::new();
        let reader = Uuid::from_u128(1);
        let session = vec![1, 2, 3];
        let (_, live) = hub.subscribe(reader, Some(session.clone()), true, None);
        let (_, denied) = hub.subscribe(Uuid::from_u128(2), Some(session.clone()), true, None);
        let audience = HashSet::from([reader]);
        let active = HashSet::from([session]);
        let cell = TypedCell {
            item_id: Uuid::from_u128(3),
            column_id: Uuid::from_u128(4),
            revision: 7,
            value: CellValue::Text(Some("edited\nvalue".into())),
        };
        let publish = |sessions| {
            hub.publish(
                None,
                ChangeKind::CellChanged,
                Uuid::from_u128(9),
                cell.item_id,
                Some(&audience),
                sessions,
                Some(cell.clone()),
            )
        };
        publish(Some(&active));
        let frame = event_frame(&live.try_recv().unwrap());
        let mut decoded = Vec::new();
        let mut decoder = boardcraft_api::ChangeDecoder::default();
        for bytes in frame.chunks(7) {
            decoder.push(bytes, |event| decoded.push(event)).unwrap();
        }
        assert_eq!(decoded[0].cell.as_ref(), Some(&cell));
        assert!(denied.try_recv().is_err());
        publish(None);
        assert!(live.try_recv().unwrap().cell.is_none());
        let (history, _) = hub.subscribe(reader, None, true, Some(0));
        assert_eq!(history.len(), 2);
        assert!(history.iter().all(|event| event.cell.is_none()));
    }

    #[test]
    fn a_revoked_session_stops_receiving_board_hints() {
        let hub = Hub::new();
        let reader = Uuid::from_u128(1);
        let session = vec![7, 7, 7];
        let (_, live) = hub.subscribe(reader, Some(session.clone()), true, None);
        let audience = HashSet::from([reader]);
        let revoked = HashSet::new();
        hub.publish(
            None,
            ChangeKind::BoardChanged,
            Uuid::from_u128(9),
            Uuid::from_u128(3),
            Some(&audience),
            Some(&revoked),
            None,
        );
        assert!(live.try_recv().is_err(), "revoked session receives nothing");
        let active = HashSet::from([session]);
        hub.publish(
            None,
            ChangeKind::BoardChanged,
            Uuid::from_u128(9),
            Uuid::from_u128(4),
            Some(&audience),
            Some(&active),
            None,
        );
        assert_eq!(live.try_recv().unwrap().item_id, Uuid::from_u128(4));
    }

    #[test]
    fn notification_delivery_alerts_only_the_live_recipient() {
        let hub = Hub::new();
        let owner = Uuid::from_u128(1);
        let delivery = Uuid::from_u128(9);
        let (_, live) = hub.subscribe(owner, None, false, None);
        let (_, other) = hub.subscribe(Uuid::from_u128(2), None, true, None);
        hub.notifications_changed(owner, Some(delivery));
        hub.notifications_changed(owner, None);
        assert_eq!(
            live.try_recv().unwrap().kind,
            ChangeKind::NotificationDelivered(delivery)
        );
        assert_eq!(
            live.try_recv().unwrap().kind,
            ChangeKind::NotificationsChanged
        );
        assert!(other.try_recv().is_err());
        let (history, _) = hub.subscribe(owner, None, false, None);
        assert_eq!(history.len(), 2);
        assert!(
            history
                .iter()
                .all(|e| e.kind == ChangeKind::NotificationsChanged)
        );
    }

    #[test]
    fn search_access_refresh_reaches_only_the_changed_member_without_record_ids() {
        let hub = Hub::new();
        let member = Uuid::from_u128(1);
        let (_, live) = hub.subscribe(member, None, true, None);
        let (_, other) = hub.subscribe(Uuid::from_u128(2), None, true, None);
        hub.publish_search_access(Some(member));
        let event = live.try_recv().unwrap();
        assert!(matches!(event.kind, ChangeKind::BoardChanged));
        assert!(event.board_id.is_nil() && event.item_id.is_nil() && event.cell.is_none());
        assert!(other.try_recv().is_err());
    }

    #[test]
    fn profile_changes_are_only_delivered_to_the_owning_account() {
        let hub = Hub::new();
        let owner = Uuid::from_u128(1);
        let other = Uuid::from_u128(2);
        hub.publish_profile_title(owner);
        let (owner_history, owner_live) = hub.subscribe(owner, None, false, None);
        let (other_history, other_live) = hub.subscribe(other, None, true, None);
        assert_eq!(owner_history.len(), 1);
        assert!(other_history.is_empty());
        hub.publish(
            None,
            ChangeKind::ItemRenamed,
            Uuid::from_u128(3),
            Uuid::from_u128(4),
            None,
            None,
            None,
        );
        hub.publish_profile_title(owner);
        let event = owner_live.try_recv().unwrap();
        assert_eq!(event.kind, ChangeKind::ProfileTitleChanged);
        assert!(event.board_id.is_nil() && event.item_id.is_nil());
        assert_eq!(other_live.try_recv().unwrap().kind, ChangeKind::ItemRenamed);
        assert!(other_live.try_recv().is_err());
    }

    #[test]
    fn a_frame_is_flushed_without_changing_the_event() {
        let event = ChangeEvent {
            seq: 1,
            board_id: Uuid::nil(),
            item_id: Uuid::nil(),
            kind: ChangeKind::ItemRenamed,
            cell: None,
        };
        let frame = event_frame(&event);
        assert!(frame.len() >= FLUSH);
        let text = String::from_utf8(frame).expect("utf8");
        let data = text
            .lines()
            .take_while(|line| !line.is_empty())
            .find_map(|line| line.strip_prefix("data: "))
            .expect("data line");
        assert_eq!(serde_json::from_str::<ChangeEvent>(data).unwrap(), event);
    }
}
