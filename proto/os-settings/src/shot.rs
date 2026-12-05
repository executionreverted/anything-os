//! Offscreen shots of Settings for review, no display needed (GPUI's headless app on wgpu):
//!   OS_SETTINGS_SHOT=/tmp/shots cargo test shot -- --ignored
//! Writes settings-<page>.png for every section, the home grid, the search with and without results,
//! a narrow window and a pending confirm. Pages that call system tools show their empty or error
//! states, which is what a machine without them looks like.
use super::*;
use os_calendar::account::{Account, Config, Provider, SecretStore};
use os_calendar::status::{AccountStatus, Status};
use os_calendar::vdir::Calendar;
use sections::calendar::{CalData, Form, Pick};
use gpui::{AnyWindowHandle, AppContext, HeadlessAppContext, PlatformTextSystem};
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::Arc;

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

/// Opens a window of `width` x 720, lets `setup` drive the view through its own navigation, and saves
/// the picture. The page's background reads get a moment to land before the shot.
fn shoot(cx: &mut HeadlessAppContext, out: &Path, name: &str, width: f32, setup: impl Fn(&mut Settings, &mut Window, &mut Context<Settings>) + 'static) -> anyhow::Result<()> {
    shoot_late(cx, out, name, width, setup, |_| {})
}

/// `late` runs once the page's own background read has landed, so staged data is not overwritten by it.
fn shoot_late(
    cx: &mut HeadlessAppContext,
    out: &Path,
    name: &str,
    width: f32,
    setup: impl Fn(&mut Settings, &mut Window, &mut Context<Settings>) + 'static,
    late: impl Fn(&mut Settings),
) -> anyhow::Result<()> {
    let window = cx.open_window(size(px(width), px(720.0)), |window, cx| {
        cx.new(|cx| {
            let mut s = Settings::new(window, cx);
            setup(&mut s, window, cx);
            // The key-to-page morph is an animation; the shot wants the page at rest.
            s.morph = None;
            s
        })
    })?;
    let handle: AnyWindowHandle = window.into();
    cx.simulate_window_scale_factor_change(handle, 1.0);
    cx.update_window(handle, |_, window, cx| window.draw(cx).clear(cx))?;
    cx.run_until_parked();
    std::thread::sleep(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    window.update(cx, |s, _, cx| {
        late(s);
        cx.notify();
    })?;
    let image = cx.update_window(handle, |_, window, cx| {
        window.draw(cx).clear(cx);
        let image = window.render_to_image();
        window.remove_window();
        image
    })??;
    image.save(out.join(format!("{name}.png")))?;
    Ok(())
}

fn search(s: &mut Settings, window: &mut Window, cx: &mut Context<Settings>, text: &str) {
    s.search.update(cx, |i, cx| i.set_text(text, window, cx));
    s.query = text.to_string();
}

/// Two accounts, their calendars and sync states; `ok` false makes the second fail.
fn fake_calendar(ok: bool) -> CalData {
    let acct = |id: &str, provider, user: &str| Account { id: id.into(), provider, url: String::new(), username: user.into(), secret: SecretStore::Keyring };
    let cal = |account: &str, name: &str| Calendar { id: format!("{account}/{name}"), account: account.into(), dir: PathBuf::new(), name: name.into(), color: Some("#4a7bd0".into()) };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let mut status = Status::default();
    status.accounts.insert("icloud".into(), AccountStatus { last_try: Some(now - 120), last_ok: Some(now - 120), error: None, discovered: Some(now - 3600) });
    status.accounts.insert(
        "work".into(),
        AccountStatus { last_try: Some(now - 60), last_ok: Some(if ok { now - 60 } else { now - 86_400 }), error: (!ok).then(|| "The server refused the password".to_string()), discovered: None },
    );
    CalData {
        cfg: Config { accounts: vec![acct("icloud", Provider::ICloud, "me@icloud.com"), acct("work", Provider::Fastmail, "me@work.example")], default: Some("icloud/Home".into()), hidden: vec!["work/Holidays".into()] },
        cals: vec![cal("icloud", "Home"), cal("icloud", "Family"), cal("work", "Meetings"), cal("work", "Holidays")],
        status,
        url: String::new(),
    }
}

#[test]
#[ignore]
fn shot() {
    let Some(out) = std::env::var_os("OS_SETTINGS_SHOT").map(PathBuf::from) else { return };
    std::fs::create_dir_all(&out).unwrap();
    let mut cx = HeadlessAppContext::with_platform(text_system(), Arc::new(()), gpui_platform::current_headless_renderer);
    shoot(&mut cx, &out, "settings-home", 1040.0, |_, _, _| {}).unwrap();
    for (i, sec) in SECTIONS.iter().enumerate() {
        shoot(&mut cx, &out, &format!("settings-{}", sec.id), 1040.0, move |s, _, cx| s.open_section(i, cx)).unwrap();
    }
    shoot(&mut cx, &out, "settings-search", 1040.0, |s, w, cx| search(s, w, cx, "wifi")).unwrap();
    shoot(&mut cx, &out, "settings-search-none", 1040.0, |s, w, cx| search(s, w, cx, "zzzqqq")).unwrap();
    let dense = catalog::section_index("appearance").unwrap();
    shoot(&mut cx, &out, "settings-appearance-narrow", 760.0, move |s, _, cx| s.open_section(dense, cx)).unwrap();
    let agent = catalog::section_index("agent").unwrap();
    shoot(&mut cx, &out, "settings-agent-confirm", 1040.0, move |s, _, cx| {
        s.open_section(agent, cx);
        s.confirm("heartbeat_reset");
    })
    .unwrap();
    let cal = catalog::section_index("calendar").unwrap();
    shoot_late(&mut cx, &out, "settings-calendar-accounts", 1040.0, move |s, _, cx| s.open_section(cal, cx), |s| s.cal.data = Some(fake_calendar(true))).unwrap();
    shoot_late(&mut cx, &out, "settings-calendar-error", 1040.0, move |s, _, cx| s.open_section(cal, cx), |s| s.cal.data = Some(fake_calendar(false))).unwrap();
    shoot_late(&mut cx, &out, "settings-calendar-connect", 1040.0, move |s, _, cx| s.open_section(cal, cx), |s| {
        s.cal.data = Some(CalData::default());
        s.cal.form = Some(Form { pick: Pick::Dav(Provider::ICloud), texts: Default::default() });
    })
    .unwrap();
    // The GPU driver's threads outlive the headless app; leave without their destructors (WSL).
    unsafe { libc::_exit(0) }
}
