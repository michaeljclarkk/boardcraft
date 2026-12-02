use super::{Settings, SettingsContent, SettingsEvent};
use boardcraft_mobile_edit_client::{PROFILE_TITLE_LIMIT, PersonalProfile, SaveProfileTitle};
use gpui_kit::{
    App, Div, Entity, FocusHandle, FontWeight, HighlightStyle, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Role, StatefulInteractiveElement, Styled, StyledText,
    TestSupportExt, Window,
    base::Disableable,
    component::{
        Sizable, Theme,
        button::ButtonVariants,
        input::{Escape, Input, InputEvent, InputState},
    },
    div,
    prelude::FluentBuilder,
    px,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ProfileTitleEvent {
    Begin {
        trigger: FocusHandle,
        field: FocusHandle,
    },
    Change(String),
    Cancel,
    Submit,
    Blur,
    Review,
    Discard,
    Keep,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ProfileTitleRequest {
    Save(SaveProfileTitle),
    Review,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ProfileTitleDraft {
    original: String,
    value: String,
    revision: i64,
}

impl ProfileTitleDraft {
    fn from_profile(profile: &PersonalProfile) -> Self {
        let value = profile.title.clone().unwrap_or_default();
        Self {
            original: value.clone(),
            value,
            revision: profile.revision,
        }
    }

    fn dirty(&self) -> bool {
        self.value != self.original
    }
}

#[derive(Clone, Debug)]
struct ProfileTitleEdit {
    opening: ProfileTitleDraft,
    trigger: FocusHandle,
    field: FocusHandle,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ProfileTitleStage {
    #[default]
    Idle,
    Saving,
    Reviewing,
}

/// The desktop title keeps its opening revision even when the shared accepted
/// profile is refreshed. Only an explicit conflict review can rebase a draft.
#[derive(Clone, Debug, Default)]
pub(crate) struct ProfileTitle {
    draft: Option<ProfileTitleDraft>,
    editing: Option<ProfileTitleEdit>,
    stage: ProfileTitleStage,
    error: Option<String>,
    storage_loading: bool,
    storage_error: bool,
    recovered: bool,
    latest: Option<PersonalProfile>,
}

impl ProfileTitle {
    pub(crate) fn dismiss(&mut self) {
        self.editing = None;
        self.latest = None;
        self.recovered = self.dirty_draft().is_some();
    }

    pub(crate) fn stored_draft(&self) -> Option<String> {
        serde_json::to_string(self.dirty_draft()?).ok()
    }

    pub(crate) fn restore_draft(&mut self, raw: &str) -> bool {
        if self.editing.is_some() || self.draft.is_some() || self.stage != ProfileTitleStage::Idle {
            return false;
        }
        let Ok(draft) = serde_json::from_str::<ProfileTitleDraft>(raw) else {
            return false;
        };
        if draft.revision < 0 || !draft.dirty() || !is_title_length_valid(&draft.value) {
            return false;
        }
        self.draft = Some(draft);
        self.recovered = true;
        true
    }

    pub(crate) fn set_storage_error(&mut self, failed: bool) {
        self.storage_error = failed;
    }

    pub(crate) fn set_storage_loading(&mut self, loading: bool) {
        self.storage_loading = loading;
    }

    fn dirty_draft(&self) -> Option<&ProfileTitleDraft> {
        self.draft.as_ref().filter(|draft| draft.dirty())
    }

    fn submit(&mut self) -> Option<ProfileTitleRequest> {
        self.editing = None;
        let Some(draft) = self.dirty_draft().cloned() else {
            self.draft = None;
            self.recovered = false;
            return None;
        };
        self.stage = ProfileTitleStage::Saving;
        self.error = None;
        self.latest = None;
        Some(ProfileTitleRequest::Save(SaveProfileTitle {
            expected_revision: draft.revision,
            title: draft.value.trim().to_owned(),
        }))
    }
}

fn is_title_length_valid(value: &str) -> bool {
    value.encode_utf16().count() <= PROFILE_TITLE_LIMIT
}

pub(crate) fn profile_title_input(
    window: &mut Window,
    cx: &mut gpui_kit::Context<InputState>,
) -> InputState {
    InputState::new(window, cx).validate(|value, _| is_title_length_valid(value))
}

pub(crate) fn profile_title_input_event(
    input: &Entity<InputState>,
    event: &InputEvent,
    cx: &App,
) -> Option<SettingsEvent> {
    let event = match event {
        InputEvent::Change => ProfileTitleEvent::Change(input.read(cx).value().to_string()),
        InputEvent::PressEnter { .. } => ProfileTitleEvent::Submit,
        InputEvent::Blur => ProfileTitleEvent::Blur,
        _ => return None,
    };
    Some(SettingsEvent::ProfileTitle(event))
}

impl Settings {
    pub(crate) fn accept_profile(&mut self, profile: PersonalProfile) {
        if let Some(current) = &self.profile {
            if current.id != profile.id {
                self.profile_title = ProfileTitle::default();
            } else if current.revision > profile.revision {
                return;
            }
        }
        self.profile = Some(profile);
    }

    pub(crate) fn profile_title_event(
        &mut self,
        event: &ProfileTitleEvent,
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<ProfileTitleRequest> {
        let profile = self.profile.as_ref()?;
        let title = &mut self.profile_title;
        if title.stage != ProfileTitleStage::Idle || title.storage_loading {
            return None;
        }
        match event {
            ProfileTitleEvent::Begin { trigger, field } => {
                let opening = title
                    .dirty_draft()
                    .cloned()
                    .unwrap_or_else(|| ProfileTitleDraft::from_profile(profile));
                title.draft = Some(opening.clone());
                input.update(cx, |input, cx| {
                    input.set_value(opening.value.clone(), window, cx);
                    input.focus(window, cx);
                    input.select_all(window, cx);
                });
                title.editing = Some(ProfileTitleEdit {
                    opening,
                    trigger: trigger.clone(),
                    field: field.clone(),
                });
            }
            ProfileTitleEvent::Change(value) if title.editing.is_some() => {
                if let Some(draft) = &mut title.draft {
                    draft.value.clone_from(value);
                    if !draft.dirty() {
                        title.error = None;
                        title.recovered = false;
                    }
                }
            }
            ProfileTitleEvent::Cancel => {
                if let Some(edit) = title.editing.take() {
                    title.draft = edit.opening.dirty().then_some(edit.opening);
                    if title.draft.is_none() {
                        title.error = None;
                        title.recovered = false;
                    }
                    title.latest = None;
                    edit.trigger.focus(window, cx);
                }
            }
            ProfileTitleEvent::Submit | ProfileTitleEvent::Blur => {
                if matches!(event, ProfileTitleEvent::Blur)
                    && !title
                        .editing
                        .as_ref()
                        .is_some_and(|edit| !edit.field.contains_focused(window, cx))
                {
                    return None;
                }
                if title.editing.is_some()
                    && let Some(draft) = &mut title.draft
                {
                    // Pointer dismissal can run before the queued Change event.
                    draft.value = input.read(cx).value().to_string();
                }
                return title.submit();
            }
            ProfileTitleEvent::Review if title.dirty_draft().is_some() => {
                title.editing = None;
                title.stage = ProfileTitleStage::Reviewing;
                return Some(ProfileTitleRequest::Review);
            }
            ProfileTitleEvent::Discard => {
                if let Some(latest) = title.latest.take() {
                    title.editing = None;
                    title.draft = None;
                    title.error = None;
                    title.recovered = false;
                    self.accept_profile(latest);
                }
            }
            ProfileTitleEvent::Keep => {
                if let Some(latest) = title.latest.take() {
                    if let Some(draft) = &mut title.draft {
                        draft.original = latest.title.clone().unwrap_or_default();
                        draft.revision = latest.revision;
                    }
                    title.error = None;
                    self.accept_profile(latest);
                    return self.profile_title.submit();
                }
            }
            _ => {}
        }
        None
    }

    pub(crate) fn finish_profile_title_save(&mut self, result: Result<PersonalProfile, String>) {
        if self.profile_title.stage != ProfileTitleStage::Saving {
            return;
        }
        self.profile_title.stage = ProfileTitleStage::Idle;
        match result {
            Ok(profile)
                if self
                    .profile
                    .as_ref()
                    .is_some_and(|current| current.id == profile.id) =>
            {
                self.profile_title.draft = None;
                self.profile_title.error = None;
                self.profile_title.recovered = false;
                self.accept_profile(profile);
            }
            Ok(_) => {
                self.profile_title.error =
                    Some("The active identity changed. Reload your profile.".into());
            }
            Err(message) => self.profile_title.error = Some(message),
        }
    }

    pub(crate) fn finish_profile_title_review(&mut self, result: Result<PersonalProfile, String>) {
        if self.profile_title.stage != ProfileTitleStage::Reviewing {
            return;
        }
        self.profile_title.stage = ProfileTitleStage::Idle;
        match result {
            Ok(profile)
                if self
                    .profile
                    .as_ref()
                    .is_some_and(|current| current.id == profile.id) =>
            {
                self.accept_profile(profile);
                self.profile_title.latest.clone_from(&self.profile);
            }
            Ok(_) => {
                self.profile_title.error =
                    Some("The active identity changed. Reopen your profile.".into());
            }
            Err(message) => self.profile_title.error = Some(message),
        }
    }
}

#[derive(Clone)]
pub(super) struct ProfileTitleFocus {
    trigger: FocusHandle,
    field: FocusHandle,
}

impl ProfileTitleFocus {
    pub(super) fn for_window(window: &mut Window, cx: &mut App) -> Self {
        window
            .use_keyed_state("desktop-profile-title-focus", cx, |_, cx| Self {
                trigger: cx.focus_handle().tab_stop(true),
                field: cx.focus_handle(),
            })
            .read(cx)
            .clone()
    }
}

impl SettingsContent {
    pub(super) fn desktop_profile_title(
        &self,
        theme: &Theme,
        profile: &PersonalProfile,
        focus: &ProfileTitleFocus,
    ) -> impl IntoElement {
        let title = &self.settings.profile_title;
        let dirty = title.dirty_draft();
        let value = dirty
            .map(|draft| draft.value.as_str())
            .or(profile.title.as_deref())
            .unwrap_or_default();
        let label = if value.is_empty() {
            "Add a title"
        } else {
            value
        };
        let saving = title.stage == ProfileTitleStage::Saving;
        let reviewing = title.stage == ProfileTitleStage::Reviewing;
        let disabled = saving || reviewing || title.storage_loading;
        let mut field = div()
            .id("desktop-profile-title-field")
            .track_focus(&focus.field)
            .w_full()
            .min_w_0();
        if let Some(input) = self
            .title_input
            .as_ref()
            .filter(|_| title.editing.is_some())
        {
            let on_cancel = self.on_event.clone();
            let on_outside = self.on_event.clone();
            field = field
                .on_mouse_down_out(move |event, window, cx| {
                    if event.button == MouseButton::Left
                        && let Some(run) = &on_outside
                    {
                        run(
                            &SettingsEvent::ProfileTitle(ProfileTitleEvent::Submit),
                            window,
                            cx,
                        );
                    }
                })
                .child(
                    div()
                        .capture_action(move |_: &Escape, window, cx| {
                            cx.stop_propagation();
                            if let Some(run) = &on_cancel {
                                run(
                                    &SettingsEvent::ProfileTitle(ProfileTitleEvent::Cancel),
                                    window,
                                    cx,
                                );
                            }
                        })
                        .child(
                            Input::new(input)
                                .id("desktop-profile-title-input")
                                .accessibility_id("desktop-profile-title-input")
                                .aria_label("Title")
                                .h(px(28.))
                                .w_full()
                                .min_w_0()
                                .rounded_sm()
                                .bg(theme.background)
                                .px(px(5.))
                                .py_0()
                                .line_height(px(24.)),
                        ),
                );
        } else {
            field = field.child(
                self.desktop_button(
                    "desktop-profile-edit-title",
                    SettingsEvent::ProfileTitle(ProfileTitleEvent::Begin {
                        trigger: focus.trigger.clone(),
                        field: focus.field.clone(),
                    }),
                )
                .accessibility_label("Edit title")
                .tooltip(label.to_owned())
                .track_focus(&focus.trigger)
                .disabled(disabled)
                .ghost()
                .h(px(28.))
                .w_full()
                .min_w_0()
                .rounded_sm()
                .px_1p5()
                .py_0p5()
                .child(
                    div()
                        .w_full()
                        .truncate()
                        .text_sm()
                        .line_height(px(24.))
                        .when(value.is_empty(), |text| {
                            text.text_color(theme.muted_foreground)
                        })
                        .child(label.to_owned()),
                ),
            );
        }
        if saving {
            field = field.child(
                div()
                    .id("desktop-profile-title-saving")
                    .test_support()
                    .role(Role::Status)
                    .aria_label("Saving…")
                    .px_1p5()
                    .py_0p5()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("Saving…"),
            );
        }
        let failed = title.error.is_some() || title.storage_error && dirty.is_some();
        if !saving && (failed || title.recovered || dirty.is_some() && title.editing.is_none()) {
            let message = if failed {
                let storage_error = title.storage_error.then_some(if cfg!(target_arch = "wasm32") {
                    "This draft could not be retained in the browser. Keep Profile open and retry saving."
                } else {
                    "This draft could not be retained on this device. Keep Profile open and retry saving."
                });
                [
                    title.error.as_deref(),
                    storage_error,
                    Some("Your value is kept."),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" ")
            } else if title.recovered {
                "Recovered unsaved value.".to_owned()
            } else {
                "Not saved yet.".to_owned()
            };
            field = field.child(
                title_notice(theme)
                    .child(
                        div()
                            .id("desktop-profile-title-recovery")
                            .test_support()
                            .role(if failed { Role::Alert } else { Role::Status })
                            .aria_label(message.clone())
                            .when(failed, |text| text.text_color(theme.danger))
                            .child(message),
                    )
                    .when(dirty.is_some(), |panel| {
                        panel.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_x_2()
                                .gap_y_1()
                                .child(self.profile_title_button(
                                    theme,
                                    "desktop-profile-title-retry",
                                    "Retry",
                                    disabled,
                                    ProfileTitleEvent::Submit,
                                ))
                                .child(self.profile_title_button(
                                    theme,
                                    "desktop-profile-title-review",
                                    if reviewing {
                                        "Loading saved value…"
                                    } else {
                                        "Review saved value"
                                    },
                                    disabled,
                                    ProfileTitleEvent::Review,
                                )),
                        )
                    }),
            );
        }
        if let Some(latest) = &title.latest {
            field = field.child(
                title_notice(theme)
                    .id("desktop-profile-title-conflict")
                    .test_support()
                    .role(Role::Group)
                    .aria_label("Title conflict review")
                    .items_start()
                    .child(review_value(
                        "Latest saved: ",
                        latest.title.as_deref().unwrap_or_default(),
                    ))
                    .child(review_value("Your unsaved value: ", value))
                    .child(self.profile_title_button(
                        theme,
                        "desktop-profile-title-discard",
                        "Discard draft and use saved value",
                        disabled,
                        ProfileTitleEvent::Discard,
                    ))
                    .child(self.profile_title_button(
                        theme,
                        "desktop-profile-title-keep",
                        "Keep my value and retry",
                        disabled,
                        ProfileTitleEvent::Keep,
                    )),
            );
        }
        field
    }

    fn profile_title_button(
        &self,
        theme: &Theme,
        id: &'static str,
        label: &'static str,
        disabled: bool,
        event: ProfileTitleEvent,
    ) -> gpui_kit::component::button::Button {
        self.desktop_button(id, SettingsEvent::ProfileTitle(event))
            .accessibility_label(label)
            .ghost()
            .xsmall()
            .max_w_full()
            .h_auto()
            .min_h(px(24.))
            .child(div().min_w_0().whitespace_normal().child(label))
            .when(!disabled, |button| button.text_color(theme.info))
            .disabled(disabled)
    }
}

fn title_notice(theme: &Theme) -> Div {
    div()
        .my_1p5()
        .p_2()
        .w_full()
        .min_w_0()
        .rounded_sm()
        .border_1()
        .border_color(theme.border)
        .bg(theme.background)
        .text_xs()
        .flex()
        .flex_col()
        .gap_1p5()
}

fn review_value(label: &'static str, value: &str) -> impl IntoElement {
    let value = if value.is_empty() { "Empty" } else { value };
    StyledText::new(format!("{label}{value}")).with_highlights([(
        label.len()..label.len() + value.len(),
        HighlightStyle {
            font_weight: Some(FontWeight::SEMIBOLD),
            ..Default::default()
        },
    )])
}
