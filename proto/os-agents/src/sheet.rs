//! Sheets over the app: New session (harness, folder, model, in this app or in a terminal), Rename,
//! and the confirms of destructive actions (delete a session, stop or kill an agent). A sheet holds the
//! keyboard: Tab moves between its fields, Enter does it, Esc closes it.
use crate::i18n::t;
use crate::model::*;
use crate::sessions::{folder_name, projects};
use crate::signin::{self, Effect, End, Ev, Flow, Stage};
use crate::{keycap, label, title_of, Hub};
use gpui::{actions, div, prelude::*, px, AnyElement, App, Context, Entity, Focusable, KeyBinding, MouseButton, SharedString, Window};
use os_ui::icons::{icon, Icon};
use os_ui::input::{TextInput, TextInputEvent};
use os_ui::style;

actions!(os_agents_sheet, [SheetNext, SheetPrev, SheetUp, SheetDown]);

const CONTEXT: &str = "AgentsSheet";
const HARNESSES: [Harness; 3] = [Harness::Claude, Harness::Codex, Harness::OpenCode];
const SUGGEST_MAX: usize = 6;

/// Registers the sheet keys; they outrank the input's own up/down inside a sheet.
pub fn bind_keys(cx: &mut App) {
    let context = Some("AgentsSheet > OsTextInput");
    cx.bind_keys([
        KeyBinding::new("tab", SheetNext, context),
        KeyBinding::new("shift-tab", SheetPrev, context),
        KeyBinding::new("up", SheetUp, context),
        KeyBinding::new("down", SheetDown, context),
    ]);
}

pub struct NewSheet {
    harness: Harness,
    /// 0 harness, 1 folder, 2 model, 3 where.
    field: usize,
    folder: Entity<TextInput>,
    model: Entity<TextInput>,
    in_app: bool,
    /// Which harnesses have an ACP agent (checked off the UI thread); None while checking.
    acp: Option<[bool; 3]>,
    /// Folder suggestions: recent project folders, or the typed folder's subfolders.
    suggest: Vec<String>,
    suggest_sel: Option<usize>,
    gen: u64,
    error: Option<&'static str>,
}

pub enum Confirm {
    Delete(Session),
    Stop { pid: i32, force: bool, name: String },
    DiscardBay(String),
}

/// An in-app sign-in (signin.rs): the login command's progress, the link, a code field when asked.
pub struct SignInSheet {
    pub harness: Harness,
    pub flow: Flow,
    pub code: Entity<TextInput>,
    /// The running login command (None until it started); dropping it ends the command.
    pub login: Option<signin::Login>,
    pub tok: u64,
}

pub enum Sheet {
    New(NewSheet),
    Rename { key: (Harness, String), input: Entity<TextInput> },
    Confirm(Confirm),
    SignIn(SignInSheet),
}

impl Sheet {
    pub fn has_focus(&self, window: &Window, cx: &App) -> bool {
        match self {
            Sheet::New(n) => n.folder.read(cx).focus_handle(cx).is_focused(window) || n.model.read(cx).focus_handle(cx).is_focused(window),
            Sheet::Rename { input, .. } => input.read(cx).focus_handle(cx).is_focused(window),
            Sheet::Confirm(_) => false,
            Sheet::SignIn(s) => s.code.read(cx).focus_handle(cx).is_focused(window),
        }
    }
}

/// The harness's name in a "{}" string of the table.
fn named(key: &'static str, h: Harness) -> String {
    t(key).replace("{}", h.name())
}

fn expand(dir: &str) -> String {
    let d = dir.trim();
    if d == "~" {
        return home().to_string_lossy().into_owned();
    }
    match d.strip_prefix("~/") {
        Some(rest) => home().join(rest).to_string_lossy().into_owned(),
        None => d.to_string(),
    }
}

fn shown(dir: &str) -> String {
    let h = home().to_string_lossy().into_owned();
    match dir.strip_prefix(&h) {
        Some("") => "~".into(),
        Some(rest) if rest.starts_with('/') => format!("~{rest}"),
        _ => dir.to_string(),
    }
}

/// Subfolders of the typed path's folder that start with its last part (hidden ones only when asked).
fn subdirs(typed: &str) -> Vec<String> {
    let full = expand(typed);
    let (parent, prefix) = match full.rfind('/') {
        Some(i) => (&full[..=i], &full[i + 1..]),
        None => return Vec::new(),
    };
    let Ok(rd) = std::fs::read_dir(parent) else { return Vec::new() };
    let lower = prefix.to_lowercase();
    let mut out: Vec<String> = rd
        .flatten()
        .filter(|e| e.file_type().map_or(false, |t| t.is_dir()))
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|n| (!n.starts_with('.') || prefix.starts_with('.')) && n.to_lowercase().starts_with(&lower) && !n.contains('\n'))
        .map(|n| format!("{parent}{n}"))
        .collect();
    out.sort();
    out.truncate(SUGGEST_MAX);
    out
}

impl Hub {
    fn sheet_input(&mut self, placeholder: &str, text: &str, window: &mut Window, cx: &mut Context<Self>) -> Entity<TextInput> {
        let input = cx.new(|cx| TextInput::new(cx, placeholder.to_string()));
        input.update(cx, |i, cx| {
            i.set_single_line(cx);
            if !text.is_empty() {
                i.set_text(text.to_string(), window, cx);
            }
        });
        cx.subscribe_in(&input, window, |this: &mut Hub, input, ev: &TextInputEvent, window, cx| this.on_sheet_input(input.clone(), ev, window, cx)).detach();
        input
    }

    /// Ctrl+N or the New session key: the New session sheet, on `harness` (or the page's, or Claude Code).
    pub fn open_new_sheet(&mut self, harness: Option<Harness>, window: &mut Window, cx: &mut Context<Self>) {
        let harness = harness.or(self.harness).filter(|h| HARNESSES.contains(h)).unwrap_or_else(|| HARNESSES.into_iter().find(|h| self.snap.installed.has(*h)).unwrap_or(Harness::Claude));
        let start = self.project.clone().or_else(|| projects(&self.snap.sessions, Some(harness)).into_iter().next()).unwrap_or_else(|| home().to_string_lossy().into_owned());
        let folder = self.sheet_input(t("folder_ph"), &shown(&start), window, cx);
        let model = self.sheet_input(t("model_ph"), "", window, cx);
        let recent = projects(&self.snap.sessions, None).into_iter().take(SUGGEST_MAX).collect();
        self.sheet = Some(Sheet::New(NewSheet { harness, field: 1, folder: folder.clone(), model, in_app: true, acp: None, suggest: recent, suggest_sel: None, gen: 0, error: None }));
        window.focus(&folder.read(cx).focus_handle(cx), cx);
        self.project_menu = false;
        self.bg(cx, || HARNESSES.map(|h| crate::acp::command(h).is_some()), |this, acp, _cx| {
            if let Some(Sheet::New(n)) = this.sheet.as_mut() {
                n.acp = Some(acp);
            }
        });
    }

    /// F2 or the reader's rename key: rename the open (or selected) session.
    pub fn open_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.reader.session.clone().filter(|_| self.reader.open).or_else(|| self.selected().cloned()) else { return };
        let input = self.sheet_input(t("rename_ph"), &title_of(&s), window, cx);
        input.update(cx, |i, cx| {
            let n = i.text().len();
            i.select_range(0..n, window, cx);
        });
        window.focus(&input.read(cx).focus_handle(cx), cx);
        self.sheet = Some(Sheet::Rename { key: s.key(), input });
    }

    /// Delete key: confirm deleting the open (or selected) session.
    pub fn ask_delete(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.reader.session.clone().filter(|_| self.reader.open).or_else(|| self.selected().cloned()) else { return };
        let key = s.key();
        let running = self.snap.live.iter().any(|l| l.session.as_ref() == Some(&key)) || self.chat_busy(&key);
        if s.harness == Harness::Os && self.snap.os_current.as_deref() == Some(s.id.as_str()) {
            self.set_status(t("why_shell"), true, cx);
        } else if running {
            self.set_status(t("why_running"), true, cx);
        } else if !valid_id(s.harness, &s.id) {
            self.set_status(t("why_id"), true, cx);
        } else {
            self.sheet = Some(Sheet::Confirm(Confirm::Delete(s)));
        }
    }

    /// The bays section's discard key: confirm first (discarding is irreversible).
    pub fn ask_discard_bay(&mut self, name: String, _cx: &mut Context<Self>) {
        self.sheet = Some(Sheet::Confirm(Confirm::DiscardBay(name)));
    }

    pub fn ask_stop(&mut self, pid: i32, force: bool, name: String, _cx: &mut Context<Self>) {
        self.sheet = Some(Sheet::Confirm(Confirm::Stop { pid, force, name }));
    }

    fn close_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Closing a sign-in cancels it: its login command is ended.
        if let Some(Sheet::SignIn(s)) = self.sheet.take() {
            if let Some(l) = &s.login {
                l.cancel();
            }
        }
        window.focus(&self.focus, cx);
    }

    /// The sign-in key of an account: Claude Code and Codex sign in right here (the sign-in sheet), the
    /// others in a floating terminal.
    pub fn start_sign_in(&mut self, h: Harness, window: &mut Window, cx: &mut Context<Self>) {
        if !signin::in_app(h) {
            self.sign_in_terminal(h, cx);
            return;
        }
        self.close_sheet(window, cx);
        self.project_menu = false;
        let tok = signin::next_tok();
        let code = self.sheet_input(t("code_ph"), "", window, cx);
        self.sheet = Some(Sheet::SignIn(SignInSheet { harness: h, flow: Flow::default(), code, login: None, tok }));
        let (tx, rx) = async_channel::unbounded::<Ev>();
        let tx2 = tx.clone();
        self.bg(cx, move || signin::Login::start(h, tx), move |this, r, _cx| match r {
            Ok(login) => match this.sheet.as_mut() {
                Some(Sheet::SignIn(s)) if s.tok == tok => s.login = Some(login),
                // Closed meanwhile: dropping it ends the command.
                _ => drop(login),
            },
            Err(e) => {
                log::warn!("[sign in] could not start: {e}");
                let _ = tx2.try_send(Ev::NoStart);
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(ev) = rx.recv().await {
                if this.update_in(cx, |v, window, cx| v.on_sign_in(tok, ev, window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn on_sign_in(&mut self, tok: u64, ev: Ev, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Sheet::SignIn(s)) = self.sheet.as_mut() else { return };
        if s.tok != tok {
            return;
        }
        let h = s.harness;
        match s.flow.apply(ev) {
            Effect::None => {}
            Effect::Open(url) => self.bg(cx, move || crate::actions::open_url(&url), |_, r, _| {
                if let Err(e) = r {
                    log::warn!("[sign in] could not open the browser: {e}");
                }
            }),
            Effect::FocusCode => {
                let f = s.code.read(cx).focus_handle(cx);
                window.focus(&f, cx);
            }
            Effect::SignedIn => {
                self.close_sheet(window, cx);
                self.set_status(named("signed_in_to", h), false, cx);
                self.ctl_refresh();
            }
        }
        cx.notify();
    }

    /// A sign-in in a floating terminal; when the terminal closes, the accounts are read again.
    pub fn sign_in_terminal(&mut self, h: Harness, cx: &mut Context<Self>) {
        let (tx, rx) = async_channel::bounded::<()>(1);
        self.bg(
            cx,
            move || {
                crate::actions::sign_in(h).map(|mut child| {
                    std::thread::spawn(move || {
                        let _ = child.wait();
                        let _ = tx.send_blocking(());
                    });
                })
            },
            // The sign-in terminal floats in front of this window with the focus (hyprland.lua,
            // os-term-signin); only a failure to open it is said here.
            |this, r, cx| {
                if let Err(e) = r {
                    log::warn!("[sign in] {e}");
                    this.set_status(t("failed"), true, cx);
                }
            },
        );
        cx.spawn(async move |this, cx| {
            if rx.recv().await.is_ok() {
                let _ = this.update(cx, |v, cx| {
                    v.ctl_refresh();
                    v.set_status(t("signin_checking_state"), false, cx);
                });
            }
        })
        .detach();
    }

    fn sign_in_copy(&mut self, cx: &mut Context<Self>) {
        if let Some(Sheet::SignIn(SignInSheet { flow: Flow { url: Some(u), .. }, .. })) = &self.sheet {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(u.clone()));
            self.set_status(t("link_copied"), false, cx);
        }
    }

    fn sign_in_reopen(&mut self, cx: &mut Context<Self>) {
        if let Some(Sheet::SignIn(SignInSheet { flow: Flow { url: Some(u), .. }, .. })) = &self.sheet {
            let u = u.clone();
            self.bg(cx, move || crate::actions::open_url(&u).is_ok(), |this, ok, cx| {
                if !ok {
                    this.set_status(t("failed"), true, cx);
                }
            });
        }
    }

    /// The fallback key: the same sign-in in a floating terminal.
    fn sign_in_fallback(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Sheet::SignIn(s)) = &self.sheet else { return };
        let h = s.harness;
        self.close_sheet(window, cx);
        self.sign_in_terminal(h, cx);
    }

    fn on_sheet_input(&mut self, input: Entity<TextInput>, ev: &TextInputEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            TextInputEvent::Submit(_) => self.sheet_submit(window, cx),
            TextInputEvent::Cancel => self.close_sheet(window, cx),
            TextInputEvent::Changed => {
                let Some(Sheet::New(n)) = self.sheet.as_mut() else { return };
                if input != n.folder {
                    return;
                }
                n.error = None;
                n.suggest_sel = None;
                n.gen += 1;
                let gen = n.gen;
                let typed = input.read(cx).text().to_string();
                let recent = projects(&self.snap.sessions, None);
                self.bg(
                    cx,
                    move || {
                        if typed.contains('/') {
                            let sub = subdirs(&typed);
                            if !sub.is_empty() {
                                return sub;
                            }
                        }
                        let lower = typed.to_lowercase();
                        recent.into_iter().filter(|r| r.to_lowercase().contains(&lower) || shown(r).to_lowercase().contains(&lower)).take(SUGGEST_MAX).collect()
                    },
                    move |this, list, _cx| {
                        if let Some(Sheet::New(n)) = this.sheet.as_mut() {
                            if n.gen == gen {
                                n.suggest = list;
                            }
                        }
                    },
                );
            }
            TextInputEvent::Mention(_) => {}
        }
        cx.notify();
    }

    fn sheet_field(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Sheet::New(n)) = self.sheet.as_mut() else { return };
        n.field = (n.field as isize + delta).rem_euclid(4) as usize;
        let target = match n.field {
            1 => Some(n.folder.read(cx).focus_handle(cx)),
            2 => Some(n.model.read(cx).focus_handle(cx)),
            _ => None,
        };
        match target {
            Some(f) => window.focus(&f, cx),
            None => window.focus(&self.focus, cx),
        }
        cx.notify();
    }

    fn sheet_suggest(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Sheet::New(n)) = self.sheet.as_mut() else { return };
        if n.field != 1 || n.suggest.is_empty() {
            return;
        }
        let len = n.suggest.len() as isize;
        let next = match n.suggest_sel {
            None if delta > 0 => 0,
            None => len - 1,
            Some(i) => (i as isize + delta).rem_euclid(len),
        } as usize;
        n.suggest_sel = Some(next);
        let text = shown(&n.suggest[next]);
        let input = n.folder.clone();
        let gen = n.gen;
        input.update(cx, |i, cx| i.set_text(text, window, cx));
        // Setting the text fires Changed; keep the list being walked.
        if let Some(Sheet::New(n)) = self.sheet.as_mut() {
            n.gen = gen + 1;
            n.suggest_sel = Some(next);
        }
        cx.notify();
    }

    fn pick_suggest(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Sheet::New(n)) = self.sheet.as_mut() else { return };
        let Some(dir) = n.suggest.get(i).cloned() else { return };
        let input = n.folder.clone();
        input.update(cx, |inp, cx| inp.set_text(format!("{}/", shown(&dir)), window, cx));
        window.focus(&input.read(cx).focus_handle(cx), cx);
        cx.notify();
    }

    /// Keys while a sheet is up and none of its inputs has focus.
    pub fn sheet_key(&mut self, key: &str, shift: bool, window: &mut Window, cx: &mut Context<Self>) {
        match self.sheet.as_mut() {
            Some(Sheet::Confirm(_)) => match key {
                "enter" => self.sheet_submit(window, cx),
                "escape" => self.close_sheet(window, cx),
                _ => {}
            },
            Some(Sheet::New(n)) => match key {
                "tab" => self.sheet_field(if shift { -1 } else { 1 }, window, cx),
                "escape" => self.close_sheet(window, cx),
                "enter" => self.sheet_submit(window, cx),
                "left" | "right" if n.field == 0 => {
                    let i = HARNESSES.iter().position(|h| *h == n.harness).unwrap_or(0) as isize;
                    n.harness = HARNESSES[(i + if key == "left" { -1 } else { 1 }).rem_euclid(3) as usize];
                }
                "1" | "2" | "3" if n.field == 0 => n.harness = HARNESSES[key.parse::<usize>().unwrap_or(1) - 1],
                "left" | "right" | "space" if n.field == 3 => n.in_app = !n.in_app,
                _ => {}
            },
            Some(Sheet::Rename { .. }) => {
                if key == "escape" {
                    self.close_sheet(window, cx);
                }
            }
            Some(Sheet::SignIn(_)) => match key {
                "escape" => self.close_sheet(window, cx),
                "enter" => self.sheet_submit(window, cx),
                _ => {}
            },
            None => {}
        }
    }

    fn sheet_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sheet) = self.sheet.take() else { return };
        match sheet {
            Sheet::SignIn(mut s) => match s.flow.stage() {
                // Enter on a failed sign-in: try it in a terminal.
                Stage::Failed => {
                    self.sheet = Some(Sheet::SignIn(s));
                    self.sign_in_fallback(window, cx);
                }
                Stage::Browser if s.flow.code => {
                    let code = s.code.read(cx).text().trim().to_string();
                    if signin::safe_code(&code) {
                        match s.login.as_ref().map(|l| l.send_code(&code)) {
                            Some(Ok(())) => {
                                s.flow.code_sent();
                                s.code.update(cx, |i, cx| i.set_text(String::new(), window, cx));
                                window.focus(&self.focus, cx);
                            }
                            _ => log::warn!("[sign in] the code could not be sent"),
                        }
                    }
                    self.sheet = Some(Sheet::SignIn(s));
                }
                _ => self.sheet = Some(Sheet::SignIn(s)),
            },
            Sheet::Confirm(Confirm::Delete(s)) => {
                let key = s.key();
                self.close_sheet(window, cx);
                if self.reader.key() == Some(key.clone()) {
                    self.hide_reader_now(window, cx);
                }
                self.bg(cx, move || crate::actions::delete(&s), move |this, r, cx| match r {
                    Ok(()) => {
                        this.snap.sessions.retain(|s| s.key() != key);
                        this.rebuild_rows();
                        this.set_status(t("deleted"), false, cx);
                        this.ctl_refresh();
                    }
                    Err(e) => {
                        log::warn!("[delete] {e}");
                        this.set_status(t("delete_failed"), true, cx);
                    }
                });
            }
            Sheet::Confirm(Confirm::Stop { pid, force, .. }) => {
                self.close_sheet(window, cx);
                self.bg(cx, move || crate::actions::stop(pid, force), move |this, ok, cx| {
                    if ok {
                        this.stopping.insert(pid, std::time::Instant::now());
                        this.card_flash(pid, if force { "killed" } else { "stop_sent" }, false, cx);
                        this.ctl_refresh();
                    } else {
                        this.card_flash(pid, "failed", true, cx);
                    }
                });
            }
            Sheet::Confirm(Confirm::DiscardBay(name)) => {
                self.close_sheet(window, cx);
                self.bay_discard(name, cx);
            }
            Sheet::Rename { key, input } => {
                let title = input.read(cx).text().trim().to_string();
                self.close_sheet(window, cx);
                let (h, id, t2) = (key.0, key.1.clone(), title.clone());
                self.bg(cx, move || crate::actions::rename(h, &id, &t2), move |this, r, cx| match r {
                    Ok(()) => {
                        for s in this.snap.sessions.iter_mut().filter(|s| s.key() == key) {
                            s.title = title.clone();
                        }
                        if let Some(s) = this.reader.session.as_mut().filter(|s| s.key() == key) {
                            s.title = title.clone();
                        }
                        this.rebuild_rows();
                        this.set_status(t("renamed"), false, cx);
                        this.ctl_refresh();
                    }
                    Err(e) => {
                        log::warn!("[rename] {e}");
                        this.set_status(t("failed"), true, cx);
                    }
                });
            }
            Sheet::New(mut n) => {
                let dir = expand(n.folder.read(cx).text());
                let dir = if dir.len() > 1 { dir.trim_end_matches('/').to_string() } else { dir };
                let model = n.model.read(cx).text().trim().to_string();
                let model = (!model.is_empty()).then_some(model);
                let h = n.harness;
                if !self.snap.installed.has(h) {
                    n.error = Some("not_installed");
                } else if !safe_dir(&dir) || !std::path::Path::new(&dir).is_dir() {
                    n.error = Some("why_folder");
                } else if model.as_deref().map_or(false, |m| !crate::actions::safe_model(m)) {
                    n.error = Some("bad_model");
                }
                if n.error.is_some() {
                    self.sheet = Some(Sheet::New(n));
                    return;
                }
                let acp = n.acp.map_or(false, |a| a[HARNESSES.iter().position(|x| *x == h).unwrap_or(0)]);
                self.close_sheet(window, cx);
                if n.in_app && acp {
                    if self.start_chat(h, &dir, None, model, None, cx).is_some() {
                        self.set_status(t("chat_starting"), false, cx);
                    }
                } else {
                    // The terminal itself is the answer (it opens beside this window, or in front of it on
                    // a floating workspace); only a failure is said here.
                    self.bg(cx, move || crate::actions::new_in_terminal(h, &dir, model.as_deref()), |this, r, cx| {
                        if let Err(e) = r {
                            log::warn!("[new] {e}");
                            this.set_status(t("failed"), true, cx);
                        }
                    });
                }
            }
        }
    }

    pub fn ctl_refresh(&self) {
        self.ctl.refresh();
    }

    // ---------- rendering ----------

    fn field_box(on: bool) -> gpui::Div {
        div().px(px(10.0)).py(px(6.0)).rounded(px(10.0)).bg(style::bg()).border_1().border_color(if on { style::edge_lit() } else { style::edge() })
    }

    fn new_sheet_el(&self, n: &NewSheet, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let folder_on = n.folder.read(cx).focus_handle(cx).is_focused(window);
        let model_on = n.model.read(cx).focus_handle(cx).is_focused(window);
        let harness_row = div().flex().gap(px(6.0)).children(HARNESSES.iter().enumerate().map(|(i, &h)| {
            let on = h == n.harness;
            let installed = self.snap.installed.has(h);
            div()
                .id(SharedString::from(format!("nh-{i}")))
                .h(px(32.0))
                .px(px(12.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .rounded(px(9.0))
                .border_1()
                .border_color(if on { style::edge_lit() } else { style::edge() })
                .bg(if on { style::key_hover() } else { style::key() })
                .cursor_pointer()
                .hover(|s| s.bg(style::key_hover()))
                .child(keycap(h, on))
                .child(label(if installed { h.name().to_string() } else { format!("{}  {}", h.name(), t("not_installed")) }, if on { style::text() } else { style::muted() }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _e, _w, cx| {
                        if let Some(Sheet::New(n)) = this.sheet.as_mut() {
                            n.harness = h;
                            n.error = None;
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
        }));
        let suggestions = n.suggest.iter().enumerate().map(|(i, d)| {
            let on = n.suggest_sel == Some(i);
            div()
                .id(SharedString::from(format!("sg-{i}")))
                .h(px(26.0))
                .px(px(8.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .rounded(px(7.0))
                .when(on, |d| d.bg(style::key_hover()))
                .hover(|s| s.bg(style::key()))
                .cursor_pointer()
                .child(icon(Icon::Folder, 13.0, style::faint()))
                .child(label(folder_name(d), style::text()).flex_none())
                .when(shown(d) != folder_name(d), |r| r.child(div().min_w_0().truncate().font_family(style::mono()).text_size(px(10.0)).text_color(style::faint()).child(shown(d))))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _e, w, cx| {
                        this.pick_suggest(i, w, cx);
                        cx.stop_propagation();
                    }),
                )
        });
        let acp = n.acp.map(|a| a[HARNESSES.iter().position(|x| *x == n.harness).unwrap_or(0)]);
        let where_opt = |id: &'static str, ic: Icon, words: &'static str, on: bool, enabled: bool, val: bool, cx: &mut Context<Self>| {
            div()
                .id(id)
                .flex_1()
                .h(px(34.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .rounded(px(9.0))
                .border_1()
                .border_color(if on { style::edge_lit() } else { style::edge() })
                .bg(if on { style::key_hover() } else { style::key() })
                .child(icon(ic, 14.0, if enabled { style::text() } else { style::faint() }))
                .child(label(t(words), if enabled { if on { style::text() } else { style::muted() } } else { style::faint() }))
                .when(enabled, |d| {
                    d.cursor_pointer().hover(|s| s.bg(style::key_hover())).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            if let Some(Sheet::New(n)) = this.sheet.as_mut() {
                                n.in_app = val;
                            }
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                })
        };
        let in_app_ok = acp != Some(false);
        let in_app_on = n.in_app && acp == Some(true);
        let section = |k: &'static str, on: bool| label(t(k), if on { style::text() } else { style::faint() });
        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(div().flex().items_center().gap(px(10.0)).child(icon(Icon::Plus, 16.0, style::text())).child(div().font_family(style::sans()).text_size(px(style::size::LEAD)).text_color(style::text()).child(t("new_session"))))
            .child(div().flex().flex_col().gap(px(6.0)).child(section("harness", n.field == 0)).child(harness_row))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(section("folder", n.field == 1))
                    .child(Self::field_box(folder_on).flex().items_center().gap(px(8.0)).child(icon(Icon::Folder, 14.0, style::muted())).child(div().flex_1().min_w_0().child(n.folder.clone())))
                    .child(div().flex().flex_col().gap(px(1.0)).children(suggestions)),
            )
            .child(div().flex().flex_col().gap(px(6.0)).child(section("model_opt", n.field == 2)).child(Self::field_box(model_on).child(n.model.clone())))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(section("run_where", n.field == 3))
                    .child(
                        div()
                            .flex()
                            .gap(px(6.0))
                            .child(where_opt("w-app", Icon::AppWindow, "in_this_app", in_app_on, in_app_ok, true, cx))
                            .child(where_opt("w-term", Icon::Terminal, "in_terminal", !in_app_on, true, false, cx)),
                    )
                    .when(acp == Some(false), |d| d.child(label(t("no_acp"), style::faint()))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    // red: NEEDS-YOU (the sheet cannot start as filled in)
                    .children(n.error.map(|e| label(t(e), style::red())))
                    .child(div().flex_1())
                    .child(label(t("sheet_keys"), style::faint()))
                    .child(crate::word_key("new-go", Icon::ArrowRight, t("start"), true).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _e, w, cx| {
                            this.sheet_submit(w, cx);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )),
            )
            .into_any_element()
    }

    fn sign_in_el(&self, s: &SignInSheet, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let stage = s.flow.stage();
        let code_on = s.code.read(cx).focus_handle(cx).is_focused(window);
        let text = |words: String, color: gpui::Rgba| div().font_family(style::sans()).text_size(px(13.0)).text_color(color).child(words);
        let note = |words: String| div().font_family(style::sans()).text_size(px(12.0)).line_height(px(17.0)).text_color(style::muted()).child(words);
        let head = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(icon(Icon::Lock, 16.0, style::text()))
            .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(style::size::LEAD)).text_color(style::text()).child(named("signin_title", s.harness)))
            .child(keycap(s.harness, false));
        let mut body = div().flex().flex_col().gap(px(14.0)).child(head);
        match stage {
            Stage::Starting => body = body.child(text(t("signin_starting").into(), style::muted())),
            Stage::Browser | Stage::Checking | Stage::Done => {
                body = body.child(div().flex().flex_col().gap(px(6.0)).child(text(t("signin_browser").into(), style::text())).child(note(t("signin_browser_note").into())));
                if let Some(url) = &s.flow.url {
                    body = body.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(label(t("signin_link"), style::faint()))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(div().flex_1().min_w_0().h(px(30.0)).px(px(10.0)).flex().items_center().rounded(px(9.0)).bg(style::bg()).child(div().min_w_0().truncate().font_family(style::mono()).text_size(px(10.5)).text_color(style::muted()).child(url.clone())))
                                    .child(crate::icon_key("si-copy", Icon::Copy, t("copy_link"), true).on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _e, _w, cx| {
                                            this.sign_in_copy(cx);
                                            cx.stop_propagation();
                                        }),
                                    ))
                                    .child(crate::icon_key("si-open", Icon::ExternalLink, t("open_again"), true).on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _e, _w, cx| {
                                            this.sign_in_reopen(cx);
                                            cx.stop_propagation();
                                        }),
                                    )),
                            ),
                    );
                }
                if s.flow.code {
                    let state = if stage == Stage::Checking {
                        Some(label(t("signin_checking"), style::muted()))
                    } else if s.flow.retry {
                        // red: NEEDS-YOU (the pasted code was refused)
                        Some(label(t("signin_code_retry"), style::red()))
                    } else {
                        None
                    };
                    body = body.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(label(t("signin_code"), if code_on { style::text() } else { style::faint() }))
                            .child(Self::field_box(code_on).child(s.code.clone()))
                            .children(state),
                    );
                }
            }
            Stage::Failed => {
                let (what, line) = match &s.flow.end {
                    Some(End::NoStart) => (t("signin_no_start"), None),
                    Some(End::Failed(line)) => (t("signin_failed"), line.clone()),
                    _ => (t("signin_failed"), None),
                };
                // red: NEEDS-YOU (the sign-in failed)
                body = body.child(text(what.into(), style::red())).children(line.map(|l| div().font_family(style::mono()).text_size(px(11.0)).line_height(px(16.0)).text_color(style::muted()).child(l)));
            }
        }
        let fallback = matches!(stage, Stage::Starting | Stage::Failed);
        body.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(div().flex_1())
                .child(crate::word_key("si-cancel", Icon::Close, format!("{}  ESC", t(if stage == Stage::Failed { "close" } else { "cancel" })), true).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _e, w, cx| {
                        this.close_sheet(w, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                ))
                .when(fallback, |d| {
                    d.child(crate::word_key("si-term", Icon::Terminal, if stage == Stage::Failed { format!("{}  ENTER", t("try_terminal")) } else { t("try_terminal").to_string() }, true).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _e, w, cx| {
                            this.sign_in_fallback(w, cx);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ))
                }),
        )
        .into_any_element()
    }

    pub fn render_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let sheet = self.sheet.as_ref()?;
        let body: AnyElement = match sheet {
            Sheet::New(n) => self.new_sheet_el(n, window, cx),
            Sheet::SignIn(s) => self.sign_in_el(s, window, cx),
            Sheet::Rename { key, input } => {
                let focused = input.read(cx).focus_handle(cx).is_focused(window);
                div()
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .child(div().flex().items_center().gap(px(10.0)).child(icon(Icon::Rename, 16.0, style::text())).child(div().font_family(style::sans()).text_size(px(style::size::LEAD)).text_color(style::text()).child(t("rename_title"))).child(keycap(key.0, false)))
                    .child(Self::field_box(focused).child(input.clone()))
                    .child(label(t("rename_note"), style::faint()))
                    .into_any_element()
            }
            Sheet::Confirm(c) => {
                let (ic, title, what, go, destructive) = match c {
                    Confirm::Delete(s) => (Icon::Trash, t("delete_q"), format!("{}  {}", s.harness.name(), title_of(s)), t("delete"), true),
                    Confirm::Stop { force: false, name, .. } => (Icon::Stop, t("stop_q"), name.clone(), t("stop"), true),
                    Confirm::Stop { force: true, name, .. } => (Icon::Stop, t("kill_q"), name.clone(), t("kill"), true),
                    Confirm::DiscardBay(name) => (Icon::Trash, t("discard_bay_q"), name.clone(), t("bay_discard"), true),
                };
                let note = match c {
                    Confirm::Delete(_) => t("delete_note"),
                    Confirm::Stop { force: false, .. } => t("stop_note"),
                    Confirm::Stop { .. } => t("kill_note"),
                    Confirm::DiscardBay(_) => t("discard_bay_note"),
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .child(div().flex().items_center().gap(px(10.0)).child(icon(ic, 16.0, style::text())).child(div().font_family(style::sans()).text_size(px(style::size::LEAD)).text_color(style::text()).child(title)))
                    .child(div().font_family(style::sans()).text_size(px(13.0)).text_color(style::text()).child(what))
                    .child(div().font_family(style::sans()).text_size(px(12.0)).line_height(px(17.0)).text_color(style::muted()).child(note))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(div().flex_1())
                            .child(crate::word_key("cf-cancel", Icon::Close, format!("{}  ESC", t("cancel")), true).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _e, w, cx| {
                                    this.close_sheet(w, cx);
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .id("cf-go")
                                    .h(px(30.0))
                                    .px(px(12.0))
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .rounded(px(9.0))
                                    .border_1()
                                    // red: DESTRUCTIVE (the confirm key of a delete / stop)
                                    .border_color(if destructive { style::red() } else { style::edge_lit() })
                                    .bg(style::key())
                                    .cursor_pointer()
                                    .hover(|s| s.bg(style::key_hover()))
                                    // red: DESTRUCTIVE (the confirm key of a delete / stop)
                                    .child(icon(ic, 14.0, if destructive { style::red() } else { style::text() }))
                                    // red: DESTRUCTIVE (the confirm key of a delete / stop)
                                    .child(div().font_family(style::mono()).text_size(px(10.5)).text_color(if destructive { style::red() } else { style::text() }).child(format!("{go}  ENTER")))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _e, w, cx| {
                                            this.sheet_submit(w, cx);
                                            cx.stop_propagation();
                                            cx.notify();
                                        }),
                                    ),
                            ),
                    )
                    .into_any_element()
            }
        };
        let width = match sheet {
            Sheet::New(_) => 560.0,
            Sheet::SignIn(_) => 520.0,
            _ => 460.0,
        };
        Some(
            div()
                .id("sheet-scrim")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(style::scrim())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _e, w, cx| {
                        this.close_sheet(w, cx);
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .id("sheet")
                        .key_context(CONTEXT)
                        .w(px(width))
                        .p(px(20.0))
                        .rounded(px(style::RADIUS))
                        .bg(style::tile())
                        .border_1()
                        .border_color(style::edge_lit())
                        .on_mouse_down(MouseButton::Left, |_e, _w, cx| cx.stop_propagation())
                        .on_action(cx.listener(|this, _: &SheetNext, w, cx| this.sheet_field(1, w, cx)))
                        .on_action(cx.listener(|this, _: &SheetPrev, w, cx| this.sheet_field(-1, w, cx)))
                        .on_action(cx.listener(|this, _: &SheetUp, w, cx| this.sheet_suggest(-1, w, cx)))
                        .on_action(cx.listener(|this, _: &SheetDown, w, cx| this.sheet_suggest(1, w, cx)))
                        .child(body),
                )
                .into_any_element(),
        )
    }
}
