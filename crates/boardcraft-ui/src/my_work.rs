//! The accepted personal work, filters, and creation draft shared by every host.
use crate::{
    UiPresentation,
    home::{Palette, reason},
    workspace::WorkspaceTransport,
};
use boardcraft_mobile_edit_client::{
    CreateMyWorkItem, CreatedMyWorkItem, EditError, MyWorkBucket, MyWorkBucketKind, MyWorkData,
    MyWorkGroup, MyWorkInput, MyWorkItem, MyWorkPreferences, SaveMyWorkPreferences, ThemePalette,
    UserDateFormat, UserPresentation,
};
use gpui_kit::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, ScrollHandle, Subscription, Task,
    Window,
    component::{
        VirtualListScrollHandle,
        input::{InputEvent, InputState},
    },
    point, px,
};
use std::{collections::HashSet, rc::Rc};
use uuid::Uuid;

#[cfg(all(test, not(target_family = "wasm")))]
mod tests;
mod view;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MyWorkEvent {
    OpenItem {
        board_id: Uuid,
        item_id: Uuid,
    },
    OpenColumn {
        board_id: Uuid,
        item_id: Uuid,
        column_id: String,
    },
    Share,
    OverlayChanged,
}

impl EventEmitter<MyWorkEvent> for MyWork {}

#[derive(Clone, Copy)]
enum Read {
    Refresh,
    More(MyWorkBucketKind, usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PickerKind {
    Boards,
    Following,
    CreateBoard,
    CreateGroup,
}

impl PickerKind {
    fn is_filter(self) -> bool {
        matches!(self, Self::Boards | Self::Following)
    }

    fn copy(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Boards => ("Boards", "Search boards", "No boards to choose from."),
            Self::Following => (
                "Following",
                "Search people",
                "No other people to choose from.",
            ),
            Self::CreateBoard => (
                "Choose a board",
                "Search boards",
                "You don't have any boards where you can create an item.",
            ),
            Self::CreateGroup => (
                "Choose a group",
                "Search groups",
                "There are no available groups on this board.",
            ),
        }
    }
}

struct Picker {
    kind: PickerKind,
    baseline: Option<MyWorkPreferences>,
    selected: HashSet<String>,
    choices: Vec<Choice>,
    limit: usize,
    loading: bool,
    load_error: Option<String>,
    save_error: Option<String>,
}

#[derive(Clone)]
struct Choice {
    id: String,
    name: String,
    detail: String,
}

impl From<MyWorkGroup> for Choice {
    fn from(group: MyWorkGroup) -> Self {
        Self {
            id: group.id,
            name: group.name,
            detail: String::new(),
        }
    }
}

#[derive(Default)]
struct CreateDraft {
    board: Option<Choice>,
    group: Option<Choice>,
    attempt: Option<CreateMyWorkItem>,
    error: Option<String>,
}

impl CreateDraft {
    fn request(&mut self, name: &str) -> Option<CreateMyWorkItem> {
        let board_id = Uuid::parse_str(&self.board.as_ref()?.id).ok()?;
        let group_id = self.group.as_ref()?.id.clone();
        if name.is_empty() {
            return None;
        }
        if name.encode_utf16().count() > 255 {
            self.error = Some("Enter a name of 255 characters or fewer.".into());
            return None;
        }
        let id = self
            .attempt
            .as_ref()
            .filter(|attempt| {
                attempt.board_id == board_id && attempt.group_id == group_id && attempt.name == name
            })
            .map_or_else(Uuid::new_v4, |attempt| attempt.id);
        let input = CreateMyWorkItem {
            id,
            board_id,
            group_id,
            name: name.into(),
        };
        self.attempt = Some(input.clone());
        Some(input)
    }
}

pub(crate) struct MyWork {
    services: Rc<dyn WorkspaceTransport>,
    presentation: UiPresentation,
    date_format: UserDateFormat,
    palette: Option<Palette>,
    data: Option<MyWorkData>,
    selected: Option<MyWorkBucketKind>,
    details: bool,
    read: Option<Task<()>>,
    reading: Option<Read>,
    read_error: Option<(Read, String)>,
    needs_refresh: bool,
    loaded_pages: usize,
    draft: Option<CreateDraft>,
    picker: Option<Picker>,
    write: Option<Task<()>>,
    choice_read: Option<Task<()>>,
    pending_hide_done: Option<bool>,
    action_error: Option<String>,
    created: Option<CreatedMyWorkItem>,
    item_name: Entity<InputState>,
    search: Entity<InputState>,
    scroll: VirtualListScrollHandle,
    bucket_scroll: ScrollHandle,
    choices_scroll: ScrollHandle,
    sheet_focus: FocusHandle,
    return_focus: Option<FocusHandle>,
    pull_distance: Option<f32>,
    pull_refreshing: bool,
    _inputs: [Subscription; 2],
}

impl MyWork {
    pub(crate) fn new(
        services: Rc<dyn WorkspaceTransport>,
        presentation: UiPresentation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let item_name = cx.new(|cx| InputState::new(window, cx).placeholder("Item name"));
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search")
                .validate(|value, _| value.encode_utf16().count() <= 200)
        });
        let name_events = cx.subscribe_in(
            &item_name,
            window,
            |this: &mut Self, _, event, window, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => this.create_item(window, cx),
                _ => {}
            },
        );
        let search_events = cx.subscribe_in(&search, window, |this: &mut Self, _, event, _, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(picker) = &mut this.picker
            {
                picker.limit = choice_limit(picker.kind);
                this.choices_scroll.set_offset(point(px(0.), px(0.)));
                cx.notify();
            }
        });
        Self {
            services,
            presentation,
            date_format: UserDateFormat::DayFirst,
            palette: None,
            data: None,
            selected: None,
            details: false,
            read: None,
            reading: None,
            read_error: None,
            needs_refresh: false,
            loaded_pages: 0,
            draft: None,
            picker: None,
            write: None,
            choice_read: None,
            pending_hide_done: None,
            action_error: None,
            created: None,
            item_name,
            search,
            scroll: VirtualListScrollHandle::new(),
            bucket_scroll: ScrollHandle::new(),
            choices_scroll: ScrollHandle::new(),
            sheet_focus: cx.focus_handle(),
            return_focus: None,
            pull_distance: None,
            pull_refreshing: false,
            _inputs: [name_events, search_events],
        }
    }

    pub(crate) fn set_user_presentation(&mut self, user: UserPresentation, cx: &mut Context<Self>) {
        if self.date_format != user.date_format {
            self.date_format = user.date_format;
            cx.notify();
        }
    }

    pub(crate) fn set_theme(&mut self, palette: &ThemePalette, cx: &mut Context<Self>) {
        self.palette = Some(Palette::from_server_screen(palette));
        cx.notify();
    }

    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.reading.is_some() || self.write.is_some() {
            self.needs_refresh = true;
        } else {
            self.needs_refresh = false;
            self.load(Read::Refresh, cx);
        }
    }

    fn load(&mut self, read: Read, cx: &mut Context<Self>) {
        self.reading = Some(read);
        self.read_error = None;
        let services = self.services.clone();
        let selected = self.selected;
        let depth = self.loaded_pages.max(1);
        let revision = self.data.as_ref().map(|data| data.preferences.revision);
        self.read = Some(cx.spawn(async move |this, cx| {
            let result = match read {
                Read::Refresh => read_overview(services.as_ref(), selected, depth)
                    .await
                    .map(|(data, pages)| (data, pages, false)),
                Read::More(kind, offset) => {
                    match request_page(services.as_ref(), kind, offset).await {
                        Ok(page) if Some(page.preferences.revision) != revision => {
                            read_overview(services.as_ref(), selected, 1)
                                .await
                                .map(|(data, pages)| (data, pages, false))
                        }
                        Ok(page) => Ok((page, depth + 1, true)),
                        Err(error) => Err(error),
                    }
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.reading = None;
                match result {
                    Ok((mut data, pages, append)) => {
                        if let Read::More(kind, _) = read
                            && append
                            && let (Some(current), Some(index)) = (
                                &mut this.data,
                                data.buckets.iter().position(|bucket| bucket.kind == kind),
                            )
                        {
                            let next = data.buckets.swap_remove(index);
                            if let Some(bucket) = current
                                .buckets
                                .iter_mut()
                                .find(|bucket| bucket.kind == next.kind)
                            {
                                join_page(bucket, next);
                            }
                        } else {
                            if this.presentation.is_touch() && this.selected.is_none() {
                                this.selected = Some(initial_bucket(&data));
                            }
                            this.data = Some(data);
                        }
                        this.loaded_pages = pages;
                    }
                    Err(error) => this.read_error = Some((read, error)),
                }
                if std::mem::take(&mut this.needs_refresh) {
                    this.refresh(cx);
                } else {
                    this.pull_refreshing = false;
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn select_bucket(&mut self, kind: MyWorkBucketKind, cx: &mut Context<Self>) {
        if self.selected == Some(kind) || self.write.is_some() {
            return;
        }
        self.selected = Some(kind);
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.restart_read(cx);
    }

    fn restart_read(&mut self, cx: &mut Context<Self>) {
        self.read.take();
        self.reading = None;
        self.needs_refresh = false;
        self.loaded_pages = 0;
        self.pull_refreshing = false;
        self.refresh(cx);
    }

    pub(crate) fn overlay_open(&self) -> bool {
        self.draft.is_some() || self.picker.is_some()
    }

    pub(crate) fn dismiss_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.overlay_open() {
            return false;
        }
        if self.write.is_none() {
            if self.picker.take().is_some() {
                self.choice_read.take();
            } else {
                self.draft = None;
            }
            self.overlay_changed(window, cx);
        }
        true
    }

    fn overlay_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlay_open() {
            if self.return_focus.is_none() {
                self.return_focus = window.focused(cx);
            }
            self.sheet_focus.focus(window, cx);
        } else if let Some(focus) = self.return_focus.take() {
            focus.focus(window, cx);
        }
        cx.emit(MyWorkEvent::OverlayChanged);
        cx.notify();
    }

    fn open_create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlay_open() || self.write.is_some() {
            return;
        }
        self.item_name
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.draft = Some(CreateDraft::default());
        self.overlay_changed(window, cx);
    }

    fn open_picker(&mut self, kind: PickerKind, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker.is_some() || self.write.is_some() {
            return;
        }
        let baseline = self.data.as_ref().map(|data| data.preferences.clone());
        let selected = match kind {
            PickerKind::Boards => baseline
                .as_ref()
                .into_iter()
                .flat_map(|prefs| prefs.board_ids.iter().map(Uuid::to_string))
                .collect(),
            PickerKind::Following => baseline
                .as_ref()
                .into_iter()
                .flat_map(|prefs| prefs.person_ids.iter().cloned())
                .collect(),
            PickerKind::CreateBoard => self
                .draft
                .as_ref()
                .and_then(|draft| draft.board.as_ref())
                .map(|board| board.id.clone())
                .into_iter()
                .collect(),
            PickerKind::CreateGroup => self
                .draft
                .as_ref()
                .and_then(|draft| draft.group.as_ref())
                .map(|group| group.id.clone())
                .into_iter()
                .collect(),
        };
        self.search.update(cx, |state, cx| {
            state.set_placeholder(kind.copy().1, window, cx);
            state.set_value("", window, cx);
        });
        self.choices_scroll.set_offset(point(px(0.), px(0.)));
        self.picker = Some(Picker {
            kind,
            baseline,
            selected,
            limit: choice_limit(kind),
            choices: Vec::new(),
            loading: false,
            load_error: None,
            save_error: None,
        });
        self.overlay_changed(window, cx);
        self.load_choices(cx);
    }

    fn load_choices(&mut self, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.picker else {
            return;
        };
        let kind = picker.kind;
        if kind == PickerKind::Following {
            picker.choices = self
                .data
                .iter()
                .flat_map(|data| &data.people)
                .map(|person| Choice {
                    id: person.id.clone(),
                    name: person.name.clone(),
                    detail: String::new(),
                })
                .collect();
            cx.notify();
            return;
        }
        picker.loading = true;
        picker.load_error = None;
        let board = self
            .draft
            .as_ref()
            .and_then(|draft| draft.board.as_ref())
            .and_then(|board| Uuid::parse_str(&board.id).ok());
        let services = self.services.clone();
        self.choice_read = Some(cx.spawn(async move |this, cx| {
            let result = if kind == PickerKind::CreateGroup {
                match board {
                    Some(board) => services
                        .my_work_create_groups(board)
                        .await
                        .map(|groups| groups.into_iter().map(Choice::from).collect()),
                    None => Ok(Vec::new()),
                }
            } else {
                services
                    .my_work(MyWorkInput {
                        page_size: 1,
                        ..MyWorkInput::default()
                    })
                    .await
                    .map(|data| {
                        data.boards
                            .into_iter()
                            .filter(|board| kind == PickerKind::Boards || board.can_create)
                            .map(|board| Choice {
                                id: board.id.to_string(),
                                name: board.name,
                                detail: board.workspace_name,
                            })
                            .collect()
                    })
            };
            let _ = this.update(cx, |this, cx| {
                let Some(picker) = &mut this.picker else {
                    return;
                };
                picker.loading = false;
                match result {
                    Ok(choices) => picker.choices = choices,
                    Err(error) => picker.load_error = Some(reason(&error).into()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn choose(&mut self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.picker else {
            return;
        };
        if picker.kind.is_filter() {
            if !picker.selected.remove(&choice.id) {
                picker.selected.insert(choice.id);
            }
            cx.notify();
            return;
        }
        let Some(draft) = &mut self.draft else { return };
        if picker.kind == PickerKind::CreateBoard {
            if draft
                .board
                .as_ref()
                .is_none_or(|board| board.id != choice.id)
            {
                draft.group = None;
            }
            draft.board = Some(choice);
        } else {
            draft.group = Some(choice);
        }
        draft.error = None;
        self.dismiss_overlay(window, cx);
    }

    fn apply_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.picker else {
            return;
        };
        let Some(baseline) = &picker.baseline else {
            return;
        };
        if picker.selected.len() > 200 {
            picker.save_error = Some("Choose 200 filters or fewer.".into());
            cx.notify();
            return;
        }
        let mut selected = picker.selected.iter().cloned().collect::<Vec<_>>();
        selected.sort();
        let mut input = preferences_input(baseline);
        match picker.kind {
            PickerKind::Boards => {
                input.board_ids = selected
                    .iter()
                    .filter_map(|id| Uuid::parse_str(id).ok())
                    .collect()
            }
            PickerKind::Following => input.person_ids = selected,
            _ => return,
        }
        self.save_filters(input, window, cx);
    }

    fn toggle_hide_done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(data) = &self.data else { return };
        let mut input = preferences_input(&data.preferences);
        input.hide_done = *self
            .pending_hide_done
            .get_or_insert(!data.preferences.hide_done);
        self.save_filters(input, window, cx);
    }

    fn save_filters(
        &mut self,
        input: SaveMyWorkPreferences,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.write.is_some() {
            return;
        }
        let services = self.services.clone();
        let selected = self.selected;
        self.action_error = None;
        if let Some(picker) = &mut self.picker {
            picker.save_error = None;
        }
        self.read.take();
        self.reading = None;
        self.needs_refresh = false;
        self.write = Some(cx.spawn_in(window, async move |this, cx| {
            let result = services.save_my_work_preferences(input).await;
            let reread = if result.is_err() {
                read_overview(services.as_ref(), selected, 1).await.ok()
            } else {
                None
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.write = None;
                match result {
                    Ok(prefs) => {
                        if let Some(data) = &mut this.data {
                            data.preferences = prefs;
                            data.buckets.clear();
                        }
                        this.pending_hide_done = None;
                        this.dismiss_overlay(window, cx);
                        this.restart_read(cx);
                    }
                    Err(error) => {
                        if let Some((data, pages)) = reread {
                            this.loaded_pages = pages;
                            this.data = Some(data);
                        }
                        let message = if error == EditError::Conflict {
                            "Your My Work filters changed. Review your selection and try again."
                        } else {
                            reason(&error)
                        };
                        if let Some(picker) = &mut this.picker {
                            picker.baseline =
                                this.data.as_ref().map(|data| data.preferences.clone());
                            picker.save_error = Some(message.into());
                        } else {
                            this.action_error = Some(message.into());
                        }
                        if std::mem::take(&mut this.needs_refresh) {
                            this.refresh(cx);
                        }
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn create_item(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.write.is_some() || self.picker.is_some() {
            return;
        }
        let Some(draft) = &mut self.draft else { return };
        let name = self.item_name.read(cx).value();
        let Some(input) = draft.request(name.trim()) else {
            cx.notify();
            return;
        };
        draft.error = None;
        self.sheet_focus.focus(window, cx);
        let services = self.services.clone();
        self.write = Some(cx.spawn_in(window, async move |this, cx| {
            let result = services.create_my_work_item(input).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.write = None;
                match result {
                    Ok(item) => {
                        this.created = Some(item);
                        this.dismiss_overlay(window, cx);
                        this.refresh(cx);
                    }
                    Err(error) => {
                        if let Some(draft) = &mut this.draft {
                            draft.error = Some(match error {
                                EditError::Transport | EditError::HostFault => "Boardcraft couldn't confirm whether the item was created. Retry the unchanged draft or check the board first.",
                                _ => reason(&error),
                            }.into());
                        }
                        if std::mem::take(&mut this.needs_refresh) {
                            this.refresh(cx);
                        }
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}

fn preferences_input(prefs: &MyWorkPreferences) -> SaveMyWorkPreferences {
    SaveMyWorkPreferences {
        expected_revision: prefs.revision,
        board_ids: prefs.board_ids.clone(),
        person_ids: prefs.person_ids.clone(),
        hide_done: prefs.hide_done,
    }
}

fn choice_limit(kind: PickerKind) -> usize {
    if kind == PickerKind::Following {
        usize::MAX
    } else {
        50
    }
}

fn initial_bucket(data: &MyWorkData) -> MyWorkBucketKind {
    data.buckets
        .iter()
        .find(|bucket| bucket.total_count > 0)
        .map_or(MyWorkBucketKind::Today, |bucket| bucket.kind)
}

async fn request_page(
    services: &dyn WorkspaceTransport,
    kind: MyWorkBucketKind,
    offset: usize,
) -> Result<MyWorkData, String> {
    let data = services
        .my_work(MyWorkInput {
            bucket: Some(kind),
            offset,
            ..MyWorkInput::default()
        })
        .await
        .map_err(|error| reason(&error).to_owned())?;
    if !data.buckets.iter().any(|bucket| {
        bucket.kind == kind
            && bucket
                .next_offset
                .is_none_or(|next| next > offset && !bucket.items.is_empty())
    }) {
        return Err("Boardcraft returned an incomplete page. Try refreshing.".into());
    }
    Ok(data)
}

async fn read_overview(
    services: &dyn WorkspaceTransport,
    selected: Option<MyWorkBucketKind>,
    depth: usize,
) -> Result<(MyWorkData, usize), String> {
    let mut overview = services
        .my_work(MyWorkInput::default())
        .await
        .map_err(|error| reason(&error).to_owned())?;
    let Some(bucket) = selected.and_then(|kind| {
        overview
            .buckets
            .iter_mut()
            .find(|bucket| bucket.kind == kind)
    }) else {
        return Ok((overview, 1));
    };
    let mut pages = 1;
    while pages < depth {
        let Some(offset) = bucket.next_offset else {
            break;
        };
        let page = request_page(services, bucket.kind, offset).await?;
        if page.preferences.revision != overview.preferences.revision {
            let fresh = services
                .my_work(MyWorkInput::default())
                .await
                .map_err(|error| reason(&error).to_owned())?;
            return Ok((fresh, 1));
        }
        if let Some(next) = page.buckets.into_iter().find(|row| row.kind == bucket.kind) {
            join_page(bucket, next);
        }
        pages += 1;
    }
    Ok((overview, pages))
}

fn join_page(bucket: &mut MyWorkBucket, next: MyWorkBucket) {
    for item in next.items {
        if let Some(previous) = bucket.items.iter_mut().find(|row| row.id == item.id) {
            *previous = item;
        } else {
            bucket.items.push(item);
        }
    }
    bucket.next_offset = next.next_offset;
    bucket.total_count = next.total_count;
}
