use super::*;
use boardcraft_mobile_edit_client::teams::{
    DirectoryAction, DirectoryRequest, KeyOperation as Op, KeyStatus,
};
use gpui_kit::{
    WeakEntity,
    component::input::{Textarea, TextareaState},
};

pub(super) struct Keys {
    owner: WeakEntity<Workspace>,
    transport: Rc<dyn WorkspaceTransport>,
    session: Session,
    focus: FocusHandle,
    user: Option<Uuid>,
    role: String,
    status: Option<KeyStatus>,
    visible: Option<Entity<InputState>>,
    busy: Option<Op>,
    copying: bool,
    generation: u64,
    reload: bool,
    notice: String,
    confirm: Option<Op>,
    fields: [Entity<InputState>; 4],
    config: Entity<TextareaState>,
    copied: Option<(usize, bool)>,
    share: bool,
}

impl Workspace {
    pub fn open_api_keys(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.desktop.account_open = false;
        self.directory = None;
        self.sharing = None;
        let owner = cx.weak_entity();
        self.api_keys=Some(cx.new(|cx| {
            let focus=cx.focus_handle();
            focus.focus(w,cx);
            let origin=self.session.web_origin();
            let mcp=format!("{origin}/mcp");
            let config=format!("{{\n  \"url\": \"{mcp}\",\n  \"transport\": \"streamable-http\",\n  \"headers\": {{\n    \"Authorization\": \"Bearer ${{BOARDCRAFT_API_KEY}}\"\n  }}\n}}");
            let fields=[format!("{origin}/graphql"),mcp,format!("{origin}/web/settings/api-keys"),format!("{origin}/v2")].map(|text|cx.new(|cx|InputState::new(w,cx).default_value(text)));
            for field in &fields {
                cx.subscribe_in(field,w,|_,field,event,w,cx| {
                    if matches!(event,InputEvent::Focus){field.update(cx,|i,cx|i.select_all(w,cx));}
                }).detach();
            }
            let config=cx.new(|cx|TextareaState::new(w,cx).rows(7).default_value(config));
            let mut keys=Keys{owner,session:self.session.clone(),transport:self.services.clone(),focus,user:None,role:String::new(),status:None,visible:None,busy:None,copying:false,generation:0,reload:false,notice:String::new(),confirm:None,fields,config,copied:None,share:false};
            cx.observe_window_activation(w,|s:&mut Keys,w,cx|{
                if !w.is_window_active(){s.hide(cx);}
            }).detach();
            keys.request(Op::Status,false,w,cx);
            keys
        }));
        cx.emit(WorkspaceEvent::ApiKeysChanged(true));
        cx.notify();
    }
}
impl Keys {
    fn hide(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        self.reload |= self.busy.take().is_some();
        self.visible = None;
        self.copying = false;
        self.confirm = None;
        self.notice.clear();
        self.copied = None;
        cx.notify();
    }
    pub(super) fn back(&mut self, cx: &mut Context<Self>) {
        if self.share {
            self.share = false;
            cx.notify();
            return;
        }
        if self.confirm.is_some() || self.visible.is_some() || self.busy == Some(Op::Reveal) {
            self.hide(cx);
            return;
        }
        self.hide(cx);
        let owner = self.owner.clone();
        let this = cx.entity();
        cx.defer(move |cx| {
            _ = owner.update(cx, |v, cx| {
                if v.api_keys.as_ref() == Some(&this) {
                    v.api_keys = None;
                    cx.emit(WorkspaceEvent::ApiKeysChanged(false));
                    cx.notify();
                }
            });
        });
    }
    fn reveal(&mut self, token: String, w: &mut Window, cx: &mut Context<Self>) {
        let field = cx.new(|cx| InputState::new(w, cx).default_value(token));
        cx.subscribe_in(&field, w, |_, field, event, w, cx| {
            if matches!(event, InputEvent::Focus) {
                field.update(cx, |i, cx| i.select_all(w, cx));
            }
        })
        .detach();
        self.visible = Some(field);
    }
    fn copy(&mut self, index: usize, text: String, w: &mut Window, cx: &mut Context<Self>) {
        let generation = self.generation;
        let write = self.session.copy_text_to_clipboard(text.clone(), cx);
        cx.spawn_in(w,async move|this,cx|{
            let ok=write.await;
            _=this.update_in(cx,|s,w,cx|{
                if generation!=s.generation{return}
                if index==5{
                    s.busy=None;
                    s.copying=false;
                    s.notice=if ok{"API key copied. Keep it secret and secure."}else{
                        s.reveal(text,w,cx);
                        if let Some(field)=&s.visible{field.update(cx,|i,cx|{i.focus(w,cx);i.select_all(w,cx);});}
                        "Automatic copy is unavailable. Select and copy the visible key, then Hide it."
                    }.into();
                }else{
                    s.copied=Some((index,ok));
                    if !ok {
                        if let Some(field)=s.fields.get(index){field.update(cx,|i,cx|{i.focus(w,cx);i.select_all(w,cx);});}
                        else{s.config.update(cx,|i,cx|{i.focus(w,cx);i.select_all(w,cx);});}
                    }
                }
                cx.notify();
            });
        }).detach();
    }
    fn request(&mut self, operation: Op, copy: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() || operation != Op::Status && (self.reload || self.status.is_none())
        {
            return;
        }
        let revision = self.status.as_ref().map_or(0, |s| s.revision);
        self.generation += 1;
        let generation = self.generation;
        self.busy = Some(operation);
        self.copying = copy;
        self.confirm = None;
        self.notice.clear();
        if copy && let Some(field) = &self.visible {
            self.copy(5, field.read(cx).value().to_string(), w, cx);
            return;
        }
        self.visible = None;
        let response = self.transport.directory(DirectoryRequest {
            query: Default::default(),
            action: Some(DirectoryAction::ApiKey {
                operation,
                revision,
            }),
        });
        cx.spawn_in(w,async move |this,cx|{
            let result=response.await;
            _=this.update_in(cx,|s,w,cx|{
                if generation!=s.generation{return}
                s.busy=None;
                s.copying=false;
                s.reload=true;
                match result{
                    Err(EditError::SessionRejected)=>{
                        _=s.owner.update(cx,|_,cx|cx.emit(WorkspaceEvent::SessionRejected));
                    }
                    Ok(page) if s.user.is_some_and(|u|u!=page.current)=>{
                        s.status=None;
                        s.notice="The identity changed. Close and reopen API keys.".into();
                    }
                    Ok(page) if page.error.is_some()=>{
                        s.status=None;
                        s.notice=page.error.unwrap_or_default();
                    }
                    Ok(page) if page.key.is_some()=>{
                        s.user=Some(page.current);
                        s.role=page.role;
                        let mut key=page.key.unwrap_or_default();
                        let secret=key.secret.take();
                        s.status=Some(key);
                        s.reload=false;
                        match operation{
                            Op::Create=>s.notice="API key generated. Use Show or Copy when you need it.".into(),
                            Op::Regenerate=>s.notice="API key regenerated. The previous key no longer works. Update your clients.".into(),
                            Op::Revoke=>s.notice="API key revoked. Existing clients can no longer use it.".into(),
                            Op::Reveal=>if let Some(token)=secret{
                                if copy {
                                    s.busy=Some(Op::Reveal);
                                    s.copying=true;
                                    s.copy(5,token,w,cx);
                                }else{s.reveal(token,w,cx);}
                            }else{s.reload=true;},
                            _=>()
                        }
                    }
                    _=>s.notice="Could not load API key status.".into()
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
fn action(
    cx: &Context<Keys>,
    id: &'static str,
    label: &'static str,
    f: impl Fn(&mut Keys, &mut Window, &mut Context<Keys>) + 'static,
) -> Button {
    Button::new(id)
        .accessibility_id(id)
        .label(label)
        .on_click(cx.listener(move |s, _, w, cx| {
            f(s, w, cx);
            cx.notify()
        }))
}
impl Keys {
    fn connection(
        &self,
        index: usize,
        id: &'static str,
        label: &'static str,
        compact: bool,
        cx: &Context<Self>,
    ) -> gpui_kit::Div {
        let field = div()
            .flex()
            .flex_col()
            .gap_1()
            .min_w_0()
            .when(compact, |d| d.w_full())
            .when(!compact, |d| d.flex_1())
            .child(label);
        let (field, text) = if index == 4 {
            (
                field.child(
                    Textarea::new(&self.config)
                        .readonly(true)
                        .w_full()
                        .aria_label(label),
                ),
                self.config.read(cx).value().to_string(),
            )
        } else {
            (
                field.child(
                    Input::new(&self.fields[index])
                        .readonly(true)
                        .w_full()
                        .aria_label(label),
                ),
                self.fields[index].read(cx).value().to_string(),
            )
        };
        div()
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap_3()
                    .when(compact, |d| d.flex_col())
                    .child(field)
                    .child(action(
                        cx,
                        id,
                        match index {
                            2 => "Copy link",
                            4 => "Copy configuration",
                            _ => "Copy endpoint",
                        },
                        move |s, w, cx| s.copy(index, text.clone(), w, cx),
                    )),
            )
            .when_some(self.copied.filter(|(n, _)| *n == index), |d, (_, ok)| {
                d.child(div().text_xs().child(if ok {
                    "Copied."
                } else {
                    "Automatic copy is unavailable. Select and copy the text manually."
                }))
            })
    }
}
impl Render for Keys {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (top, bottom, left, mobile) =
            self.owner
                .upgrade()
                .map_or((px(0.), px(0.), px(0.), false), |o| {
                    let v = o.read(cx);
                    if v.presentation.is_touch() {
                        (v.safe_top, v.safe_bottom, px(0.), true)
                    } else {
                        (
                            px(48.),
                            px(0.),
                            v.navigation.read(cx).visible_width(w),
                            false,
                        )
                    }
                });
        let compact = mobile || w.viewport_size().width - left <= px(700.);
        let row = || div().flex().flex_wrap().items_center().gap_2();
        let heading = |text: &'static str| {
            div()
                .text_base()
                .font_weight(FontWeight::SEMIBOLD)
                .child(text)
        };
        let card = || {
            div()
                .flex()
                .flex_col()
                .gap_3()
                .rounded_sm()
                .p_4()
                .border_1()
                .border_color(cx.theme().border)
        };
        let mut body=div().flex().flex_col().gap_4().w_full().max_w(px(1120.)).p(px(if compact{16.}else{40.})).child(row().mb_2()
            .child(div().flex_1().text_2xl().font_weight(FontWeight::SEMIBOLD).child("API keys"))
            .child(action(cx,"key-share","Share",|s,_,cx|{s.hide(cx);s.share=true;}))
            .child(action(cx,"key-close","Close",|s,_,cx|{s.hide(cx);s.back(cx)}).ghost()))
            .child(heading("Personal API key"))
            .child("This GraphQL API key belongs only to you. It grants access to every query and mutation you’re allowed to perform, with your current Boardcraft role. You have one key, shared by GraphQL and MCP.");
        let disabled = self.busy.is_some() || self.reload;
        let mut footer = row().child(
            action(cx, "key-reload", "Reload key status", |s, w, cx| {
                s.request(Op::Status, false, w, cx)
            })
            .disabled(self.busy.is_some()),
        );
        if let Some(key) = &self.status {
            if key.prefix.is_some() {
                let showing = self.visible.is_some();
                let pending = self.busy == Some(Op::Reveal) && !self.copying;
                let token = div()
                    .min_w_0()
                    .when(!compact, |d| d.flex_1())
                    .when(compact, |d| d.w_full());
                let token = if let Some(field) = &self.visible {
                    token.child(
                        Input::new(field)
                            .id("key-visible")
                            .readonly(true)
                            .aria_label("API key (visible)")
                            .w_full(),
                    )
                } else {
                    token.child(
                        div()
                            .id("key-hidden")
                            .test_support()
                            .aria_label("API key (hidden)")
                            .truncate()
                            .child("••••••••••••••••••••••••••••••••"),
                    )
                };
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .when(compact, |d| d.flex_col())
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .border_1()
                        .border_color(cx.theme().border)
                        .child(token)
                        .child(
                            row()
                                .child(
                                    action(cx, "key-rotate", "Regenerate", |s, _, _| {
                                        s.confirm = Some(Op::Regenerate)
                                    })
                                    .disabled(disabled)
                                    .small(),
                                )
                                .child(
                                    action(
                                        cx,
                                        "key-copy",
                                        if self.copying { "Copying…" } else { "Copy" },
                                        |s, w, cx| s.request(Op::Reveal, true, w, cx),
                                    )
                                    .disabled(disabled)
                                    .small(),
                                )
                                .child(
                                    action(
                                        cx,
                                        "key-show",
                                        if showing {
                                            "Hide"
                                        } else if pending {
                                            "Cancel"
                                        } else {
                                            "Show"
                                        },
                                        move |s, w, cx| {
                                            if showing || pending {
                                                s.hide(cx)
                                            } else {
                                                s.request(Op::Reveal, false, w, cx)
                                            }
                                        },
                                    )
                                    .disabled(!showing && !pending && disabled)
                                    .small(),
                                ),
                        ),
                );
                footer = footer.child(
                    action(cx, "key-revoke", "Revoke key", |s, _, _| {
                        s.confirm = Some(Op::Revoke)
                    })
                    .disabled(disabled)
                    .text_color(cx.theme().danger),
                );
            } else {
                body=body.child(card().child("No active API key. Generate one only when you’re ready to connect a client.")
                .child(div().child(action(cx,"key-create",if self.busy==Some(Op::Create){"Generating…"}else{"Generate API key"},|s,w,cx|s.request(Op::Create,false,w,cx)).primary().disabled(disabled))));
            }
            let meta = |label: &'static str, value: String| {
                div()
                    .min_w_0()
                    .child(div().text_color(cx.theme().muted_foreground).child(label))
                    .child(value)
            };
            body = body
                .child(
                    div().bg(cx.theme().muted).px_3().py_2().rounded_sm().child(
                        "Keep this key secret and secure. Anyone holding it can act as you.",
                    ),
                )
                .child(
                    row()
                        .gap_x_6()
                        .gap_y_3()
                        .text_xs()
                        .child(meta("User", self.user.unwrap_or_default().to_string()))
                        .child(meta(
                            "Role",
                            match self.role.as_str() {
                                "owner" => "Admin",
                                "viewer" => "Viewer",
                                "guest" => "Guest",
                                _ => "Member",
                            }
                            .into(),
                        ))
                        .when_some(key.prefix.clone(), |d, p| d.child(meta("Key prefix", p)))
                        .when_some(key.created.clone(), |d, p| d.child(meta("Created", p)))
                        .when(key.prefix.is_some(), |d| {
                            d.child(meta(
                                "Last used",
                                key.used.clone().unwrap_or_else(|| "Not used yet".into()),
                            ))
                        }),
                );
        } else if self.busy.is_some() {
            body = body.child("Loading API key status…");
        }
        if self.reload {
            body = body.child(
                "Reload key status before trying again. The server may have accepted the action.",
            );
        }
        body=body.child(footer)
            .when(!self.notice.is_empty(),|d|d.child(self.notice.clone()))
            .child(heading("Connect GraphQL or your agent").mt_4())
            .child("Use the same key in the Authorization: Bearer ${BOARDCRAFT_API_KEY} header. Never put a key in a URL.")
            .child(self.connection(0,"key-endpoint","GraphQL endpoint",compact,cx))
            .child(self.connection(3,"key-v2","Monday-compatible GraphQL endpoint",compact,cx))
            .child(self.connection(1,"key-mcp","MCP endpoint",compact,cx))
            .child("MCP uses Streamable HTTP. The available tools share Boardcraft’s existing operations and permissions. Key management is available only here.")
            .child(self.connection(4,"key-config","Client-neutral MCP configuration",compact,cx))
            .child(div().text_color(cx.theme().muted_foreground).child("Adapt these fields to your client’s configuration format. Set BOARDCRAFT_API_KEY in that client’s environment. Some clients require their own environment-variable syntax. This example never contains your actual key."))
            .child(card().mt_4().child(heading("Account access"))
                .child("Your key uses your current account permissions. Logging out ends this session and leaves your API key active.")
                .child("Hiding or leaving this page clears the key from this page. Your clipboard and any client you copied it into retain their copies."));
        div().id("api-keys").absolute().top(if mobile {px(0.)} else {top}).bottom_0().when(mobile,|d|d.pt(top).pb(bottom)).left(left).right_0().occlude().bg(cx.theme().background).text_color(cx.theme().foreground).text_sm()
            .track_focus(&self.focus)
            .on_mouse_down_out(cx.listener(|s,_,_,cx|{
                s.share=false;
                s.hide(cx);
                s.back(cx);
            }))
            .on_key_down(cx.listener(|s,e:&gpui_kit::KeyDownEvent,_,cx|{if e.keystroke.key=="escape"{cx.stop_propagation();s.back(cx)}}))
            .child(div().id("key-scroll").size_full().overflow_y_scroll().child(body))
            .when(self.share||self.confirm.is_some(),|d|{
                let panel=card().bg(cx.theme().background).w_full().max_w(px(460.));
                let panel=if let Some(op)=self.confirm{
                    let rotate=op==Op::Regenerate;
                    panel.child(heading(if rotate{"Regenerate API key?"}else{"Revoke API key?"}))
                    .child(if rotate{"The current key will stop working immediately. Any GraphQL or MCP clients using it must be updated with the new key."}else{"The current key will stop working immediately for every GraphQL and MCP client. You can explicitly generate a new key later."})
                    .child(row().justify_end().child(action(cx,"key-cancel","Cancel",|s,_,_|s.confirm=None)).child(action(cx,"key-confirm",if rotate{"Regenerate key"}else{"Revoke key"},move|s,w,cx|s.request(op,false,w,cx)).text_color(cx.theme().danger)))
                }else{
                    panel.child(heading("Share API keys settings link"))
                        .child("This link opens each person's own API keys settings. It never includes a key or grants access.")
                        .child(self.connection(2,"key-link","API keys settings",true,cx))
                        .child(action(cx,"key-link-close","Close",|s,_,cx|s.back(cx)))
                };
                d.child(div().absolute().inset_0().occlude().bg(cx.theme().overlay).flex().items_center().justify_center().p_4().child(panel))
            })
    }
}
