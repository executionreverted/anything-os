//! os-monitor: the system monitor, an instrument panel of the machine. CPU (the whole and each core,
//! with its last minute), memory and swap, disk and network throughput, temperatures, the GPU and
//! the battery where they report, and the process list (sort by a column, filter by typing, end a
//! process after a confirm). It is its own app rather than a Settings section: it is a live readout
//! you keep beside your work and open from the launcher, and Settings is for changing things.
//!
//! It reads /proc and /sys directly (collect.rs, procs.rs), every 1.5 s and only while the window is
//! being drawn: a hidden window (another workspace, minimized) gets no frames from the compositor,
//! so the sampling stops until it shows again. The ask key hands a snapshot to the agent ("why is my
//! fan loud").
//!
//! Keys: ↑ ↓ select, Delete end the selected process, Enter confirm, Esc cancel / close, Ctrl+F or /
//! filter, Space pause, 1 2 3 4 sort by CPU, memory, name, PID (again: reverse).
#[path = "../../os-files/src/fsops.rs"]
#[allow(dead_code)]
mod fsops;

mod collect;
mod i18n;
mod procs;
#[cfg(test)]
mod shot;

use collect::{Battery, CpuTimes, Gpu, Io, Mem, Root, Sensor};
use gpui::{
    div, prelude::*, px, App, Bounds, Context, Entity, FocusHandle, Focusable, KeyDownEvent, Rgba, SharedString, TitlebarOptions, Window, WindowBounds, WindowOptions,
};
use i18n::t;
use os_ui::icons::{icon, tip_keys, Icon};
use os_ui::input::{TextInput, TextInputEvent};
use os_ui::{chrome, dotmatrix, style};
use procs::{Kill, Proc, Refusal, Sampler, SortKey};
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

const HEADER_H: f32 = 48.0;
const STATUS_H: f32 = 30.0;
const PAD: f32 = 12.0;
const ROW_H: f32 = 26.0;
/// How often the readings refresh.
const EVERY: Duration = Duration::from_millis(1500);
/// A window not drawn for this long is hidden: no sampling until it is drawn again.
const HIDDEN_AFTER: Duration = Duration::from_secs(4);
/// Samples kept for the history graphs (a minute and a half).
const HISTORY: usize = 60;
/// Hot: a temperature drawn in the alert red.
const HOT_C: f32 = 85.0;

fn label(text: impl Into<SharedString>, color: Rgba) -> gpui::Div {
    div().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(color).child(text.into())
}

fn rate_text(bps: f64) -> String {
    format!("{}/s", fsops::human_size(bps.max(0.0) as u64))
}

/// One reading of everything, taken off the UI thread.
struct Sample {
    cpu: Vec<CpuTimes>,
    mem: Mem,
    disk: Io,
    net: Io,
    temps: Vec<Sensor>,
    battery: Option<Battery>,
    gpu: Option<Gpu>,
    load: Option<f32>,
    procs: Vec<Proc>,
    at: Instant,
}

fn sample(root: &Root, users: &HashMap<u32, String>, page: u64) -> Sample {
    Sample {
        cpu: collect::cpu_times(root),
        mem: collect::mem(root),
        disk: collect::disk_io(root),
        net: collect::net_io(root),
        temps: collect::temps(root),
        battery: collect::battery(root),
        gpu: collect::gpu(root),
        load: collect::load(root),
        procs: procs::read_all(root, users, page),
        at: Instant::now(),
    }
}

struct Status {
    text: String,
    bad: bool,
    token: u64,
}

struct Monitor {
    focus: FocusHandle,
    root: Root,
    users: HashMap<u32, String>,
    page: u64,
    cpu_name: String,
    prev: Option<Sample>,
    /// 0..1: the whole machine first, then each core.
    cpu: Vec<f32>,
    cpu_hist: VecDeque<f32>,
    mem: Mem,
    disk: (f64, f64),
    disk_hist: VecDeque<f64>,
    net: (f64, f64),
    net_hist: VecDeque<f64>,
    temps: Vec<Sensor>,
    battery: Option<Battery>,
    gpu: Option<Gpu>,
    load: Option<f32>,
    procs: Vec<Proc>,
    sampler: Sampler,
    sort: SortKey,
    desc: bool,
    filter: Entity<TextInput>,
    query: String,
    selected: Option<i32>,
    kill: Kill,
    status: Option<Status>,
    status_token: u64,
    paused: bool,
    busy: bool,
    last_drawn: Instant,
}

fn push<T>(q: &mut VecDeque<T>, v: T) {
    if q.len() == HISTORY {
        q.pop_front();
    }
    q.push_back(v);
}

impl Monitor {
    fn new(root: Root, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| TextInput::new(cx, t("ph_filter")));
        cx.subscribe_in(&filter, window, |this, input, ev: &TextInputEvent, window, cx| match ev {
            TextInputEvent::Changed => {
                this.query = input.read(cx).text().to_string();
                cx.notify();
            }
            TextInputEvent::Submit(_) | TextInputEvent::Cancel => {
                window.focus(&this.focus, cx);
                cx.notify();
            }
            _ => {}
        })
        .detach();
        // SAFETY: sysconf has no preconditions.
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(4096) as u64;
        let users = procs::users(&root);
        let mut m = Self {
            focus: cx.focus_handle(),
            cpu_name: collect::cpu_name(&root).unwrap_or_default(),
            root,
            users,
            page,
            prev: None,
            cpu: Vec::new(),
            cpu_hist: VecDeque::new(),
            mem: Mem::default(),
            disk: (0.0, 0.0),
            disk_hist: VecDeque::new(),
            net: (0.0, 0.0),
            net_hist: VecDeque::new(),
            temps: Vec::new(),
            battery: None,
            gpu: None,
            load: None,
            procs: Vec::new(),
            sampler: Sampler::default(),
            sort: SortKey::Cpu,
            desc: true,
            filter,
            query: String::new(),
            selected: None,
            kill: Kill::Idle,
            status: None,
            status_token: 0,
            paused: false,
            busy: false,
            last_drawn: Instant::now(),
        };
        let first = sample(&m.root, &m.users, m.page);
        m.apply(first);
        m
    }

    /// Takes in a new sample: rates and shares against the previous one.
    fn apply(&mut self, s: Sample) {
        let mut procs = s.procs;
        if let Some(p) = &self.prev {
            let secs = s.at.duration_since(p.at).as_secs_f64();
            self.cpu = p.cpu.iter().zip(&s.cpu).map(|(a, b)| collect::usage(*a, *b)).collect();
            push(&mut self.cpu_hist, self.cpu.first().copied().unwrap_or(0.0));
            self.disk = collect::rate(p.disk, s.disk, secs);
            push(&mut self.disk_hist, self.disk.0 + self.disk.1);
            self.net = collect::rate(p.net, s.net, secs);
            push(&mut self.net_hist, self.net.0 + self.net.1);
            let all = s.cpu.first().map_or(0, |c| c.total).saturating_sub(p.cpu.first().map_or(0, |c| c.total));
            self.sampler.update(&mut procs, all, s.cpu.len().saturating_sub(1).max(1));
        } else {
            self.sampler.update(&mut procs, 0, 1);
        }
        procs::sort(&mut procs, self.sort, self.desc);
        self.procs = procs;
        self.mem = s.mem;
        self.temps = s.temps.clone();
        self.battery = s.battery.clone();
        self.gpu = s.gpu.clone();
        self.load = s.load;
        self.prev = Some(Sample { procs: Vec::new(), temps: Vec::new(), ..s });
    }

    fn start(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(EVERY).await;
            let job = this.update(cx, |v, cx| {
                // Asking for a frame costs nothing while hidden; it is how a window shown again
                // starts drawing, and so sampling, at once.
                cx.notify();
                (!v.paused && !v.busy && v.last_drawn.elapsed() < HIDDEN_AFTER).then(|| {
                    v.busy = true;
                    (v.root.clone(), v.users.clone(), v.page)
                })
            });
            let Ok(job) = job else { break };
            let Some((root, users, page)) = job else { continue };
            let s = cx.background_executor().spawn(async move { sample(&root, &users, page) }).await;
            if this.update(cx, |v, cx| {
                v.busy = false;
                v.apply(s);
                cx.notify();
            })
            .is_err()
            {
                break;
            }
        })
        .detach();
    }

    fn set_status(&mut self, text: impl Into<String>, bad: bool, cx: &mut Context<Self>) {
        self.status_token += 1;
        let token = self.status_token;
        self.status = Some(Status { text: text.into(), bad, token });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(if bad { 4500 } else { 2400 })).await;
            let _ = this.update(cx, |v, cx| {
                if v.status.as_ref().is_some_and(|s| s.token == token) {
                    v.status = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn visible(&self) -> Vec<&Proc> {
        procs::filter(&self.procs, &self.query)
    }

    fn set_sort(&mut self, key: SortKey, cx: &mut Context<Self>) {
        if self.sort == key {
            self.desc = !self.desc;
        } else {
            self.sort = key;
            self.desc = key.default_desc();
        }
        procs::sort(&mut self.procs, self.sort, self.desc);
        cx.notify();
    }

    fn move_selection(&mut self, d: i64, cx: &mut Context<Self>) {
        let pids: Vec<i32> = self.visible().iter().map(|p| p.pid).collect();
        if pids.is_empty() {
            return;
        }
        let at = self.selected.and_then(|s| pids.iter().position(|p| *p == s));
        let next = match at {
            Some(i) => (i as i64 + d).clamp(0, pids.len() as i64 - 1) as usize,
            None => 0,
        };
        self.selected = Some(pids[next]);
        cx.notify();
    }

    fn ask_end(&mut self, pid: i32, cx: &mut Context<Self>) {
        let Some(p) = self.procs.iter().find(|p| p.pid == pid).cloned() else { return };
        self.selected = Some(pid);
        match self.kill.ask(&p, std::process::id() as i32) {
            Ok(()) => cx.notify(),
            Err(Refusal::Protected) => self.set_status(t("protected"), true, cx),
            Err(Refusal::Kernel) => self.set_status(t("kernel"), true, cx),
        }
    }

    fn confirm_end(&mut self, cx: &mut Context<Self>) {
        let name = match &self.kill {
            Kill::Asking { name, .. } => name.clone(),
            Kill::Idle => return,
        };
        let Some((pid, sig)) = self.kill.confirm() else { return };
        if let Err(e) = procs::send(pid, sig) {
            self.set_status(e.to_string(), true, cx);
            return;
        }
        self.set_status(format!("{} {name}", t("ended")), false, cx);
        if sig == libc::SIGTERM {
            // Still there in two seconds: offer to force it.
            let root = self.root.clone();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                if procs::alive(&root, pid) {
                    let _ = this.update(cx, |v, cx| {
                        if v.kill == Kill::Idle {
                            v.kill.still_running(pid, name);
                            cx.notify();
                        }
                    });
                }
            })
            .detach();
        }
    }

    /// A short snapshot for the agent: the readings and the busiest processes.
    fn snapshot(&self) -> String {
        let gb = |b: u64| format!("{:.1} GB", b as f64 / 1e9);
        let mut s = format!(
            "Here is my system right now: CPU {:.0}% over {} cores{}, memory {} of {}, swap {} of {}, disk {} read / {} written, network {} down / {} up",
            self.cpu.first().copied().unwrap_or(0.0) * 100.0,
            self.cpu.len().saturating_sub(1),
            self.load.map(|l| format!(" (load {l:.2})")).unwrap_or_default(),
            gb(self.mem.used()),
            gb(self.mem.total),
            gb(self.mem.swap_used()),
            gb(self.mem.swap_total),
            rate_text(self.disk.0),
            rate_text(self.disk.1),
            rate_text(self.net.0),
            rate_text(self.net.1),
        );
        if let Some(hot) = self.temps.iter().max_by(|a, b| a.celsius.total_cmp(&b.celsius)) {
            s += &format!(", hottest sensor {} at {:.0}°C", hot.label, hot.celsius);
        }
        if let Some(b) = &self.battery {
            s += &format!(", battery {}%{}", b.percent, if b.charging { " charging" } else { "" });
        }
        let mut top = self.procs.clone();
        procs::sort(&mut top, SortKey::Cpu, true);
        let list: Vec<String> = top.iter().take(6).map(|p| format!("{} (pid {}) {:.0}% CPU {}", p.name, p.pid, p.cpu, fsops::human_size(p.rss))).collect();
        s += &format!(". Busiest processes: {}. Explain what is using the machine and whether anything needs my attention; do not end any process without asking me.", list.join("; "));
        s
    }

    fn ask_agent(&mut self, cx: &mut Context<Self>) {
        match fsops::write_inbox(&self.snapshot()) {
            Ok(()) => self.set_status(t("sent_agent"), false, cx),
            Err(e) => self.set_status(e.to_string(), true, cx),
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        let ctrl = ks.modifiers.control;
        let asking = self.kill != Kill::Idle;
        match ks.key.as_str() {
            "enter" | "y" if asking => self.confirm_end(cx),
            "escape" | "n" if asking => {
                self.kill.cancel();
                cx.notify();
            }
            "escape" => window.remove_window(),
            "down" => self.move_selection(1, cx),
            "up" => self.move_selection(-1, cx),
            "delete" => {
                if let Some(pid) = self.selected {
                    self.ask_end(pid, cx);
                }
            }
            "f" if ctrl => window.focus(&self.filter.focus_handle(cx), cx),
            "/" => window.focus(&self.filter.focus_handle(cx), cx),
            "space" => {
                self.paused = !self.paused;
                cx.notify();
            }
            "1" => self.set_sort(SortKey::Cpu, cx),
            "2" => self.set_sort(SortKey::Mem, cx),
            "3" => self.set_sort(SortKey::Name, cx),
            "4" => self.set_sort(SortKey::Pid, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    // ------------------------------------------------------------------ drawing

    fn key(&self, id: &'static str, ic: Icon, tip_key: &'static str, keys: &'static str, on: bool) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .flex_none()
            .size(px(30.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(9.0))
            .cursor_pointer()
            .when(on, |d| d.bg(style::key()))
            .hover(|s| s.bg(style::key_hover()))
            .tooltip(tip_keys(t(tip_key), keys))
            .child(icon(ic, 16.0, if on { style::text() } else { style::muted() }))
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .h(px(HEADER_H))
            .flex_none()
            .px(px(PAD + 4.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .border_b_1()
            .border_color(style::edge())
            .child(dotmatrix::dot_icon(dotmatrix::MONITOR, 2.0, style::text(), style::dot_off()))
            .child(div().font_family(style::sans()).text_size(px(13.0)).text_color(style::text()).child(t("title")))
            .child(label(self.cpu_name.clone(), style::faint()).min_w_0().truncate())
            .child(div().flex_1())
            .child(self.key("m-pause", if self.paused { Icon::Play } else { Icon::Pause }, if self.paused { "resume" } else { "pause" }, "SPACE", self.paused).on_click(cx.listener(|this, _e, _w, cx| {
                this.paused = !this.paused;
                cx.notify();
            })))
            .child(self.key("m-ask", Icon::Sparkles, "ask", "", false).on_click(cx.listener(|this, _e, _w, cx| this.ask_agent(cx))))
            .child(div().flex_none().w(px(6.0)))
            .child(chrome::window_controls())
    }

    fn module(ic: Icon, title: &'static str, grow: f32) -> gpui::Div {
        div()
            .flex_grow(grow)
            .flex_basis(px(220.0 * grow))
            .min_w(px(200.0))
            .p(px(14.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .rounded(px(style::RADIUS_PANEL))
            .bg(style::tile())
            .child(div().flex().items_center().gap(px(6.0)).child(icon(ic, 14.0, style::muted())).child(label(t(title), style::muted())))
    }

    fn readout(text: &str) -> gpui::AnyElement {
        if dotmatrix::supports(text) {
            dotmatrix::dot_text(text, 3.0, style::text(), style::dot_off_tile())
        } else {
            div().font_family(style::sans()).text_size(px(24.0)).text_color(style::text()).child(text.to_string()).into_any_element()
        }
    }

    /// The last minute as thin bars, newest on the right; `scale` maps a value to 0..1.
    fn history<T: Copy>(values: &VecDeque<T>, scale: impl Fn(T) -> f32, h: f32, hot: Option<f32>) -> gpui::Div {
        let pad = HISTORY.saturating_sub(values.len());
        div()
            .h(px(h))
            .flex()
            .items_end()
            .gap(px(1.0))
            .children((0..pad).map(|_| div().flex_1().h(px(1.0)).bg(style::dot_off_tile())))
            .children(values.iter().map(|v| {
                let f = scale(*v).clamp(0.0, 1.0);
                let ink = if hot.is_some_and(|hot| f >= hot) { style::red() } else { style::muted() }; // red: NEEDS-YOU (pinned at the top)
                div().flex_1().h(px((f * h).max(1.0))).bg(ink)
            }))
    }

    /// A fill bar; `alert` draws it in the alert red.
    fn meter(frac: f32, alert: bool) -> gpui::Div {
        let f = frac.clamp(0.0, 1.0);
        let ink = if alert { style::red() } else { style::text() }; // red: NEEDS-YOU (almost full, almost empty)
        div().h(px(6.0)).w_full().rounded_full().bg(style::dot_off_tile()).child(div().h_full().w(gpui::relative(f)).rounded_full().bg(ink))
    }

    fn pair(a: (&'static str, String), b: (&'static str, String)) -> gpui::Div {
        let cell = |(k, v): (&'static str, String)| div().flex().flex_col().gap(px(2.0)).child(label(t(k), style::faint())).child(div().font_family(style::sans()).text_size(px(14.0)).text_color(style::text()).font_features(style::tabular()).child(v));
        div().flex().gap(px(24.0)).child(cell(a)).child(cell(b))
    }

    fn render_modules(&self) -> impl IntoElement {
        let total = self.cpu.first().copied().unwrap_or(0.0);
        let cores = self.cpu.iter().skip(1).copied().collect::<Vec<_>>();
        let cpu = Self::module(Icon::Cpu, "cpu", 1.6)
            .child(div().flex().items_end().justify_between().child(Self::readout(&format!("{:.0}%", total * 100.0))).children(self.load.map(|l| label(format!("{} {l:.2}", t("load")), style::faint()))))
            .child(div().flex().items_end().gap(px(3.0)).h(px(28.0)).children(cores.iter().map(|c| {
                let ink = if *c >= 0.95 { style::red() } else { style::text() }; // red: NEEDS-YOU (a core pinned)
                div().flex_1().max_w(px(10.0)).h_full().rounded(px(2.0)).bg(style::dot_off_tile()).flex().flex_col().justify_end().child(div().w_full().h(gpui::relative(c.clamp(0.0, 1.0))).rounded(px(2.0)).bg(ink))
            })))
            .child(Self::history(&self.cpu_hist, |v| v, 34.0, Some(0.95)));
        let m = self.mem;
        let frac = |a: u64, b: u64| if b == 0 { 0.0 } else { a as f32 / b as f32 };
        let mem = Self::module(Icon::MemoryStick, "memory", 1.0)
            .child(Self::readout(&format!("{:.0}%", frac(m.used(), m.total) * 100.0)))
            .child(Self::meter(frac(m.used(), m.total), frac(m.used(), m.total) >= 0.9))
            .child(label(format!("{} / {}", fsops::human_size(m.used()), fsops::human_size(m.total)), style::muted()))
            .when(m.swap_total > 0, |d| {
                d.child(div().flex().items_center().gap(px(6.0)).child(icon(Icon::Swap, 12.0, style::faint())).child(label(t("swap"), style::faint())).child(label(format!("{} / {}", fsops::human_size(m.swap_used()), fsops::human_size(m.swap_total)), style::muted())))
                    .child(Self::meter(frac(m.swap_used(), m.swap_total), frac(m.swap_used(), m.swap_total) >= 0.9))
            });
        let peak = |q: &VecDeque<f64>| q.iter().copied().fold(1.0f64, f64::max);
        let (dpeak, npeak) = (peak(&self.disk_hist), peak(&self.net_hist));
        let disk = Self::module(Icon::HardDrive, "disk", 1.0)
            .child(Self::pair(("read", rate_text(self.disk.0)), ("write", rate_text(self.disk.1))))
            .child(Self::history(&self.disk_hist, move |v| (v / dpeak) as f32, 34.0, None));
        let net = Self::module(Icon::Network, "network", 1.0)
            .child(Self::pair(("down", rate_text(self.net.0)), ("up", rate_text(self.net.1))))
            .child(Self::history(&self.net_hist, move |v| (v / npeak) as f32, 34.0, None));
        let temps = Self::module(Icon::Thermometer, "temps", 1.0).child(if self.temps.is_empty() {
            label(t("no_sensors"), style::faint()).into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .children(self.temps.iter().take(6).map(|s| {
                    let ink = if s.celsius >= HOT_C { style::red() } else { style::text() }; // red: NEEDS-YOU (hot)
                    div().flex().justify_between().gap(px(10.0)).child(label(s.label.clone(), style::muted()).min_w_0().truncate()).child(label(format!("{:.0}°C", s.celsius), ink).flex_none().font_features(style::tabular()))
                }))
                .into_any_element()
        });
        let gpu = self.gpu.as_ref().map(|g| {
            Self::module(Icon::Gauge, "gpu", 1.0)
                .children(g.busy.map(|b| Self::readout(&format!("{:.0}%", b * 100.0))))
                .children(g.busy.map(|b| Self::meter(b, false)))
                .children(g.vram_used.map(|u| label(format!("{} {} / {}", t("vram"), fsops::human_size(u), g.vram_total.map(fsops::human_size).unwrap_or_default()), style::muted())))
        });
        let battery = self.battery.as_ref().map(|b| {
            let low = b.percent <= 10 && !b.charging;
            Self::module(Icon::Battery, "battery", 1.0)
                .child(Self::readout(&format!("{}%", b.percent)))
                .child(Self::meter(b.percent as f32 / 100.0, low))
                .child(label(format!("{}{}", t(if b.charging { "charging" } else { "on_battery" }), b.watts.map(|w| format!(" · {w:.1} W")).unwrap_or_default()), style::muted()))
        });
        div().flex().flex_wrap().gap(px(PAD)).child(cpu).child(mem).child(disk).child(net).child(temps).children(gpu).children(battery)
    }

    fn column(&self, id: &'static str, key: SortKey, title: &'static str, w: Option<f32>, right: bool, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let on = self.sort == key;
        div()
            .id(id)
            .h(px(24.0))
            .px(px(6.0))
            .flex()
            .items_center()
            .gap(px(4.0))
            .when(right, |d| d.justify_end())
            .map(|d| match w {
                Some(w) => d.w(px(w)).flex_none(),
                None => d.flex_1().min_w_0(),
            })
            .rounded(px(6.0))
            .cursor_pointer()
            .hover(|s| s.bg(style::key_hover()))
            .child(label(t(title), if on { style::text() } else { style::faint() }))
            .when(on, |d| d.child(icon(if self.desc { Icon::ChevronDown } else { Icon::ChevronUp }, 12.0, style::text())))
            .on_click(cx.listener(move |this, _e, _w, cx| this.set_sort(key, cx)))
    }

    fn render_procs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.visible();
        let count = shown.len();
        let rows: Vec<gpui::AnyElement> = shown
            .into_iter()
            .map(|p| {
                let pid = p.pid;
                let sel = self.selected == Some(pid);
                let cpu_ink = if p.cpu >= 90.0 { style::red() } else { style::text() }; // red: NEEDS-YOU (a process pinning a core)
                let gid = SharedString::from(format!("proc-{pid}"));
                div()
                    .id(("proc", pid as usize))
                    .group(gid.clone())
                    .h(px(ROW_H))
                    .flex_none()
                    .flex()
                    .items_center()
                    .px(px(6.0))
                    .rounded(px(6.0))
                    .when(sel, |d| d.bg(style::key()))
                    .when(!sel, |d| d.hover(|s| s.bg(style::key_hover())))
                    .on_click(cx.listener(move |this, _e, _w, cx| {
                        this.selected = Some(pid);
                        cx.notify();
                    }))
                    .child(div().flex_1().min_w_0().px(px(6.0)).truncate().font_family(style::sans()).text_size(px(12.0)).text_color(style::text()).child(p.name.clone()))
                    .child(label(p.user.clone(), style::muted()).w(px(96.0)).flex_none().px(px(6.0)).truncate())
                    .child(label(p.pid.to_string(), style::muted()).w(px(72.0)).flex_none().px(px(6.0)).flex().justify_end().font_features(style::tabular()))
                    .child(label(format!("{:.1}", p.cpu), cpu_ink).w(px(72.0)).flex_none().px(px(6.0)).flex().justify_end().font_features(style::tabular()))
                    .child(label(fsops::human_size(p.rss), style::muted()).w(px(88.0)).flex_none().px(px(6.0)).flex().justify_end().font_features(style::tabular()))
                    .child(
                        div()
                            .id(("end", pid as usize))
                            .w(px(28.0))
                            .h(px(22.0))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.0))
                            .invisible()
                            .when(sel, |d| d.visible())
                            .group_hover(gid.clone(), |s| s.visible())
                            .group(SharedString::from(format!("end-{pid}")))
                            .hover(|s| s.bg(style::key_hover()))
                            .tooltip(tip_keys(t("end"), "DEL"))
                            .child(icon(Icon::Stop, 14.0, style::muted()).group_hover(SharedString::from(format!("end-{pid}")), |s| s.text_color(style::red()))) // red: DESTRUCTIVE, only while hovered
                            .on_click(cx.listener(move |this, _e, _w, cx| {
                                cx.stop_propagation();
                                this.ask_end(pid, cx);
                            })),
                    )
                    .into_any_element()
            })
            .collect();
        let head = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .w(px(260.0))
                    .h(px(30.0))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .rounded(px(style::RADIUS))
                    .bg(style::key())
                    .child(icon(Icon::Search, 14.0, style::faint()))
                    .child(div().flex_1().min_w_0().child(self.filter.clone())),
            )
            .child(div().flex_1())
            // The count: an icon and a number.
            .child(div().flex().items_center().gap(px(6.0)).child(icon(Icon::Activity, 12.0, style::muted())).child(label(count.to_string(), style::muted()).font_features(style::tabular())));
        let columns = div()
            .flex()
            .items_center()
            .px(px(6.0))
            .child(self.column("c-name", SortKey::Name, "col_name", None, false, cx))
            .child(div().w(px(96.0)).flex_none().px(px(12.0)).child(label(t("col_user"), style::faint())))
            .child(self.column("c-pid", SortKey::Pid, "col_pid", Some(72.0), true, cx))
            .child(self.column("c-cpu", SortKey::Cpu, "col_cpu", Some(72.0), true, cx))
            .child(self.column("c-mem", SortKey::Mem, "col_mem", Some(88.0), true, cx))
            .child(div().w(px(28.0)).flex_none());
        div()
            .flex_1()
            .min_h_0()
            .p(px(14.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .rounded(px(style::RADIUS_PANEL))
            .bg(style::tile())
            .child(head)
            .child(columns)
            .child(if count == 0 {
                div().flex_1().flex().items_center().justify_center().child(label(t("no_match"), style::faint())).into_any_element()
            } else {
                div().id("procs").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().children(rows).into_any_element()
            })
    }

    fn render_status(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let base = div().h(px(STATUS_H)).flex_none().px(px(PAD + 4.0)).flex().items_center().gap(px(12.0)).border_t_1().border_color(style::edge());
        if let Kill::Asking { pid, name, force } = &self.kill {
            let action = |id: &'static str, ic: Icon, text: &'static str, ink: Rgba| {
                div()
                    .id(id)
                    .h(px(22.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .rounded(px(6.0))
                    .bg(style::key())
                    .cursor_pointer()
                    .hover(|s| s.bg(style::key_hover()))
                    .child(icon(ic, 12.0, ink))
                    .child(label(t(text), ink))
            };
            return base
                .child(icon(Icon::Alert, 14.0, style::red())) // red: NEEDS-YOU (a confirm)
                .child(label(format!("{} {name} ({pid})?", t(if *force { "ask_force" } else { "ask_end" })), style::text()))
                .child(div().flex_1())
                .child(action("k-yes", Icon::Stop, if *force { "force_short" } else { "end_short" }, style::red()).on_click(cx.listener(|this, _e, _w, cx| this.confirm_end(cx)))) // red: DESTRUCTIVE
                .child(action("k-no", Icon::Close, "cancel", style::muted()).on_click(cx.listener(|this, _e, _w, cx| {
                    this.kill.cancel();
                    cx.notify();
                })))
                .into_any_element();
        }
        let status = self.status.as_ref().map(|s| {
            let ink = if s.bad { style::red() } else { style::text() }; // red: NEEDS-YOU (an operation failed)
            div().flex().items_center().gap(px(6.0)).child(icon(if s.bad { Icon::Info } else { Icon::Check }, 14.0, ink)).child(label(s.text.clone(), ink))
        });
        base.when(self.paused, |d| d.child(icon(Icon::Pause, 14.0, style::faint())).child(label(t("pause"), style::faint())))
            .child(div().flex_1())
            .children(status)
            .into_any_element()
    }
}

impl Render for Monitor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.last_drawn = Instant::now();
        div()
            .id("os-monitor")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(chrome::window_fill())
            .text_color(style::text())
            .on_key_down(cx.listener(|this, ev, window, cx| this.on_key(ev, window, cx)))
            .child(self.render_header(cx))
            .child(div().flex_1().min_h_0().p(px(PAD)).flex().flex_col().gap(px(PAD)).child(self.render_modules()).child(self.render_procs(cx)))
            .child(self.render_status(cx))
    }
}

fn main() {
    if std::env::args().any(|a| a == "--help" || a == "-h") {
        println!("usage: os-monitor [--class NAME]\n  The system monitor. --class sets the Wayland app id (default os-monitor).");
        return;
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let args: Vec<String> = std::env::args().collect();
    let app_id = args.iter().position(|a| a == "--class").and_then(|i| args.get(i + 1)).cloned().unwrap_or_else(|| "os-monitor".into());
    gpui_platform::application().run(move |cx: &mut App| {
        os_ui::look::watch(cx);
        os_ui::input::bind_keys(cx);
        let bounds = Bounds::centered(None, gpui::size(px(1180.0), px(800.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions { title: Some("System".into()), ..Default::default() }),
            app_id: Some(app_id.clone()),
            window_background: gpui::WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            let view = cx.new(|cx| Monitor::new(Root::system(), window, cx));
            view.update(cx, |m, cx| m.start(cx));
            window.focus(&view.read(cx).focus.clone(), cx);
            view
        })
        .expect("could not open the monitor window");
        cx.on_window_closed(|cx, _| cx.quit()).detach();
    });
}
