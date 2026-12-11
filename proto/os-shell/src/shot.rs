//! Offscreen shots of the shell for review, no display needed (GPUI's headless app on wgpu). The shell
//! is drawn as the single dev window (bar, desktop, dock and the panels above it) at 1920x1080 and
//! 1366x768 (OS_SHELL_SHOT_DIMS=1024x768,1920x1080 picks others):
//!   OS_SHELL_SHOT=/tmp/shots OS_THEME=paper cargo test shot -- --ignored
//! Writes `<scene>-<w>.png` per scene (screens 800 px tall or less are compact, room.rs). A line
//! starting `BAR` names a scene whose Island reached into the top bar or the air under it. The shell runs on a made-up home under the output folder (its
//! config, state and runtime dirs too), with no agent, no compositor and no status sources: each scene
//! sets the state it shows. `OS_SHELL_SHOT_ONLY=a,b` shoots only the scenes whose names start so.
use super::*;
use gpui::{px, size, AnyWindowHandle, AppContext, HeadlessAppContext, PlatformTextSystem, Window, WindowHandle};
use std::path::{Path, PathBuf};
use std::borrow::Cow;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn text_system() -> Arc<dyn PlatformTextSystem> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                let n = n.replace([' ', '_'], "");
                (n.starts_with("Inter") || n.starts_with("JetBrainsMono") || n.starts_with("Geist")) && (n.ends_with(".ttf") || n.ends_with(".otf"))
            }) {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    walk(Path::new("/usr/share/fonts"), &mut files);
    let ts: Arc<dyn PlatformTextSystem> = Arc::new(gpui_wgpu::CosmicTextSystem::new(style::sans()));
    let _ = ts.add_fonts(files.iter().filter_map(|p| std::fs::read(p).ok()).map(Cow::Owned).collect());
    ts
}

/// What a scene does to the shell (and its bar) before the frames are drawn.
type Setup = Box<dyn Fn(&mut Shell, &mut Window, &mut Context<Shell>)>;

/// One frame on the window.
fn frame(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) -> anyhow::Result<()> {
    cx.update_window(handle, |_, window, cx| window.draw(cx).clear(cx))?;
    cx.run_until_parked();
    Ok(())
}

fn shoot(cx: &mut HeadlessAppContext, out: &Path, name: &str, (w, h): (f32, f32), wait: u64, setup: &Setup) -> anyhow::Result<()> {
    let window: WindowHandle<Shell> = cx.open_window(size(px(w), px(h)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(cx));
        let bar = cx.new(|cx| crate::topbar::Bar::new(shell.clone(), false, window, cx));
        let handle = window.window_handle();
        shell.update(cx, |s, _| {
            s.input_window = Some(handle);
            s.bar = Some(bar);
        });
        shell
    })?;
    let handle: AnyWindowHandle = window.into();
    cx.simulate_window_scale_factor_change(handle, 1.0);
    frame(cx, handle)?;
    let step = |cx: &mut HeadlessAppContext, setup: Option<&Setup>| {
        cx.update(|cx| {
            window.update(cx, |shell, window, cx| {
                if let Some(setup) = setup {
                    base(shell, cx);
                    setup(shell, window, cx);
                }
                shell.tick_state();
                let _ = shell.sync_overview(cx);
                cx.notify();
            })
        })
    };
    step(cx, Some(setup))?;
    // Frames: the panels measure themselves, the Island's segments follow the next frame; work on
    // threads (a catalog read, the calendar) lands while the scene waits.
    let until = Instant::now() + Duration::from_millis(wait);
    let mut n = 0;
    while n < 6 || Instant::now() < until {
        frame(cx, handle)?;
        step(cx, None)?;
        if n >= 6 {
            std::thread::sleep(Duration::from_millis(40));
        }
        n += 1;
    }
    for _ in 0..3 {
        frame(cx, handle)?;
    }
    // Under layer-shell the dock's surface is DOCK_H tall at the dock's default size (dockscale.rs
    // `surface_h` at others), held under the bar on a short screen (room.rs `surface_fit`): anything
    // above its top is cut there.
    let top = cx.update(|cx| window.read_with(cx, |s, _| s.desk.hit.iter().map(|r| r.1).fold(f32::MAX, f32::min)))?;
    let limit = h - crate::room::surface_fit(crate::dockscale::shown(), h);
    if top < limit {
        eprintln!("CLIP {name}-{}: the Island's top at {top:.0} is above the dock surface's top {limit:.0}", w as u32);
    }
    // Nothing above the dock reaches the top bar or the air under it (room.rs).
    let floor = crate::topbar::BAR_H + crate::room::BAR_GAP;
    if top < floor {
        eprintln!("BAR {name}-{}x{}: the Island's top at {top:.0} is above {floor:.0}", w as u32, h as u32);
    }
    let image = cx.update_window(handle, |_, window, cx| {
        window.draw(cx).clear(cx);
        let image = window.render_to_image();
        window.remove_window();
        image
    })??;
    image.save(out.join(format!("{name}-{}.png", w as u32)))?;
    Ok(())
}

/// Every scene starts from a connected, idle agent with setup done, on the first of three workspaces,
/// with Wi-Fi, sound and a battery.
fn base(s: &mut Shell, cx: &mut Context<Shell>) {
    s.state = AgentState::Idle;
    s.session_id = Some("shot".into());
    s.onboard.open = false;
    s.messages.clear();
    s.caption = None;
    s.ws.active.id = Some(1);
    // The dock at its default size unless the scene sets another (dockscale.rs).
    if os_ui::look::look().dock_scale != os_ui::look::DOCK_SCALE_DEFAULT {
        crate::dockscale::save(os_ui::look::DOCK_SCALE_DEFAULT);
    }
    let hub = s.bar.clone().map(|b| b.read(cx).hub.clone());
    if let Some(hub) = hub {
        hub.update(|st| {
            st.net = Some(bar::net::Net {
                link: bar::net::Link::Wifi { ssid: "Studio 5G".into(), signal: 72 },
                has_wifi: true,
                radio_on: true,
                aps: vec![
                    ap("Studio 5G", 72, true, true, true),
                    ap("Studio", 64, true, true, false),
                    ap("Cafe Guest", 41, false, false, false),
                    ap("DIRECT-printer-7F2C", 22, true, false, false),
                ],
                scanning: false,
                connecting: None,
                error: None,
            });
            st.sound = Some(bar::sound::Sound {
                volume: 64,
                muted: false,
                sinks: vec![
                    bar::sound::Sink { name: "speakers".into(), label: "Built-in speakers".into() },
                    bar::sound::Sink { name: "hdmi".into(), label: "HDMI / DisplayPort 2 output with a long name".into() },
                ],
                default: "speakers".into(),
                mic_muted: Some(false),
            });
            st.power = Some(bar::power::Power {
                ac: false,
                percent: 58,
                charging: false,
                minutes: Some(194),
                profile: Some("balanced".into()),
                profiles: vec!["power-saver".into(), "balanced".into(), "performance".into()],
            });
            true
        });
    }
}

fn ap(ssid: &str, signal: u32, secure: bool, saved: bool, in_use: bool) -> bar::net::Ap {
    bar::net::Ap { ssid: ssid.into(), signal, sec: if secure { os_hw::wifi::Sec::Psk } else { os_hw::wifi::Sec::Open }, saved, in_use }
}

const LONG: &str = "Here is what I found. The quarterly report lives in ~/Documents/reports/2026-q4-final-draft-with-comments.pdf and the spreadsheet next to it has the raw numbers. I moved the three screenshots from Downloads into Pictures/receipts, renamed them by date, and added a reminder for Friday at 10:00 to send the summary to the team. Nothing else needed your approval.";

fn notice(s: &mut Shell, id: u32, app: &str, summary: &str, body: &str, urgency: crate::notifyd::Urgency) {
    s.on_notification(crate::notifyd::Incoming { id, app: app.into(), icon: None, summary: summary.into(), body: body.into(), actions: Vec::new(), urgency, expire_ms: 0 });
}

fn ask(s: &mut Shell, title: &str, kind: &str, path: Option<&str>) {
    s.ask_seq += 1;
    let a = PermissionAsk {
        id: json!(s.ask_seq),
        allow: Some("allow".into()),
        reject: Some("reject".into()),
        key: format!("{kind}:{}", path.unwrap_or("")),
        since: Instant::now() - Duration::from_secs(5),
        call: None,
        seq: s.ask_seq,
        title: title.into(),
        kind: kind.into(),
        path: path.map(String::from),
        must: false,
        change: Vec::new(),
    };
    if s.permission.is_none() {
        s.permission = Some(a);
        s.state = AgentState::Permission;
    } else {
        s.asks_waiting.push_back(a);
    }
}

fn plan(s: &mut Shell, done: usize) {
    let now = Instant::now();
    s.state = AgentState::Thinking;
    s.current_kind = PromptKind::User;
    s.island.plan.begin(Some("Tidy my downloads and file the receipts".into()), now - Duration::from_secs(40));
    let steps = ["Look through Downloads", "Sort receipts by date", "Move them to Pictures/receipts", "Write a summary"];
    let entries: Vec<Value> = steps
        .iter()
        .enumerate()
        .map(|(i, c)| json!({ "content": c, "status": if i < done { "completed" } else if i == done { "in_progress" } else { "pending" } }))
        .collect();
    s.island.plan.on_update(&json!({ "sessionUpdate": "plan", "entries": entries }), now);
    s.island.plan.on_update(&json!({ "sessionUpdate": "tool_call", "toolCallId": "t1", "kind": "read", "title": "ls ~/Downloads", "status": "completed", "rawInput": { "path": "/home/u/Downloads" } }), now);
    s.island.plan.on_update(&json!({ "sessionUpdate": "tool_call", "toolCallId": "t2", "kind": "execute", "title": "mv receipts", "status": "in_progress", "rawInput": { "command": "mv ~/Downloads/receipt-*.png ~/Pictures/receipts/" } }), now);
}

/// The dock at `pct` percent (settings.json, as Settings or a handle drag leaves it).
fn dock_scale(pct: u8) {
    crate::dockscale::save(pct);
}

/// Alt held with the pointer on the dock: the resize handles show.
fn dock_handles(s: &mut Shell) {
    let now = Instant::now();
    s.desk.dock_pointer.set(true, now);
    s.dock_alt(true);
}

fn scenes() -> Vec<(&'static str, u64, Setup)> {
    use crate::notifyd::Urgency;
    use crate::topbar::Module;
    vec![
        ("dock-scale-75", 0, Box::new(|_, _, _| dock_scale(75))),
        ("dock-scale-150", 0, Box::new(|_, _, _| dock_scale(150))),
        ("dock-handles-100", 0, Box::new(|s, _, _| dock_handles(s))),
        (
            "dock-handles-150",
            0,
            Box::new(|s, _, _| {
                dock_scale(150);
                dock_handles(s);
            }),
        ),
        (
            "dock-handles-drag",
            0,
            Box::new(|s, _, _| {
                dock_handles(s);
                s.desk.dock_resize.press(crate::dockscale::Side::Right, 100, (0.0, 0.0));
                s.desk.dock_resize.moved(80.0, -40.0, crate::dock::key_slots(), 150);
            }),
        ),
        (
            "dock-scale-150-conversation",
            0,
            Box::new(|s, _, _| {
                dock_scale(150);
                s.open_input();
                s.messages.push((Role::User, "Tidy my downloads and file the receipts".into()));
                s.messages.push((Role::Agent, LONG.into()));
            }),
        ),
        (
            "dock-scale-150-picker",
            300,
            Box::new(|s, w, cx| {
                dock_scale(150);
                s.open_input();
                s.input.update(cx, |i, cx| i.set_text("summarize @", w, cx));
            }),
        ),
        (
            "dock-scale-150-plan",
            0,
            Box::new(|s, _, _| {
                dock_scale(150);
                plan(s, 2);
            }),
        ),
        (
            "dock-scale-150-launcher",
            0,
            Box::new(|s, _, _| {
                dock_scale(150);
                s.open_launcher(crate::launcher::Mode::Apps);
            }),
        ),
        (
            "dock-scale-150-settings",
            0,
            Box::new(|s, _, _| {
                dock_scale(150);
                s.settings_open = true;
            }),
        ),
        (
            "dock-scale-150-queue",
            0,
            Box::new(|s, _, _| {
                dock_scale(150);
                ask(s, "Run rm -rf ~/.cache/yay/old-builds", "execute", None);
                notice(s, 7, "Firefox", "Download finished", "report-2026-q4-final.pdf (2.4 MB)", Urgency::Normal);
                s.toggle_queue();
            }),
        ),
        (
            "dock-scale-75-conversation",
            0,
            Box::new(|s, _, _| {
                dock_scale(75);
                s.open_input();
                s.messages.push((Role::User, "Tidy my downloads and file the receipts".into()));
                s.messages.push((Role::Agent, LONG.into()));
            }),
        ),
        ("desktop", 0, Box::new(|_, _, _| {})),
        ("dock-input", 0, Box::new(|s, _, _| s.open_input())),
        (
            "dock-input-long",
            0,
            Box::new(|s, w, cx| {
                s.open_input();
                s.input.update(cx, |i, cx| i.set_text("Find the receipts from last month in Downloads, rename them by date and move them into Pictures/receipts, then remind me on Friday to send the summary to the team", w, cx));
            }),
        ),
        (
            "conversation",
            0,
            Box::new(|s, _, _| {
                s.open_input();
                s.messages.push((Role::User, "Tidy my downloads and file the receipts".into()));
                s.messages.push((Role::Agent, LONG.into()));
                s.messages.push((Role::User, "Thanks. Also check the disk".into()));
                s.messages.push((Role::Agent, "Disk is at 61%. The biggest folder is ~/code/target (14 GB).".into()));
            }),
        ),
        (
            "picker",
            300,
            Box::new(|s, w, cx| {
                s.open_input();
                s.input.update(cx, |i, cx| i.set_text("summarize @", w, cx));
            }),
        ),
        ("plan", 0, Box::new(|s, _, _| plan(s, 2))),
        (
            "plan-ask",
            0,
            Box::new(|s, _, _| {
                plan(s, 2);
                ask(s, "Run mv ~/Downloads/receipt-*.png ~/Pictures/receipts/", "execute", None);
            }),
        ),
        (
            "permission",
            0,
            Box::new(|s, _, _| ask(s, "Delete ~/Downloads/old-installer-2025-very-long-name-v3.4.1-x86_64.AppImage", "delete", Some("/home/u/Downloads/old-installer-2025-very-long-name-v3.4.1-x86_64.AppImage"))),
        ),
        (
            "choices",
            0,
            Box::new(|s, _, _| {
                s.island.choices = crate::island::Choices::parse(r#"{"id":"c1","title":"Which folder?","choices":[{"label":"Pictures/receipts","primary":true},{"label":"Documents/finance"},{"label":"Leave them"}]}"#);
            }),
        ),
        // The caption tab: a turn running a tool (the reply itself goes to the conversation).
        ("caption", 0, Box::new(|s, _, _| {
            s.state = AgentState::Thinking;
            s.show_progress(i18n::t("agent"), "reading Documents");
        })),
        ("caption-error", 0, Box::new(|s, _, _| s.show_caption(i18n::t("error"), "The agent could not start: opencode: command not found", true, 30.0))),
        ("osd-volume", 0, Box::new(|s, _, _| s.osd("volume 64 0"))),
        ("osd-mic", 0, Box::new(|s, _, _| s.osd("mic 1"))),
        ("osd-brightness", 0, Box::new(|s, _, _| s.osd("brightness 30"))),
        ("toast-notice", 0, Box::new(|s, _, _| notice(s, 7, "Firefox", "Download finished", "report-2026-q4-final.pdf (2.4 MB)", Urgency::Normal))),
        (
            "switcher",
            0,
            Box::new(|s, _, _| {
                let win = |class: &str, title: &str, ws: &str, focus: i64| crate::apps::OpenWindow { class: class.into(), title: title.into(), address: format!("0x{focus}"), workspace: ws.into(), focus, rect: (0.0, 0.0, 800.0, 600.0), pid: 0 };
                let sw = &mut s.island.switcher;
                sw.windows = vec![win("firefox", "Quarterly report - Mozilla Firefox", "1", 1), win("os-term", "~/code/os", "1", 2), win("os-files", "Downloads", "2", 3), win("os-note", "Today", "3", 4)];
                sw.open = true;
                sw.sel = 0;
            }),
        ),
        ("launcher", 0, Box::new(|s, _, _| s.open_launcher(crate::launcher::Mode::Apps))),
        ("settings", 0, Box::new(|s, _, _| s.settings_open = true)),
        (
            "settings-loaded",
            0,
            Box::new(|s, _, _| {
                let opt = |id: &str, name: &str, cur: &str, o: &[&str]| crate::settings::ConfigOption { id: id.into(), name: name.into(), current: cur.into(), options: o.iter().map(|v| (v.to_string(), v.to_string())).collect() };
                s.config = vec![
                    opt("model", "Model", "anthropic/claude-sonnet", &["anthropic/claude-sonnet", "anthropic/claude-opus", "openai/gpt-5", "opencode/big-pickle", "ollama/qwen3", "google/gemini-3", "x/grok-5", "mistral/large"]),
                    opt("effort", "Thinking", "medium", &["low", "medium", "high"]),
                    opt("mode", "Mode", "build", &["build", "plan"]),
                ];
                s.settings_open = true;
            }),
        ),
        ("queue", 0, Box::new(|s, _, _| s.toggle_queue())),
        (
            "queue-loaded",
            0,
            Box::new(|s, _, _| {
                ask(s, "Run rm -rf ~/.cache/yay/old-builds", "execute", None);
                ask(s, "Edit ~/.config/hypr/hyprland.conf", "edit", Some("/home/u/.config/hypr/hyprland.conf"));
                s.island.choices = crate::island::Choices::parse(r#"{"id":"c1","title":"Which folder?","choices":[{"label":"Pictures/receipts","primary":true},{"label":"Leave them"}]}"#);
                notice(s, 7, "Firefox", "Download finished", "report-2026-q4-final.pdf (2.4 MB)", Urgency::Normal);
                notice(s, 8, "Battery", "Battery low", "10% left", Urgency::Critical);
                s.toggle_queue();
            }),
        ),
        ("sessions", 0, Box::new(|s, _, _| s.toggle_sessions())),
        ("artifacts", 0, Box::new(|s, _, _| s.toggle_artifacts())),
        ("keys", 0, Box::new(|s, _, _| s.toggle_keysheet())),
        ("catalog", 5000, Box::new(|s, _, _| s.open_catalog())),
        ("onboarding", 1300, Box::new(|s, _, _| s.restart_onboarding())),
        ("onboarding-password", 1300, Box::new(|s, _, _| s.shot_password(false, "", "", None))),
        ("onboarding-password-typed", 1300, Box::new(|s, _, _| s.shot_password(false, "2468", "24", None))),
        ("onboarding-password-mismatch", 1300, Box::new(|s, _, _| s.shot_password(false, "2468", "", Some(("ob_pw_mismatch", true))))),
        ("onboarding-password-done", 1300, Box::new(|s, _, _| s.shot_password(true, "", "", Some(("ob_pw_done", false))))),
        ("onboarding-display-vm", 1300, Box::new(|s, _, _| s.shot_display(VM_MONITOR, None))),
        ("onboarding-display-hidpi", 1300, Box::new(|s, _, _| s.shot_display(HIDPI_MONITOR, None))),
        ("onboarding-display-countdown", 1300, Box::new(|s, _, _| s.shot_display(VM_MONITOR, Some(0)))),
        ("onboarding-wifi-list", 1300, Box::new(|s, _, _| s.shot_wifi(networks(), None, "", false, None))),
        ("onboarding-wifi-password", 1300, Box::new(|s, _, _| s.shot_wifi(networks(), Some(1), "hunter22", false, None))),
        (
            "onboarding-wifi-connecting",
            1300,
            Box::new(|s, _, _| s.shot_wifi(networks(), Some(1), "", true, Some((i18n::tf("ob_wifi_connecting", "Cafe:5"), false)))),
        ),
        ("onboarding-wifi-error", 1300, Box::new(|s, _, _| s.shot_wifi(networks(), Some(1), "", false, Some((i18n::t("ob_wifi_wrong").into(), true))))),
        ("overview", 300, Box::new(|s, _, _| s.overview.request())),
        ("bar-calendar", 300, Box::new(|s, _, _| s.open_bar_module(Module::Calendar))),
        (
            "bar-calendar-events",
            300,
            Box::new(|s, _, _| {
                seed_calendar();
                s.open_bar_module(Module::Calendar);
            }),
        ),
        ("bar-net", 0, Box::new(|s, _, _| s.open_bar_module(Module::Net))),
        ("bar-sound", 0, Box::new(|s, _, _| s.open_bar_module(Module::Sound))),
        ("bar-battery", 0, Box::new(|s, _, _| s.open_bar_module(Module::Battery))),
        ("bar-bell", 0, Box::new(|s, _, _| s.open_bar_module(Module::Bell))),
        (
            "bar-bell-loaded",
            0,
            Box::new(|s, _, _| {
                notice(s, 7, "Firefox", "Download finished", "report-2026-q4-final.pdf (2.4 MB)", Urgency::Normal);
                notice(s, 8, "Battery", "Battery low", "10% left", Urgency::Critical);
                notice(s, 9, "Agent", "Receipts filed", LONG, Urgency::Low);
                s.open_bar_module(Module::Bell);
            }),
        ),
        ("bar-power", 0, Box::new(|s, _, _| s.open_bar_module(Module::Power))),
        ("bar-agent", 0, Box::new(|s, _, _| s.open_bar_module(Module::Agent))),
        ("bar-meter", 300, Box::new(|s, _, _| s.open_bar_module(Module::Meter))),
        ("bar-shelf", 0, Box::new(|s, _, _| s.open_bar_module(Module::Shelf))),
        ("bar-wsmenu", 0, Box::new(|s, _, _| s.open_bar_module(Module::WsMenu(2)))),
        ("bar-peek", 0, Box::new(|s, _, _| s.open_bar_module(Module::Peek(2)))),
        // A workspace with no brief, apps or tiles, never opened: the one-line peek.
        ("bar-peek-bare", 0, Box::new(|s, _, _| s.open_bar_module(Module::Peek(3)))),
    ]
}

/// hyprctl's answer in a virtual machine: started at 1024x768, 1920x1080 on offer, no physical size.
const VM_MONITOR: &str = r#"[{"name":"Virtual-1","description":"","width":1024,"height":768,"refreshRate":60.0,"scale":1.0,"physicalWidth":0,"physicalHeight":0,"focused":true,
  "availableModes":["1024x768@60.00Hz","2560x1600@60.00Hz","1920x1200@60.00Hz","1920x1080@60.00Hz","1600x900@60.00Hz","1440x900@60.00Hz","1366x768@60.00Hz","1280x800@60.00Hz","800x600@60.00Hz"]}]"#;

/// A 13" 2880x1800 laptop panel: a scale to choose.
const HIDPI_MONITOR: &str = r#"[{"name":"eDP-1","description":"BOE 0x0A1B","width":2880,"height":1800,"refreshRate":120.0,"scale":1.0,"physicalWidth":286,"physicalHeight":179,"focused":true,
  "availableModes":["2880x1800@120.00Hz","2880x1800@60.00Hz","1920x1200@60.00Hz","1440x900@60.00Hz"]}]"#;

/// Networks for the Wi-Fi step: an SSID with a colon, a long one, an open one, WPA3.
fn networks() -> Vec<os_hw::wifi::Ap> {
    use os_hw::wifi::{Ap, Sec};
    let ap = |ssid: &str, signal: u32, sec: Sec, saved: bool| Ap { ssid: ssid.into(), signal, sec, saved, in_use: false };
    vec![
        ap("Studio 5G", 82, Sec::Psk, true),
        ap("Cafe:5", 71, Sec::Psk, false),
        ap("Kadikoy Public Library Guest Network 2", 54, Sec::Open, false),
        ap("FRITZ!Box 7590 XQ", 38, Sec::Sae, false),
        ap("DIRECT-printer-7F2C", 18, Sec::Psk, false),
        ap("Neighbours", 9, Sec::Psk, false),
    ]
}

/// The window sizes shot: OS_SHELL_SHOT_DIMS ("1024x768,1920x1080"), else 1920x1080 and 1366x768.
fn dims() -> Vec<(f32, f32)> {
    let parsed: Vec<(f32, f32)> = std::env::var("OS_SHELL_SHOT_DIMS")
        .unwrap_or_default()
        .split(',')
        .filter_map(|d| d.trim().split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))))
        .collect();
    if parsed.is_empty() {
        vec![(1920.0, 1080.0), (1366.0, 768.0)]
    } else {
        parsed
    }
}

/// Workspaces and a few files in the made-up home.
fn seed(home: &Path) {
    let ws = home.join(".local/state/os/workspaces");
    std::fs::create_dir_all(&ws).unwrap();
    let defs = json!({ "workspaces": [
        { "name": "home", "index": 1, "label": { "en": "Home", "tr": "Ev" }, "icon": "home", "hue": "yellow", "show_global": true },
        { "name": "work", "index": 2, "label": { "en": "Work", "tr": "İş" }, "icon": "briefcase", "hue": "sky", "brief": "Client work and the quarterly report", "apps": ["firefox"] },
        { "name": "study", "index": 3, "label": { "en": "Study", "tr": "Ders" }, "icon": "book", "hue": "mint" }
    ]});
    std::fs::write(ws.join("defs.json"), defs.to_string()).unwrap();
    for (dir, files) in [("Documents", &["notes.md", "report-2026-q4.pdf", "budget.ods"][..]), ("Downloads", &["receipt-1104.png", "receipt-1121.png", "installer.AppImage"][..])] {
        let d = home.join(dir);
        std::fs::create_dir_all(&d).unwrap();
        for f in files {
            std::fs::write(d.join(f), "x").unwrap();
        }
    }
}

/// A connected account with one calendar: three events today, one tomorrow.
fn seed_calendar() {
    let home = crate::home_dir();
    let cfg = home.join(".config/os/calendar");
    std::fs::create_dir_all(&cfg).unwrap();
    std::fs::write(cfg.join("accounts.json"), json!({ "accounts": [{ "id": "home", "provider": "caldav", "url": "https://cal.example.org", "username": "me@example.org" }] }).to_string()).unwrap();
    let cal = home.join(".local/share/os/calendars/home/personal");
    std::fs::create_dir_all(&cal).unwrap();
    std::fs::write(cal.join("displayname"), "Personal").unwrap();
    let today = chrono::Local::now().date_naive();
    let ev = |uid: &str, day: chrono::NaiveDate, start: &str, end: &str, title: &str, place: &str| {
        let d = day.format("%Y%m%d");
        format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//shot//EN\r\nBEGIN:VEVENT\r\nUID:{uid}\r\nDTSTAMP:20261201T000000Z\r\nDTSTART:{d}T{start}\r\nDTEND:{d}T{end}\r\nSUMMARY:{title}\r\nLOCATION:{place}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n")
    };
    let tomorrow = today + chrono::Days::new(1);
    for (uid, day, a, b, t, p) in [
        ("e1", today, "093000", "100000", "Standup", "Video call"),
        ("e2", today, "143000", "153000", "Dentist", "Dr. Aydin, Kadikoy"),
        ("e3", today, "190000", "220000", "Dinner with the whole extended family at grandma's", ""),
        ("e4", tomorrow, "110000", "120000", "Quarterly review", "Room 4"),
    ] {
        std::fs::write(cal.join(format!("{uid}.ics")), ev(uid, day, a, b, t, p)).unwrap();
    }
}

#[test]
#[ignore]
fn shot() {
    let Some(out) = std::env::var_os("OS_SHELL_SHOT").map(PathBuf::from) else { return };
    std::fs::create_dir_all(&out).unwrap();
    // A made-up home: nothing of the real one is read or written.
    let home = out.join("home");
    for d in [".config", ".local/share", ".local/state", ".cache", "run"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
    std::env::set_var("HOME", &home);
    std::env::set_var("XDG_CONFIG_HOME", home.join(".config"));
    std::env::set_var("XDG_DATA_HOME", home.join(".local/share"));
    std::env::set_var("XDG_STATE_HOME", home.join(".local/state"));
    std::env::set_var("XDG_CACHE_HOME", home.join(".cache"));
    std::env::set_var("XDG_RUNTIME_DIR", home.join("run"));
    for v in ["WAYLAND_DISPLAY", "DISPLAY", "HYPRLAND_INSTANCE_SIGNATURE", "DBUS_SESSION_BUS_ADDRESS"] {
        std::env::remove_var(v);
    }
    std::env::set_var("OS_MOTION", "off");
    std::env::set_var("OS_AGENT_CMD", "sleep 600");
    let only: Vec<String> = std::env::var("OS_SHELL_SHOT_ONLY").map(|s| s.split(',').map(String::from).collect()).unwrap_or_default();
    let mut cx = HeadlessAppContext::with_platform(text_system(), Arc::new(()), gpui_platform::current_headless_renderer);
    seed(&home);
    for (name, wait, setup) in scenes() {
        if !only.is_empty() && !only.iter().any(|o| name.starts_with(o.as_str())) {
            continue;
        }
        for dims in dims() {
            if let Err(e) = shoot(&mut cx, &out, name, dims, wait, &setup) {
                eprintln!("{name}: {e}");
            }
        }
    }
    // The GPU driver's threads outlive the headless app; leave without their destructors (WSL).
    unsafe { libc::_exit(0) }
}
