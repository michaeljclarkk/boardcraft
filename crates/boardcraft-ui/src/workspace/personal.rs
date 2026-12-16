//! The signed-in user's settings and revision-bound drafts.
use super::*;
use crate::settings::personal::{Field, FieldDraft, Personal, PersonalEvent as Event, Retained};
use boardcraft_mobile_edit_client::{
    NotificationPreferences, PersonalEdit as Edit, PersonalSettings, UserDateFormat,
    UserPresentation, UserTimeFormat, UserWeekStart,
};
use gpui_kit::component::{
    calendar::{Date, Matcher},
    date_picker::{DatePickerEvent, DatePickerState},
};
use std::sync::{Arc, Mutex};

impl Personal {
    fn retain_date(&mut self, status: bool, first: bool, value: String) {
        match if status {
            &mut self.retained.status
        } else {
            &mut self.retained.pending
        } {
            Some(Edit::AddTimeOff {
                start_date,
                end_date,
                ..
            }) => {
                if first {
                    *start_date = value
                } else {
                    *end_date = value
                }
            }
            Some(Edit::WorkingStatus {
                working_status: s, ..
            }) => {
                if first {
                    s.start_date = Some(value)
                } else {
                    s.end_date = Some(value)
                }
            }
            _ => return,
        }
    }

    fn close_dates(&mut self, w: &mut Window, cx: &mut Context<Workspace>) {
        self.date_dialog = false;
        self.status_submitted = false;
        self.start = None;
        self.end = None;
        self.start_picker = None;
        self.end_picker = None;
        self.dialog_focus = None;
        if let Some(focus) = self.previous_focus.take() {
            focus.focus(w, cx);
        }
    }
    fn finish_editing(&mut self) {
        self.input = None;
        self.opening = None;
        self.editing = None;
        self.field_picker = None;
    }
}
fn calendar(
    value: &str,
    minimum: Option<Arc<Mutex<String>>>,
    w: &mut Window,
    cx: &mut Context<Workspace>,
) -> Entity<DatePickerState> {
    cx.new(|cx| {
        let mut state = DatePickerState::new(w, cx).date_format("%Y-%m-%d");
        if let Some(minimum) = minimum {
            state = state.disabled_matcher(Matcher::custom(move |day| {
                let first = minimum.lock().unwrap();
                valid_date(&first) && day.to_string().as_str() < first.as_str()
            }));
        }
        state.set_year_range((1900, 2101), cx);
        state.set_date(Date::Single(value.parse().ok()), w, cx);
        state
    })
}
impl Workspace {
    pub(super) fn dismiss_personal_editors(&mut self) {
        self.settings.pal = None;
        let p = &mut self.settings.personal;
        p.finish_editing();
        p.zone_search = None;
        p.zone_term.clear();
        p.active_zone = 0;
        p.manual_link = None;
        p.link.clear();
        p.muted = false;
        p.reviewed_field = None;
        p.message.clear();
        p.previous_focus = None;
        if p.date_dialog {
            if !p.status_submitted
                && matches!(
                    (&p.retained.status, &p.user),
                    (Some(Edit::WorkingStatus { working_status, expected_revision }), Some(user))
                    if working_status == &user.working_status && *expected_revision == user.revision
                )
            {
                p.retained.status = None;
            }
            p.date_dialog = false;
            p.status_submitted = false;
            p.start = None;
            p.end = None;
            p.start_picker = None;
            p.end_picker = None;
            p.dialog_focus = None;
        }
    }

    pub fn open_personal_settings(
        &mut self,
        section: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let section = match section {
            "language-region" => SettingsSection::Language,
            "sidekick" => SettingsSection::Pal,
            "schedule" => SettingsSection::Schedule,
            "working-status" => SettingsSection::WorkingStatus,
            "password" => SettingsSection::Password,
            "notifications" => SettingsSection::Notifications,
            "sessions" => SettingsSection::Sessions,
            _ => SettingsSection::Profile,
        };
        self.open_desktop_settings(section, w, cx);
    }

    pub(super) fn accept_personal(
        &mut self,
        user: PersonalSettings,
        discard: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .settings
            .personal
            .user
            .as_ref()
            .is_some_and(|old| old.id == user.id && old.revision > user.revision)
        {
            return;
        }
        let profile = &user.profile;
        self.settings.accept_profile(PersonalProfile {
            id: user.id.clone(),
            name: user.name.clone(),
            email: user.email.clone(),
            revision: user.revision.into(),
            role: self
                .settings
                .profile
                .as_ref()
                .filter(|v| v.id == user.id)
                .map(|v| v.role.clone())
                .unwrap_or_default(),
            title: profile.title.clone(),
            phone: profile.phone.clone(),
            mobile_phone: profile.mobile_phone.clone(),
            location: profile.location.clone(),
            birthday: profile.birthday.clone(),
            work_anniversary: profile.work_anniversary.clone(),
            avatar_data_url: profile.avatar_data_url.clone(),
        });
        self.load_profile_title_draft(cx);
        if let Ok(actor) = Uuid::parse_str(&user.id) {
            let r = &user.regional_preferences;
            self.session.accept_user_presentation(
                actor,
                UserPresentation::new(
                    user.revision.into(),
                    if r.date_format == "MONTH_FIRST" {
                        UserDateFormat::MonthFirst
                    } else {
                        UserDateFormat::DayFirst
                    },
                    if r.time_format == "TWELVE_HOUR" {
                        UserTimeFormat::TwelveHour
                    } else {
                        UserTimeFormat::TwentyFourHour
                    },
                )
                .with_calendar_week_start(if r.week_start == "SUNDAY" {
                    UserWeekStart::Sunday
                } else {
                    UserWeekStart::Monday
                }),
            );
        }
        if self.settings.personal.year == 0 {
            self.settings.personal.year = user.current_year;
        }
        if discard || !self.settings.notifications_dirty() {
            self.settings.personal.channels = user.notification_channels.clone();
            let n = &user.notification_preferences;
            self.accept_notification_settings(
                NotificationSettings {
                    revision: user.revision.into(),
                    email: user.email.clone(),
                    delivery_status: user.email_status.clone(),
                    push_enabled: n.push_enabled,
                    email_enabled: n.email_enabled,
                    mentions: n.mentions,
                    assignments: n.assignments,
                    replies: n.replies,
                    reactions: n.reactions,
                    automations: n.automations,
                },
                w,
                cx,
            );
            self.settings.personal.retained.channels = None;
        }
        let key = format!("personal:{}", user.id);
        self.settings.personal.user = Some(Rc::new(user));
        for field in [
            Field::Name,
            Field::Phone,
            Field::Mobile,
            Field::Email,
            Field::Location,
            Field::Birthday,
            Field::Anniversary,
        ] {
            self.settings
                .personal
                .field_triggers
                .entry(field)
                .or_insert_with(|| cx.focus_handle().tab_stop(true));
        }
        if self.personal_storage.as_ref().is_some_and(|s| s.key == key) {
            self.persist_personal(cx);
            return;
        }
        self.personal_storage = Some(ProfileTitleStorage {
            key: key.clone(),
            saved: None,
            loading: true,
            writing: false,
        });
        let session = self.session.clone();
        cx.spawn(async move |view, cx| {
            let raw = session.read_label_draft(key.clone()).await;
            _ = view.update_in(cx, |view, w, cx| {
                let Some(storage) = view.personal_storage.as_mut().filter(|s| s.key == key) else {
                    return;
                };
                storage.loading = false;
                let Ok(raw) = raw else {
                    view.settings.personal.storage_error = true;
                    cx.notify();
                    return;
                };
                storage.saved = raw.clone();
                if let Some(raw) = raw
                    && view.settings.personal.retained == Retained::default()
                {
                    let Ok(retained) = serde_json::from_str::<Retained>(&raw) else {
                        view.settings.personal.storage_error = true;
                        cx.notify();
                        return;
                    };
                    if let Some(Edit::Channels {
                        expected_revision,
                        email,
                        notification_channels,
                        notification_preferences: n,
                    }) = &retained.channels
                    {
                        if let Some(accepted) = &mut view.settings.accepted {
                            accepted.revision = (*expected_revision).into();
                        }
                        view.settings.personal.channels = notification_channels.clone();
                        let email = email.clone().unwrap_or_default();
                        view.settings.draft = NotificationDraft {
                            email: email.clone(),
                            push_enabled: n.push_enabled,
                            email_enabled: n.email_enabled,
                            mentions: n.mentions,
                            assignments: n.assignments,
                            replies: n.replies,
                            reactions: n.reactions,
                            automations: n.automations,
                        };
                        view.settings_email
                            .update(cx, |input, cx| input.set_value(email, w, cx));
                    }
                    view.settings.personal.retained = retained;
                    if matches!(
                        view.settings.personal.retained.pending,
                        Some(Edit::AddTimeOff { .. })
                    ) {
                        view.personal_dates(w, cx, false);
                    }
                }
                view.persist_personal(cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn persist_personal(&mut self, cx: &mut Context<Self>) {
        let Some(storage) = &mut self.personal_storage else {
            return;
        };
        let retained = &self.settings.personal.retained;
        let wanted = if retained == &Retained::default() {
            None
        } else {
            serde_json::to_string(retained).ok()
        };
        if storage.loading || storage.writing || storage.saved == wanted {
            return;
        }
        storage.writing = true;
        let key = storage.key.clone();
        let expected = storage.saved.clone();
        let session = self.session.clone();
        cx.spawn(async move |view, cx| {
            let written = session
                .update_label_draft(key.clone(), expected, wanted.clone())
                .await
                == Ok(true);
            _ = view.update(cx, |view, cx| {
                let Some(storage) = view.personal_storage.as_mut().filter(|s| s.key == key) else {
                    return;
                };
                storage.writing = false;
                view.settings.personal.storage_error = !written;
                if written {
                    storage.saved = wanted;
                    view.persist_personal(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn channels_edit(&self, accepted: &NotificationSettings) -> Edit {
        let n = self.settings.draft.save(accepted);
        Edit::Channels {
            expected_revision: n.expected_revision as i32,
            email: n.email,
            notification_channels: self.settings.personal.channels.clone(),
            notification_preferences: NotificationPreferences {
                push_enabled: n.push_enabled,
                email_enabled: n.email_enabled,
                mentions: n.mentions,
                assignments: n.assignments,
                replies: n.replies,
                reactions: n.reactions,
                automations: n.automations,
            },
        }
    }
    pub(super) fn retain_channels(&mut self, cx: &mut Context<Self>) {
        self.settings.personal.retained.channels = self
            .settings
            .accepted
            .as_ref()
            .filter(|_| self.settings.notifications_dirty())
            .map(|a| self.channels_edit(a));
        self.persist_personal(cx);
    }
    pub(super) fn discard_channels(&mut self, cx: &mut Context<Self>) {
        if let Some(user) = &self.settings.personal.user {
            self.settings.personal.channels = user.notification_channels.clone();
        }
        self.settings.personal.retained.channels = None;
        self.persist_personal(cx);
    }
    fn personal_request(&mut self, edit: Option<Edit>, cx: &mut Context<Self>) {
        let field = self.settings.personal.reviewing.take();
        let rebase = std::mem::take(&mut self.settings.personal.rebase_time_off);
        // A lost response can mean the original request already committed.
        // Keep the same dates, id and revision together until that is resolved.
        match &edit {
            Some(Edit::AddTimeOff { .. }) => {
                self.settings.personal.retained.time_off_submitted = true
            }
            Some(Edit::WorkingStatus { .. }) => self.settings.personal.status_submitted = true,
            _ => (),
        }
        self.settings.saving = true;
        self.settings.personal.message.clear();
        self.persist_personal(cx);
        cx.notify();
        let services = self.services.clone();
        cx.spawn(async move |view, cx| {
            let result = services.personal_settings(edit.clone()).await;
            _ = view.update_in(cx, |view, w, cx| {
                view.settings.saving = false;
                let p = &mut view.settings.personal;
                match result {
                    Ok(user) => {
                        if p.user.as_ref().is_some_and(|u| u.id != user.id) {
                            p.message = "The active identity changed. Reopen your profile.".into();
                            cx.notify();
                            return;
                        }
                        if let Some(Edit::AddTimeOff { start_date, .. }) = &edit
                            && let Some(year) = start_date
                                .get(..4)
                                .and_then(|year| year.parse::<i32>().ok())
                        {
                            p.year = year;
                        }
                        match edit {
                            None => {
                                if let Some(field) = field {
                                    p.reviewed_field = Some((field, user.revision));
                                    p.field_errors.remove(&field);
                                } else if rebase
                                    && let Some(Edit::AddTimeOff {
                                        expected_revision, ..
                                    }) = &mut p.retained.pending
                                {
                                    *expected_revision = user.revision;
                                    p.time_off_conflict = false;
                                    p.retained.time_off_submitted = false;
                                } else if p.retained.pending.is_some() {
                                    p.message = "Latest settings loaded. Review your dates.".into();
                                }
                            }
                            Some(Edit::Profile { .. } | Edit::Regional { .. }) => {
                                if let Some(field) = field {
                                    p.retained.fields.remove(&field);
                                    p.field_errors.remove(&field);
                                }
                                p.message = "Saved".into();
                            }
                            Some(_) => {
                                if matches!(edit, Some(Edit::WorkingStatus { .. })) {
                                    p.retained.status = None;
                                } else {
                                    p.retained.pending = None;
                                    p.retained.time_off_submitted = false;
                                    p.time_off_conflict = false;
                                }
                                p.close_dates(w, cx);
                                p.message = "Saved".into();
                            }
                        }
                        view.accept_personal(user, false, w, cx);
                    }
                    Err(error) => {
                        if matches!(edit, Some(Edit::AddTimeOff { .. })) {
                            p.time_off_conflict = matches!(error, EditError::Conflict);
                            p.retained.time_off_submitted =
                                !matches!(error, EditError::InvalidDraft);
                        }
                        if matches!(edit, Some(Edit::WorkingStatus { .. })) {
                            p.status_submitted = !matches!(error, EditError::InvalidDraft);
                        }
                        let message = format!("Your edits are kept. {}", settings_reason(&error));
                        if let Some(field) = field {
                            p.field_errors.insert(field, message);
                        } else {
                            p.message = message;
                        }
                        if matches!(error, EditError::SessionRejected) {
                            cx.emit(WorkspaceEvent::SessionRejected);
                        }
                        view.persist_personal(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn personal_dates(&mut self, w: &mut Window, cx: &mut Context<Self>, focus: bool) {
        let p = &mut self.settings.personal;
        let status = p.date_dialog;
        let (start, end) = match if status {
            &p.retained.status
        } else {
            &p.retained.pending
        } {
            Some(Edit::AddTimeOff {
                start_date,
                end_date,
                ..
            }) => (start_date.clone(), end_date.clone()),
            Some(Edit::WorkingStatus {
                working_status: s, ..
            }) => (
                s.start_date.clone().unwrap_or_default(),
                s.end_date.clone().unwrap_or_default(),
            ),
            _ => return,
        };
        p.dialog_focus = Some(cx.focus_handle().tab_stop(false));
        if focus {
            p.previous_focus = w.focused(cx);
        }
        let minimum = Arc::new(Mutex::new(start.clone()));
        for (first, value) in [(true, start), (false, end)] {
            let picker = calendar(&value, (!first).then(|| minimum.clone()), w, cx);
            let input = cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder("YYYY-MM-DD")
                    .default_value(value)
                    .validate(|s, _| s.len() <= 10)
            });
            let earliest = minimum.clone();
            cx.subscribe_in(&input, w, move |view, input, event, w, cx| {
                let p = &mut view.settings.personal;
                if if status {
                    p.status_submitted
                } else {
                    p.retained.time_off_submitted
                } {
                    return;
                }
                if (if first { &p.start } else { &p.end }).as_ref() != Some(&input) {
                    return;
                }
                match event {
                    InputEvent::Change => {
                        let value = input.read(cx).value().trim().to_string();
                        if first {
                            *earliest.lock().unwrap() = value.clone();
                        }
                        if let Some(picker) = if first {
                            &p.start_picker
                        } else {
                            &p.end_picker
                        } && let Ok(date) = value.parse()
                        {
                            picker.update(cx, |s, cx| s.set_date(Date::Single(Some(date)), w, cx));
                        }
                        p.retain_date(status, first, value);
                        view.persist_personal(cx);
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => view.personal_event(Event::SubmitDates, w, cx),
                    _ => (),
                }
            })
            .detach();
            let earliest = minimum.clone();
            cx.subscribe_in(&picker, w, move |view, picker, event, w, cx| {
                let p = &mut view.settings.personal;
                if if status {
                    p.status_submitted
                } else {
                    p.retained.time_off_submitted
                } {
                    return;
                }
                if (if first {
                    &p.start_picker
                } else {
                    &p.end_picker
                })
                .as_ref()
                    != Some(&picker)
                {
                    return;
                }
                let DatePickerEvent::Change(date) = event;
                let value = date
                    .start()
                    .map(|d| d.date().to_string())
                    .unwrap_or_default();
                if first {
                    *earliest.lock().unwrap() = value.clone();
                }
                p.retain_date(status, first, value.clone());
                if let Some(input) = if first { &p.start } else { &p.end } {
                    input.update(cx, |s, cx| s.set_value(value, w, cx));
                }
                view.persist_personal(cx);
                cx.notify();
            })
            .detach();
            if first {
                if focus {
                    input.update(cx, |s, cx| s.focus(w, cx));
                }
                p.start = Some(input);
                p.start_picker = Some(picker);
            } else {
                p.end = Some(input);
                p.end_picker = Some(picker);
            }
        }
    }
    fn personal_field(&mut self, field: Field, value: String, cx: &mut Context<Self>) {
        let p = &mut self.settings.personal;
        let Some(user) = &p.user else { return };
        let mut draft = p
            .retained
            .fields
            .get(&field)
            .cloned()
            .unwrap_or_else(|| FieldDraft::new(field, user));
        draft.value = value;
        p.retained.retain(field, draft);
        self.submit_field(field, false, cx);
    }
    fn submit_field(&mut self, field: Field, rebase: bool, cx: &mut Context<Self>) {
        let p = &mut self.settings.personal;
        let Some(user) = p.user.clone() else { return };
        if p.editing == Some(field) {
            if let (Some(input), Some(mut draft)) = (&p.input, p.opening.take()) {
                draft.value = input.read(cx).value().to_string();
                p.retained.retain(field, draft);
            }
            p.finish_editing();
        }
        p.field_errors.remove(&field);
        let Some(draft) = p.retained.fields.get_mut(&field) else {
            return;
        };
        if rebase {
            if p.reviewed_field != Some((field, user.revision)) {
                p.field_errors.insert(
                    field,
                    "Settings changed again. Review the latest saved value.".into(),
                );
                p.reviewed_field = None;
                return;
            }
            draft.original = field.value(&user);
            draft.revision = user.revision;
        }
        p.reviewed_field = None;
        if draft.value.trim() == field.value(&user) {
            p.retained.fields.remove(&field);
        } else if field == Field::Name && draft.value.trim().is_empty() {
            p.field_errors.insert(field, "Enter a name.".into());
        } else if matches!(field, Field::Birthday | Field::Anniversary)
            && !draft.value.trim().is_empty()
            && !valid_date(draft.value.trim())
        {
            p.field_errors
                .insert(field, "Enter a date in YYYY-MM-DD format.".into());
        } else {
            let edit = field.patch(&user, &draft.value, draft.revision);
            p.reviewing = Some(field);
            self.personal_request(Some(edit), cx);
        }
    }
    pub(super) fn personal_event(&mut self, event: Event, w: &mut Window, cx: &mut Context<Self>) {
        if self.settings.saving {
            return;
        }
        let status_section = self.settings.section == SettingsSection::WorkingStatus;
        let p = &mut self.settings.personal;
        let Some(user) = p.user.clone() else { return };
        let expected_revision = user.revision;
        match event {
            Event::Edit(field) => {
                p.finish_editing();
                let draft = p
                    .retained
                    .fields
                    .get(&field)
                    .cloned()
                    .unwrap_or_else(|| FieldDraft::new(field, &user));
                let date = matches!(field, Field::Birthday | Field::Anniversary);
                let input = cx.new(|cx| {
                    InputState::new(w, cx)
                        .default_value(draft.value.clone())
                        .validate(move |s, _| s.encode_utf16().count() <= field.limit())
                });
                if date {
                    let picker = calendar(&draft.value, None, w, cx);
                    cx.subscribe_in(&picker, w, move |view, picker, event, w, cx| {
                        let p = &mut view.settings.personal;
                        if p.field_picker.as_ref() != Some(&picker) {
                            return;
                        }
                        let DatePickerEvent::Change(date) = event;
                        let Some(mut draft) = p.opening.clone() else {
                            return;
                        };
                        draft.value = date
                            .start()
                            .map(|date| date.date().to_string())
                            .unwrap_or_default();
                        if let Some(input) = &p.input {
                            input.update(cx, |s, cx| s.set_value(draft.value.clone(), w, cx));
                        }
                        p.retained.retain(field, draft);
                        view.personal_event(Event::Save(field), w, cx);
                    })
                    .detach();
                    p.field_picker = Some(picker);
                }
                cx.subscribe_in(&input, w, move |view, input, event, w, cx| {
                    let p = &mut view.settings.personal;
                    if p.input.as_ref() != Some(&input) {
                        return;
                    }
                    match event {
                        InputEvent::Change => {
                            let Some(mut draft) = p.opening.clone() else {
                                return;
                            };
                            draft.value = input.read(cx).value().to_string();
                            if let Some(picker) = &p.field_picker
                                && let Ok(date) = draft.value.parse()
                            {
                                picker.update(cx, |s, cx| {
                                    s.set_date(Date::Single(Some(date)), w, cx)
                                });
                            }
                            p.retained.retain(field, draft);
                            view.persist_personal(cx);
                        }
                        InputEvent::PressEnter { .. } => {
                            view.personal_event(Event::Save(field), w, cx)
                        }
                        InputEvent::Blur if !date => view.personal_event(Event::Save(field), w, cx),
                        _ => (),
                    }
                })
                .detach();
                input.update(cx, |s, cx| {
                    s.focus(w, cx);
                    s.select_all(w, cx);
                });
                p.input = Some(input);
                p.editing = Some(field);
                p.opening = Some(draft);
                p.reviewed_field = None;
                p.message.clear();
            }
            Event::Cancel => {
                if let (Some(field), Some(draft)) = (p.editing, p.opening.take()) {
                    p.retained.retain(field, draft);
                    if let Some(trigger) = p.field_triggers.get(&field) {
                        trigger.focus(w, cx);
                    }
                }
                p.finish_editing();
            }
            Event::DiscardField(field) => {
                p.retained.fields.remove(&field);
                p.field_errors.remove(&field);
                p.reviewed_field = None;
                if p.editing == Some(field) {
                    p.finish_editing();
                }
            }
            Event::ReviewField(field) => {
                p.reviewing = Some(field);
                self.personal_request(None, cx);
            }
            Event::Save(field) | Event::Keep(field) => {
                self.submit_field(field, matches!(event, Event::Keep(_)), cx)
            }
            Event::Review => self.personal_request(None, cx),
            Event::Regional(field, value) => {
                p.zone_search = None;
                p.zone_term.clear();
                self.personal_field(field, value, cx);
            }
            Event::ZoneIndex(index) => {
                p.active_zone = index;
                p.zone_scroll.scroll_to_item(index);
            }
            Event::Zones => {
                p.active_zone = 0;
                p.zone_scroll.set_offset(Default::default());
                p.zone_term.clear();
                if p.zone_search.take().is_none() {
                    let input = cx.new(|cx| InputState::new(w, cx).placeholder("Search timezones"));
                    cx.subscribe(&input, |view, input, e, cx| {
                        if matches!(e, InputEvent::Change)
                            && view.settings.personal.zone_search.as_ref() == Some(&input)
                        {
                            view.settings.personal.active_zone = 0;
                            view.settings
                                .personal
                                .zone_scroll
                                .set_offset(Default::default());
                            view.settings.personal.zone_term = input.read(cx).value().to_string();
                            cx.notify();
                        }
                    })
                    .detach();
                    input.update(cx, |s, cx| s.focus(w, cx));
                    p.zone_search = Some(input);
                }
            }
            Event::Picture(false) => self.personal_field(Field::Picture, String::new(), cx),
            Event::Picture(true) => {
                self.settings.saving = true;
                let selected = self.session.pick_team_avatar(cx);
                cx.spawn(async move |view, cx| {
                    let result = async {
                        let Some(file) = selected.await?.and_then(|v| v.into_iter().next()) else {
                            return Ok(None);
                        };
                        if file.size() > 5 * 1024 * 1024 {
                            return Err("Choose a picture no larger than 5 MiB.".to_string());
                        }
                        directory::picture(&file.read_with_limit(5 * 1024 * 1024).await?).map(Some)
                    }
                    .await;
                    _ = view.update(cx, |view, cx| {
                        view.settings.saving = false;
                        match result {
                            Ok(Some(url)) => view.personal_field(Field::Picture, url, cx),
                            Err(message) => view.settings.personal.message = message,
                            _ => (),
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            Event::Year(delta) => p.year = (p.year + delta).clamp(1900, 2100),
            Event::Dates if matches!(p.retained.status, Some(Edit::WorkingStatus { .. })) => {
                p.date_dialog = true;
                p.status_submitted = false;
                self.personal_dates(w, cx, true);
            }
            Event::TimeOff
            | Event::Remove(_)
            | Event::Status(_)
            | Event::Quiet(_)
            | Event::Dates => {
                if if status_section {
                    p.retained.status.is_some()
                } else {
                    p.retained.pending.is_some()
                } {
                    p.message = "Review the pending time off or working status edit first.".into();
                    cx.notify();
                    return;
                }
                if !status_section {
                    p.time_off_conflict = false;
                }
                p.message.clear();
                let dates = matches!(event, Event::TimeOff | Event::Dates);
                let edit = match event {
                    Event::TimeOff => Edit::AddTimeOff {
                        expected_revision,
                        id: Uuid::new_v4(),
                        start_date: String::new(),
                        end_date: String::new(),
                    },
                    Event::Remove(id) => Edit::RemoveTimeOff {
                        expected_revision,
                        id,
                    },
                    _ => {
                        let mut s = user.working_status.clone();
                        match event {
                            Event::Status(kind) => {
                                s.kind = kind;
                                if s.kind == "IN_OFFICE" {
                                    s.start_date = None;
                                    s.end_date = None;
                                    s.disable_notifications_while_away = false;
                                }
                            }
                            Event::Quiet(quiet) => s.disable_notifications_while_away = quiet,
                            Event::Dates => p.date_dialog = true,
                            _ => unreachable!(),
                        }
                        Edit::WorkingStatus {
                            expected_revision,
                            working_status: s,
                        }
                    }
                };
                if status_section {
                    p.retained.status = Some(edit.clone());
                } else {
                    p.retained.pending = Some(edit.clone());
                }
                if dates {
                    self.personal_dates(w, cx, true)
                } else {
                    self.personal_request(Some(edit), cx);
                }
            }
            Event::ClearDates => {
                if let Some(Edit::WorkingStatus {
                    working_status: s, ..
                }) = &mut p.retained.status
                {
                    s.start_date = None;
                    s.end_date = None;
                    let edit = p.retained.status.clone();
                    self.personal_request(edit, cx);
                }
            }
            Event::SubmitDates | Event::Retry => {
                if matches!(event, Event::SubmitDates)
                    && !(if status_section {
                        p.status_submitted
                    } else {
                        p.retained.time_off_submitted
                    })
                {
                    // Enter or a pointer submission can arrive before the
                    // window's queued input-change event.
                    if let (Some(start), Some(end)) = (&p.start, &p.end) {
                        let start = start.read(cx).value().trim().to_owned();
                        let end = end.read(cx).value().trim().to_owned();
                        p.retain_date(status_section, true, start);
                        p.retain_date(status_section, false, end);
                    }
                }
                if let Some(edit) = if status_section {
                    p.retained.status.clone()
                } else {
                    p.retained.pending.clone()
                } {
                    let dates = match &edit {
                        Edit::AddTimeOff {
                            start_date,
                            end_date,
                            ..
                        } => Some((start_date.as_str(), end_date.as_str())),
                        Edit::WorkingStatus {
                            working_status: s, ..
                        } if (p.date_dialog && matches!(event, Event::SubmitDates))
                            || s.start_date.is_some()
                            || s.end_date.is_some() =>
                        {
                            Some((
                                s.start_date.as_deref().unwrap_or_default(),
                                s.end_date.as_deref().unwrap_or_default(),
                            ))
                        }
                        _ => None,
                    };
                    if let Some((start, end)) = dates
                        && (!valid_date(start) || !valid_date(end) || start > end)
                    {
                        p.message="Choose valid start and end dates in YYYY-MM-DD order. The end date cannot be before the start date.".into();
                    } else {
                        self.personal_request(Some(edit), cx);
                    }
                }
            }
            Event::CloseDates => {
                if matches!(&p.retained.status,Some(Edit::WorkingStatus{working_status,..}) if working_status==&user.working_status)
                {
                    p.retained.status = None;
                }
                p.close_dates(w, cx);
                p.message.clear();
            }
            Event::Discard => {
                if status_section {
                    p.retained.status = None;
                } else {
                    p.retained.pending = None;
                    p.retained.time_off_submitted = false;
                    p.time_off_conflict = false;
                }
                p.close_dates(w, cx);
                p.message.clear();
                self.personal_request(None, cx);
            }
            Event::Rebase => {
                if p.time_off_conflict {
                    p.rebase_time_off = true;
                    self.personal_request(None, cx);
                }
            }
            Event::Channels(channels) => {
                p.channels = channels;
                self.retain_channels(cx);
            }
            Event::Muted => p.muted = !p.muted,
            Event::DismissPermission => p.dismiss_permission = true,
            Event::Permission => {
                if p.permission != "default" {
                    return;
                }
                p.permission = "requesting".into();
                let permission = self.services.request_browser_notification_permission();
                cx.spawn(async move|view,cx|{
                    let result=permission.await;
                    _=view.update(cx,|view,cx|{
                        match result{
                            Ok(state)=>view.settings.personal.permission=state,
                            Err(_)=>{
                                view.settings.personal.permission=view.services.browser_notification_permission().into();
                                view.settings.notifications_message="Unable to request browser notifications. Check your site permissions.".into()
                            }
                        }
                        cx.notify();
                    });
                }).detach();
            }
            Event::CopyLink => {
                p.manual_link = None;
                p.link.clear();
                let section = self.settings.section;
                let url = format!(
                    "{}/web/settings/{}",
                    self.session.web_origin(),
                    self.settings.section.path().unwrap_or("profile")
                );
                let copy = self.session.copy_text_to_clipboard(url.clone(), cx);
                cx.spawn(async move |view, cx| {
                    let copied = copy.await;
                    _ = view.update_in(cx, |view,w, cx| {
                        if view.settings.section!=section{return}
                        let p=&mut view.settings.personal;
                        if copied{
                            p.link="Link copied. Each person opens their own settings. This does not grant access.".into();
                        }else{
                            p.link="Copy this address. It opens each person’s own settings and grants no access.".into();
                            let input=cx.new(|cx|InputState::new(w,cx).default_value(url));
                            cx.subscribe_in(&input,w,|_,input,event,w,cx|{
                                if matches!(event,InputEvent::Focus){input.update(cx,|s,cx|s.select_all(w,cx));}
                            }).detach();
                            input.update(cx,|s,cx|{s.focus(w,cx);s.select_all(w,cx);});
                            p.manual_link=Some(input);
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        self.persist_personal(cx);
        cx.notify();
    }
}

fn valid_date(value: &str) -> bool {
    if !value.is_ascii() || value.len() != 10 || &value[4..5] != "-" || &value[7..8] != "-" {
        return false;
    }
    let (Ok(y), Ok(m), Ok(d)) = (
        value[..4].parse::<u32>(),
        value[5..7].parse::<u32>(),
        value[8..].parse::<u32>(),
    ) else {
        return false;
    };
    let days = match m {
        2 if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => 0,
    };
    (1900..=2100).contains(&y) && (1..=days).contains(&d)
}
