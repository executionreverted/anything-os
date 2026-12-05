//! Offscreen shots of the agents app for review, no display needed (GPUI's headless app on wgpu):
//!   OS_AGENTS_SHOT=/tmp/shots cargo test shot -- --ignored
//! Writes one PNG per view, sheet and state. The snapshot is built by hand (made-up sessions, agents,
//! usage and bays) and applied the way the app applies the scanner's, so no real data is read.
use super::*;
use crate::usage::{Account, Cost, Limits, LiveUsage, SignIn, Tokens, WinKind};
use gpui::{size, AnyWindowHandle, AppContext, HeadlessAppContext, PlatformTextSystem};
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::time::Duration;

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

const MIN: i64 = 60_000;
const CLAUDE_A: &str = "a1111111-1111-4111-8111-111111111111";
const CLAUDE_B: &str = "a2222222-2222-4222-8222-222222222222";
const CLAUDE_C: &str = "a3333333-3333-4333-8333-333333333333";
const CLAUDE_D: &str = "a4444444-4444-4444-8444-444444444444";
const CODEX_A: &str = "b1111111-1111-4111-8111-111111111111";
const CODEX_B: &str = "b2222222-2222-4222-8222-222222222222";
const OC_A: &str = "ses_shot0a1";
const OS_A: &str = "ses_shot0s1";
const OS_B: &str = "ses_shot0s2";

fn shot_dir() -> PathBuf {
    std::env::temp_dir().join(format!("os-agents-shot-{}", std::process::id()))
}

/// A Claude Code transcript with prose, lists, code and a few tool calls.
fn write_transcript(path: &Path) {
    let line = |ty: &str, ts: &str, message: serde_json::Value| {
        serde_json::json!({"type": ty, "cwd": "/home/cnr/code/os", "gitBranch": "main", "isSidechain": false, "timestamp": ts, "message": message}).to_string()
    };
    let user = |ts: &str, text: &str| line("user", ts, serde_json::json!({"role": "user", "content": text}));
    let say = |ts: &str, id: &str, text: &str| line("assistant", ts, serde_json::json!({"id": id, "model": "claude-opus-5-5", "role": "assistant", "content": [{"type": "text", "text": text}], "usage": {}}));
    let call = |ts: &str, id: &str, tid: &str, name: &str, input: serde_json::Value| {
        line("assistant", ts, serde_json::json!({"id": id, "model": "claude-opus-5-5", "role": "assistant", "content": [{"type": "tool_use", "id": tid, "name": name, "input": input}], "usage": {}}))
    };
    let result = |ts: &str, tid: &str, text: &str, err: bool| line("user", ts, serde_json::json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": tid, "content": text, "is_error": err}]}));
    let lines = vec![
        user("2026-12-06T09:00:01.000Z", "The boot splash flickers on the first frame. Can you find out why and fix it?"),
        say("2026-12-06T09:00:04.000Z", "m1", "I will start with how the splash clears its surface, then check the first present."),
        call("2026-12-06T09:00:06.000Z", "m2", "t1", "Grep", serde_json::json!({"pattern": "fn clear", "path": "proto/os-splash/src"})),
        result("2026-12-06T09:00:08.000Z", "t1", "proto/os-splash/src/main.rs:88:fn clear(&mut self)\nproto/os-splash/src/draw.rs:12:fn clear_frame()", false),
        call("2026-12-06T09:00:10.000Z", "m3", "t2", "Read", serde_json::json!({"file_path": "/home/cnr/code/os/proto/os-splash/src/main.rs"})),
        result("2026-12-06T09:00:11.000Z", "t2", "     1\tuse std::time::Duration;\n     2\t\n     3\tfn main() {\n     4\t    run();\n     5\t}", false),
        say(
            "2026-12-06T09:00:20.000Z",
            "m4",
            "The first frame is cleared **twice**: once in `clear()` and once more inside `draw()`.\n\n- the first clear paints the background\n- the second one runs before the present, so the old buffer shows for a frame\n- removing it keeps one clear per frame\n\nThe fix is one line:\n\n```rust\nfn draw(&mut self) {\n    // clear() already ran this frame\n    self.paint();\n}\n```",
        ),
        call("2026-12-06T09:00:30.000Z", "m5", "t3", "Edit", serde_json::json!({"file_path": "/home/cnr/code/os/proto/os-splash/src/main.rs", "old_string": "self.clear();", "new_string": ""})),
        result("2026-12-06T09:00:31.000Z", "t3", "The file has been updated.", false),
        call("2026-12-06T09:00:40.000Z", "m6", "t4", "Bash", serde_json::json!({"command": "cargo test -p os-splash", "description": "Run the splash tests"})),
        result("2026-12-06T09:01:10.000Z", "t4", "running 4 tests\ntest first_frame_is_clean ... ok\ntest result: ok. 4 passed; 0 failed", false),
        user("2026-12-06T09:02:00.000Z", "Good. Does it still flicker on the second monitor?"),
        call("2026-12-06T09:02:10.000Z", "m7", "t5", "Bash", serde_json::json!({"command": "cargo run -p os-splash -- --output 1", "description": "Run on the second output"})),
        result("2026-12-06T09:02:20.000Z", "t5", "error: no output named 1", true),
        say("2026-12-06T09:02:30.000Z", "m8", "The second output is named `DP-2` here, so that run could not start. I will retry with the right name."),
    ];
    let _ = std::fs::create_dir_all(path.parent().unwrap());
    std::fs::write(path, lines.join("\n") + "\n").unwrap();
}

#[allow(clippy::too_many_arguments)]
fn session(h: Harness, id: &str, title: &str, cwd: &str, branch: Option<&str>, model: Option<&str>, messages: usize, ago_min: i64, source: &Path) -> Session {
    let now = now_ms();
    Session {
        harness: h,
        id: id.into(),
        title: title.into(),
        cwd: cwd.into(),
        branch: branch.map(str::to_string),
        model: model.map(str::to_string),
        messages,
        approx: false,
        created_ms: now - (ago_min + 40) * MIN,
        updated_ms: now - ago_min * MIN,
        source: source.to_path_buf(),
    }
}

fn day_cost(i: usize, scale: u64, usd: f64) -> Cost {
    let wave = ((i as f64 * 0.9).sin() * 0.5 + 0.5) * 0.8 + 0.2;
    let n = (wave * scale as f64) as u64;
    Cost { tokens: Tokens { input: n / 8, output: n / 6, cache_read: n / 2, cache_write: n / 5 }, usd: usd * wave }
}

fn days(scale: u64, usd: f64) -> Vec<(i64, Cost)> {
    let today = local(now_ms()).5;
    (0..usage::DAYS).map(|i| (today - usage::DAYS + 1 + i, if i == 3 || i == 4 { Cost::default() } else { day_cost(i as usize, scale, usd) })).collect()
}

fn accounts(signed_in: bool) -> Vec<Account> {
    let now = now_ms();
    let win = |kind, used: f32, in_min: i64| usage::Window { kind, used, resets_ms: Some(now + in_min * MIN) };
    let sign = if signed_in { SignIn::Yes } else { SignIn::No };
    let scale = if signed_in { 1 } else { 0 };
    vec![
        Account {
            harness: Harness::Claude,
            installed: true,
            signin: sign,
            plan: signed_in.then(|| "Max 20x".to_string()),
            limits: if signed_in {
                Limits::Windows { list: vec![win(WinKind::FiveHour, 62.0, 130), win(WinKind::Week, 93.0, 3 * 1440 + 240), win(WinKind::WeekOpus, 41.0, 3 * 1440 + 240)], at_ms: now }
            } else {
                Limits::Unknown("limits_signin")
            },
            days: days(24_000_000 * scale, 0.0),
            has_cost: false,
            live: None,
        },
        Account {
            harness: Harness::Codex,
            installed: true,
            signin: if signed_in { SignIn::Expired } else { SignIn::No },
            plan: signed_in.then(|| "Plus".to_string()),
            limits: if signed_in { Limits::Windows { list: vec![win(WinKind::FiveHour, 18.0, 250), win(WinKind::Week, 35.0, 5 * 1440)], at_ms: now } } else { Limits::Unknown("limits_codex_none") },
            days: days(6_000_000 * scale, 0.0),
            has_cost: false,
            live: None,
        },
        Account { harness: Harness::OpenCode, installed: true, signin: sign, plan: None, limits: Limits::None, days: days(3_000_000 * scale, 4.2), has_cost: true, live: None },
        Account {
            harness: Harness::Os,
            installed: true,
            signin: sign,
            plan: None,
            limits: Limits::None,
            days: days(1_800_000 * scale, 1.6),
            has_cost: true,
            live: signed_in.then(|| LiveUsage { session: OS_A.into(), used: 84_000, size: 200_000, cost: Some((0.37, "USD".into())), turn: Some((12_400, 910)) }),
        },
    ]
}

#[allow(clippy::too_many_arguments)]
fn live(pid: i32, h: Harness, cwd: &str, act: Activity, tool: Option<&str>, session: Option<(Harness, &str)>, name: Option<&str>, in_app: bool) -> Live {
    Live {
        pid,
        harness: h,
        cwd: cwd.into(),
        started_ms: now_ms() - 47 * MIN,
        activity: act,
        history: vec![0, 1, 2, 3, 3, 2, 1, 0, 1, 3, 3, 2, 3, 1],
        window_pid: Some(pid + 1),
        session: session.map(|(h, id)| (h, id.to_string())),
        name: name.map(str::to_string),
        in_mux: false,
        tool: tool.map(str::to_string),
        in_app,
    }
}

fn bay(name: &str, repo: &str, state: &'static str, procs: usize, ago_min: u64, harness: Option<&str>) -> bays::BayRow {
    bays::BayRow { name: name.into(), repo: repo.into(), state, procs, created: (now_ms() / 1000) as u64 - ago_min * 60, harness: harness.map(str::to_string) }
}

/// The made-up machine: agents of every harness, one running now, usage, three bays. Not `full`: nothing
/// is signed in and there are no sessions.
fn snapshot(dir: &Path, full: bool) -> Snapshot {
    if !full {
        return Snapshot { installed: Installed { claude: true, codex: true, opencode: true }, accounts: accounts(false), ..Default::default() };
    }
    let none = Path::new("/nonexistent/shot");
    let src = dir.join(format!("{CLAUDE_A}.jsonl"));
    let sessions = vec![
        session(Harness::Claude, CLAUDE_A, "Fix the boot splash flicker", "/home/cnr/code/os", Some("main"), Some("claude-opus-5-5"), 8, 3, &src),
        session(Harness::Os, OS_A, "", "/home/cnr", None, Some("llama3.2:3b"), 14, 12, none),
        session(Harness::Codex, CODEX_A, "Port the theme loader to the new schema", "/home/cnr/code/os", Some("themes"), Some("gpt-5-codex"), 26, 55, none),
        session(Harness::Claude, CLAUDE_B, "Why does the monitor repaint at idle", "/home/cnr/code/os", Some("main"), Some("claude-sonnet-5-5"), 31, 130, none),
        session(Harness::OpenCode, OC_A, "Draft the release notes", "/home/cnr/code/site", Some("docs"), Some("qwen2.5-coder:14b"), 9, 240, none),
        session(Harness::Claude, CLAUDE_C, "Tidy the image build script", "/home/cnr/code/os/image", Some("image-clean"), Some("claude-opus-5-5"), 64, 26 * 60, none),
        session(Harness::Codex, CODEX_B, "Explain the focus ring spec", "/home/cnr/code/game", None, Some("gpt-5-codex"), 5, 2 * 24 * 60, none),
        session(Harness::Os, OS_B, "Open the disk analyzer", "/home/cnr", None, None, 4, 3 * 24 * 60, none),
        session(Harness::Claude, CLAUDE_D, "Rename the settings keys", "/home/cnr/code/tools", Some("main"), Some("claude-sonnet-5-5"), 12, 9 * 24 * 60, none),
    ];
    Snapshot {
        live: vec![
            live(4101, Harness::Claude, "/home/cnr/code/os", Activity::Working, Some("Bash"), None, Some("Fix the boot splash flicker"), false),
            live(4222, Harness::Codex, "/home/cnr/code/os", Activity::Idle, None, Some((Harness::Codex, CODEX_A)), Some("themes"), false),
            live(4377, Harness::OpenCode, "/home/cnr/code/site", Activity::Attention, Some("Edit"), Some((Harness::OpenCode, OC_A)), None, false),
        ],
        sessions,
        installed: Installed { claude: true, codex: true, opencode: true },
        os_current: Some(OS_A.into()),
        accounts: accounts(true),
        bays: vec![bay("splash-fix", "os", "running", 3, 18, Some("claude")), bay("theme-port", "os", "ready", 0, 95, Some("codex")), bay("notes", "site", "landed", 0, 26 * 60, None)],
    }
}

type Step = dyn Fn(&mut Hub, &mut Window, &mut Context<Hub>);

fn pump(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, frames: usize) -> anyhow::Result<()> {
    for _ in 0..frames {
        cx.update_window(handle, |_, window, cx| window.draw(cx).clear(cx))?;
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(25));
    }
    Ok(())
}

/// Opens a window of `w` x `h`, runs each step (frames settle after it), then saves the picture.
fn shoot(cx: &mut HeadlessAppContext, out: &Path, name: &str, (w, h): (f32, f32), steps: &[&Step]) -> anyhow::Result<()> {
    let (tx, rx) = async_channel::bounded::<Snapshot>(2);
    let ctl = Arc::new(worker::Ctl::default());
    let window = cx.open_window(size(px(w), px(h)), |window, cx| {
        let view = cx.new(|cx| Hub::new(rx, ctl, window, cx));
        window.focus(&view.read(cx).focus.clone(), cx);
        view
    })?;
    let handle: AnyWindowHandle = window.into();
    cx.simulate_window_scale_factor_change(handle, 1.0);
    pump(cx, handle, 3)?;
    for step in steps {
        cx.update_window(handle, |root, window, cx| {
            let hub = root.downcast::<Hub>().expect("the hub is the window's root");
            hub.update(cx, |hub, cx| step(hub, window, cx));
        })?;
        pump(cx, handle, 50)?;
    }
    let image = cx.update_window(handle, |_, window, cx| {
        window.draw(cx).clear(cx);
        let image = window.render_to_image();
        window.remove_window();
        image
    })??;
    image.save(out.join(format!("agents-{name}.png")))?;
    drop(tx);
    Ok(())
}

fn can_chat(hub: &mut Hub) {
    hub.reader.can = Some(reader::Can { resume: Ok(()), folder: Ok(()), chat: Ok(()) });
}

#[test]
#[ignore]
fn shot() {
    let Some(out) = std::env::var_os("OS_AGENTS_SHOT").map(PathBuf::from) else { return };
    std::fs::create_dir_all(&out).unwrap();
    let dir = shot_dir();
    write_transcript(&dir.join(format!("{CLAUDE_A}.jsonl")));
    let mut cx = HeadlessAppContext::with_platform(text_system(), Arc::new(()), gpui_platform::current_headless_renderer);
    let full = (1180.0, 760.0);
    let narrow = (760.0, 760.0);
    let d = dir.clone();
    let load: Box<Step> = Box::new(move |hub, _w, cx| hub.apply(snapshot(&d, true), cx));
    let d = dir.clone();
    let empty: Box<Step> = Box::new(move |hub, _w, cx| hub.apply(snapshot(&d, false), cx));
    let open = |h: Harness, id: &'static str| -> Box<Step> { Box::new(move |hub, w, cx| hub.open_session((h, id.to_string()), w, cx)) };
    let go = |v: View, h: Option<Harness>| -> Box<Step> { Box::new(move |hub, w, cx| hub.go(v, h, w, cx)) };
    let chat_ok: Box<Step> = Box::new(|hub, _w, _cx| can_chat(hub));

    shoot(&mut cx, &out, "overview", full, &[&*load]).unwrap();
    shoot(&mut cx, &out, "live", full, &[&*load, &*go(View::Live, None)]).unwrap();
    shoot(&mut cx, &out, "sessions", full, &[&*load, &*go(View::Sessions, None)]).unwrap();
    shoot(&mut cx, &out, "sessions-claude", full, &[&*load, &*go(View::Sessions, Some(Harness::Claude))]).unwrap();
    shoot(&mut cx, &out, "sessions-project-menu", full, &[&*load, &*go(View::Sessions, None), &|hub, _w, _cx| hub.project_menu = true]).unwrap();
    shoot(&mut cx, &out, "sessions-search", full, &[&*load, &*go(View::Sessions, None), &|hub, _w, _cx| hub.searching = true]).unwrap();
    shoot(&mut cx, &out, "reader", full, &[&*load, &*open(Harness::Claude, CLAUDE_A), &*chat_ok]).unwrap();
    shoot(
        &mut cx,
        &out,
        "reader-composer",
        full,
        &[&*load, &*open(Harness::Claude, CLAUDE_A), &*chat_ok, &|hub, w, cx| {
            hub.focus_composer(w, cx);
            hub.composer.input.update(cx, |i, cx| i.set_text("Retry on DP-2 and show me the output", w, cx));
        }],
    )
    .unwrap();
    shoot(
        &mut cx,
        &out,
        "reader-os-composer",
        full,
        &[&*load, &*open(Harness::Os, OS_A), &|hub, w, cx| {
            hub.focus_composer(w, cx);
            hub.set_pending(Some(composer::Pending { key: (Harness::Os, OS_A.into()), text: "Open the disk analyzer on /home".into(), users_before: Some(0) }));
        }],
    )
    .unwrap();
    shoot(&mut cx, &out, "reader-narrow", narrow, &[&*load, &*open(Harness::Claude, CLAUDE_A), &*chat_ok]).unwrap();
    shoot(&mut cx, &out, "sheet-new", full, &[&*load, &|hub, w, cx| hub.open_new_sheet(None, w, cx)]).unwrap();
    shoot(&mut cx, &out, "sheet-rename", full, &[&*load, &*open(Harness::Claude, CLAUDE_B), &|hub, w, cx| hub.open_rename(w, cx)]).unwrap();
    shoot(&mut cx, &out, "sheet-delete", full, &[&*load, &*open(Harness::Claude, CLAUDE_B), &|hub, _w, cx| hub.ask_delete(cx)]).unwrap();
    shoot(&mut cx, &out, "sheet-stop", full, &[&*load, &*go(View::Live, None), &|hub, _w, cx| hub.ask_stop(4101, false, "Fix the boot splash flicker".into(), cx)]).unwrap();
    shoot(&mut cx, &out, "sheet-discard-bay", full, &[&*load, &*go(View::Live, None), &|hub, _w, cx| hub.ask_discard_bay("splash-fix".into(), cx)]).unwrap();
    let sign_in = |events: Vec<signin::Ev>| -> Box<Step> {
        Box::new(move |hub, _w, cx| {
            let code = cx.new(|cx| os_ui::input::TextInput::new(cx, i18n::t("code_ph").to_string()));
            let mut flow = signin::Flow::default();
            for ev in events.clone() {
                flow.apply(ev);
            }
            hub.sheet = Some(sheet::Sheet::SignIn(sheet::SignInSheet { harness: Harness::Claude, flow, code, login: None, tok: 1 }));
        })
    };
    shoot(&mut cx, &out, "sheet-signin-starting", full, &[&*load, &*sign_in(vec![])]).unwrap();
    let browser = vec![signin::Ev::Url("https://claude.example/oauth/authorize?code=true&client_id=shot".into()), signin::Ev::AsksCode];
    shoot(&mut cx, &out, "sheet-signin-browser", full, &[&*load, &*sign_in(browser)]).unwrap();
    let failed = vec![signin::Ev::Exited { ok: false, last: Some("Login failed: the code was not accepted".into()) }];
    shoot(&mut cx, &out, "sheet-signin-failed", full, &[&*load, &*sign_in(failed)]).unwrap();
    shoot(&mut cx, &out, "error-status", full, &[&*load, &|hub, _w, cx| hub.set_status("Could not reach the usage service", true, cx)]).unwrap();
    shoot(&mut cx, &out, "empty-overview", full, &[&*empty]).unwrap();
    shoot(&mut cx, &out, "empty-sessions", full, &[&*empty, &*go(View::Sessions, None)]).unwrap();
    shoot(&mut cx, &out, "empty-live", full, &[&*empty, &*go(View::Live, None)]).unwrap();
    shoot(&mut cx, &out, "narrow-overview", narrow, &[&*load]).unwrap();
    shoot(&mut cx, &out, "narrow-sessions", narrow, &[&*load, &*go(View::Sessions, None)]).unwrap();
    shoot(&mut cx, &out, "narrow-live", narrow, &[&*load, &*go(View::Live, None)]).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    // The GPU driver's threads outlive the headless app; leave without their destructors (WSL).
    unsafe { libc::_exit(0) }
}
