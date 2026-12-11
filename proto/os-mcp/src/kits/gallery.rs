//! The catalog's widgets: kits the user adds from the shell's tile catalog (catalog.rs lists them with
//! their names, categories, sizes and preview data). They expand locally like every kit, so adding one
//! costs no model call, and the agent can ask for them too (`tile_kit {kit: "moon"}`): every param is
//! optional.
//!
//! A widget is a small instrument in the Paper Instrument language: one hero (a dot-matrix number, a
//! ring, a dot grid), a label in mono, ink only and at most one red datum. Live values come from a
//! source (a command for local facts, a url for the web); the words the OS writes follow the UI language
//! (`cx.t(en, tr)`).
use super::{col, el, int_or_float, num_text, p, row, zone_ok, Cx, Kit, P};
use serde_json::{json, Value};

const SPANS: &[&str] = &["day", "week", "month", "year"];
const METRICS: &[&str] = &["cpu", "memory", "disk", "battery", "temp"];
const DIRS: &[&str] = &["Downloads", "Documents", "Pictures", "Desktop", "Music"];
const CHANCES: &[&str] = &["dice", "coin", "decide"];
const SKIES: &[&str] = &["temperature", "wind", "sun", "uv", "rain"];
const FITS: &[&str] = &["cover", "contain"];
const TONES: &[&str] = &["color", "mono"];

pub const KITS: &[Kit] = &[
    Kit { id: "today", about: "big date and the calendar events and reminders ahead; count of them shown", params: &[p("count", P::Num)], sizes: &["2x2", "4x2", "2x1"], build: today },
    Kit { id: "progress", about: "share of the day|week|month|year gone, as a dot grid", params: &[p("span", P::Choice(SPANS))], sizes: &["2x1", "2x2"], build: progress },
    Kit { id: "moon", about: "the moon's phase in dots", params: &[], sizes: &["2x2", "2x1"], build: moon },
    Kit { id: "ring", about: "cpu|memory|disk|battery as a ring of dots", params: &[p("metric", P::Choice(METRICS))], sizes: &["2x1", "1x1", "2x2"], build: ring },
    Kit { id: "volume", about: "output volume as a dot column, with keys", params: &[], sizes: &["2x1", "1x1", "2x2"], build: volume },
    Kit { id: "launch", about: "icon keys that open apps and folders", params: &[], sizes: &["2x1"], build: launch },
    Kit { id: "until", about: "days and hours to a moment (to, label, from: when the wait began)", params: &[p("to", P::Text), p("label", P::Text), p("from", P::Text)], sizes: &["2x2", "2x1", "1x1"], build: until },
    Kit { id: "zones", about: "the time in one or two places", params: &[p("zones", P::List), p("labels", P::List)], sizes: &["2x1", "1x1"], build: zones },
    Kit { id: "uptime", about: "how long the machine has been up", params: &[], sizes: &["2x1", "1x1", "2x2"], build: uptime },
    Kit { id: "network", about: "download and upload speed", params: &[], sizes: &["2x1", "1x1", "2x2"], build: network },
    Kit { id: "processes", about: "the busiest processes right now", params: &[p("count", P::Num)], sizes: &["2x2", "2x1"], build: processes },
    Kit { id: "brightness", about: "screen brightness with icon keys", params: &[], sizes: &["2x1"], build: brightness },
    Kit { id: "mic", about: "microphone level and mute key", params: &[], sizes: &["2x1"], build: mic },
    Kit { id: "folder", about: "files in Downloads|Documents|Pictures|Desktop|Music", params: &[p("dir", P::Choice(DIRS))], sizes: &["2x1", "2x2"], build: folder },
    Kit { id: "chance", about: "roll dice|flip a coin|ask a yes or no", params: &[p("kind", P::Choice(CHANCES))], sizes: &["1x1", "2x1", "1x2", "2x2"], build: chance },
    Kit { id: "since", about: "days since something, one key resets", params: &[p("label", P::Text)], sizes: &["2x1", "2x2"], build: since },
    Kit { id: "dateinfo", about: "week number and day of the year", params: &[], sizes: &["2x1", "1x1"], build: dateinfo },
    Kit { id: "month", about: "this month on a calendar with the events and reminders ahead", params: &[], sizes: &["2x2", "2x1", "3x2"], build: month },
    Kit { id: "tick", about: "a titled list of things to tick", params: &[p("title", P::Text), p("items", P::List)], sizes: &["2x2", "2x1"], build: tick },
    Kit { id: "sky", about: "temperature|wind|sun|uv from Open-Meteo", params: &[p("what", P::Choice(SKIES)), p("lat", P::Num), p("lon", P::Num)], sizes: &["2x1", "1x1", "2x2"], build: sky },
    Kit { id: "diskuse", about: "the root disk's use as dots and its biggest recent growth", params: &[], sizes: &["2x1", "1x1", "2x2"], build: diskuse },
    Kit { id: "load", about: "load average and the load per core", params: &[], sizes: &["2x1", "1x1", "2x2"], build: load },
    Kit { id: "sites", about: "icon keys that open [{label,url,icon}]", params: &[p("links", P::Links)], sizes: &["2x1"], build: sites },
    Kit { id: "tally", about: "a count with icon keys; goal, step, start", params: &[p("label", P::Text), p("step", P::Num), p("start", P::Num), p("goal", P::Num)], sizes: &["2x1", "2x2"], build: tally },
    Kit { id: "brew", about: "a countdown with a play key; label, minutes", params: &[p("label", P::Text), p("minutes", P::Num)], sizes: &["2x1"], build: brew },
    Kit {
        id: "photos",
        about: "a random picture from the picture folder (or dir under ~), a new one every minutes",
        params: &[p("dir", P::Text), p("minutes", P::Num), p("fit", P::Choice(FITS)), p("tone", P::Choice(TONES))],
        sizes: PHOTO_SIZES,
        build: photos,
    },
    Kit { id: "picture", about: "one picture the user picks (file under ~/Pictures or ~/Documents)", params: &[p("file", P::Text), p("fit", P::Choice(FITS)), p("tone", P::Choice(TONES))], sizes: PHOTO_SIZES, build: picture },
    Kit { id: "welcome", about: "hello and the first steps on this OS (Home's starter note)", params: &[], sizes: &["3x2"], build: welcome },
    Kit { id: "guide", about: "the dot mark; a click opens the offline guide", params: &[], sizes: &["2x1"], build: guide },
];

// ---------------------------------------------------------------------------------------------
// Welcome and guide: Home's starter on a fresh install (work.toml `[[tiles.seed]]`, placed once after
// setup, in its language). The note says hello and the first steps, the keys as binds.lua has them; the
// dot mark under it opens the offline guide (image/rootfs/usr/share/os/guide).
// ---------------------------------------------------------------------------------------------

/// The OS's mark, a solid round dot (image/rootfs/usr/share/os/images).
pub(crate) const DOT_IMAGE: &str = "/usr/share/os/images/dot.png";
/// The offline guide (os-genui action.rs `GUIDE`: the one local page xdg-open may open).
pub(crate) const GUIDE_URL: &str = "file:///usr/share/os/guide/index.html";

const WELCOME_EN: &str = "Hello. Say what you need and the desktop builds it.";
const WELCOME_TR: &str = "Merhaba. Ne istediğini söyle, masaüstü kursun.";

/// The first steps: (what, English; what, Turkish; how, English; how, Turkish).
const FIRST_STEPS: &[(&str, &str, &str, &str)] = &[
    ("Ask", "Sor", "The orb in the dock, or Super+A then Esc", "Dock'taki küre ya da Super+A, sonra Esc"),
    ("New workspace", "Yeni çalışma alanı", "Alt+W, then + and one sentence", "Alt+W, sonra + ve tek cümle"),
    ("Windows", "Pencereler", "Alt+Tab", "Alt+Tab"),
    ("Every key", "Tüm tuşlar", "Super+/", "Super+/"),
    ("Settings", "Ayarlar", "Super+,", "Super+,"),
    ("Stuck", "Takıldın mı", "Click the dot for the guide", "Rehber için noktaya tıkla"),
    ("This note", "Bu not", "Right-click > Move to attic", "Sağ tık > Çatıya taşı"),
];

fn welcome(cx: &Cx) -> Result<Value, String> {
    let steps: Vec<Value> = FIRST_STEPS.iter().map(|(k, ktr, v, vtr)| json!({ "key": cx.t(k, ktr), "value": cx.t(v, vtr) })).collect();
    let spec = col(vec![
        el("Text", json!({ "key": "hello", "size": "lg", "text": cx.t(WELCOME_EN, WELCOME_TR) })),
        el("KeyValue", json!({ "key": "steps", "items": steps, "align": "start" })),
    ]);
    Ok(json!({ "title": cx.t("Welcome", "Hoş geldin"), "spec": spec }))
}

fn guide(cx: &Cx) -> Result<Value, String> {
    let dot = el("Image", json!({ "key": "dot", "src": DOT_IMAGE, "fit": "contain", "run": ["xdg-open", GUIDE_URL], "label": cx.t("Open the guide", "Rehberi aç") }));
    Ok(json!({ "title": cx.t("Guide", "Rehber"), "spec": dot }))
}

/// The widgets whose source is a shell command (composing a workspace allows url sources only).
pub const COMMAND_KITS: &[&str] = &["progress", "moon", "ring", "volume", "zones", "uptime", "network", "processes", "brightness", "mic", "folder", "dateinfo", "load", "photos", "diskuse"];

/// One line for tile_kit's description: the widgets with their params.
pub fn line() -> String {
    let kits: Vec<String> = KITS
        .iter()
        .chain(super::github::KITS)
        .chain(super::agents::KITS)
        .chain(super::library::KITS)
        .map(|k| {
            let ps: Vec<&str> = k.params.iter().map(|p| p.name).collect();
            if ps.is_empty() {
                k.id.to_string()
            } else {
                format!("{}{{{}}}", k.id, ps.join(","))
            }
        })
        .collect();
    format!("catalog widgets (every param optional): {}", kits.join(", "))
}

// ---------------------------------------------------------------------------------------------
// Today: the date as the hero, what is ahead under it: the user's calendar events (os-calendar, the synced
// accounts and the read-only calendars) and the reminders `remind` sets.
// ---------------------------------------------------------------------------------------------

/// The events and reminders of the next two weeks (os-shell datasrc.rs reads it with os-calendar).
pub(crate) fn upcoming() -> serde_json::Value {
    json!({ "calendar": "upcoming", "days": crate::probe::CALENDAR_DAYS, "every": 30, "bloom": true })
}

fn today(cx: &Cx) -> Result<Value, String> {
    let date = if cx.rows() == 1 {
        el("Metric", json!({ "key": "date", "value": "{{clock|date}}", "label": "{{clock|day}}" }))
    } else {
        el("Display", json!({ "key": "date", "value": "{{clock|date}}", "label": "{{clock|day}}" }))
    };
    let most = if cx.rows() == 1 { 1 } else if cx.wide() { 6 } else { 3 };
    let rows = cx.num("count").map_or(most, |n| n.round().clamp(1.0, most as f64) as usize);
    let agenda = el("Agenda", json!({ "key": "next", "items": format!("{{{{items|take:{rows}}}}}"), "when": "len(data.items) > 0" }));
    let none = el("Text", json!({ "key": "none", "text": cx.t("Nothing coming up", "Yaklaşan bir şey yok"), "tone": "muted", "when": "len(data.items) == 0" }));
    let spec = if cx.rows() == 1 {
        // The strip: the date and the next reminder (a List keeps its own empty line).
        let next = el("List", json!({ "key": "next", "icon": "bell", "items": "{{items|take:1|pluck:text}}", "empty": cx.t("Nothing coming up", "Yaklaşan bir şey yok") }));
        row(vec![(5, date), (7, next)])
    } else if cx.wide() {
        row(vec![(5, date), (7, col(vec![agenda, none]))])
    } else {
        col(vec![date, agenda, none])
    };
    Ok(json!({ "title": cx.t("Today", "Bugün"), "spec": spec, "source": upcoming() }))
}

// ---------------------------------------------------------------------------------------------
// Progress: how much of the day (week, month, year) is gone: the share as the hero, one dot per slice
// with the current one lit in the datum colour (the month: its calendar, the days gone filled).
// ---------------------------------------------------------------------------------------------

/// awk over `date +'%H %M %j %Y %d %m %u'`: {pct, cells (1 = gone), now (the current cell), left, unit}.
const PROGRESS_AWK: &str = r#"{h=$1+0; mi=$2+0; doy=$3+0; y=$4+0; d=$5+0; mo=$6+0; wd=$7+0; m=h*60+mi; leap=(y%4==0&&(y%100!=0||y%400==0));
if(span=="day"){tot=1440; el=m; n=48; cur=int(m/30); left=int((1440-m)/60)}
else if(span=="week"){tot=10080; el=(wd-1)*1440+m; n=28; cur=int(el/360); left=7-wd}
else if(span=="month"){dim=(mo==2)?28+leap:((mo==4||mo==6||mo==9||mo==11)?30:31); tot=dim*1440; el=(d-1)*1440+m; n=dim; cur=d-1; left=dim-d}
else {tot=(365+leap)*1440; el=(doy-1)*1440+m; n=52; cur=int((doy-1)/7); if(cur>51)cur=51; left=365+leap-doy}
printf "{\"pct\":\"%.1f\",\"now\":%d,\"left\":%d,\"cells\":[", el*100/tot, cur, left;
for(i=0;i<n;i++) printf "%s%d", (i?",":""), (i<cur)?1:0; printf "]}"}"#;

fn progress(cx: &Cx) -> Result<Value, String> {
    let span = cx.text("span").unwrap_or_else(|| "day".into());
    let (title, left_unit, rows) = match span.as_str() {
        "week" => (cx.t("Week", "Hafta"), cx.t("days left", "gün kaldı"), 4),
        "month" => (cx.t("Month", "Ay"), cx.t("days left", "gün kaldı"), 4),
        "year" => (cx.t("Year", "Yıl"), cx.t("days left", "gün kaldı"), 4),
        _ => (cx.t("Day", "Gün"), cx.t("hours left", "saat kaldı"), 4),
    };
    let command = format!("date +'%H %M %j %Y %d %m %u' | awk -v span={span} '{PROGRESS_AWK}'");
    let share = el("Metric", json!({ "key": "pct", "label": cx.t("Gone", "Geçen"), "value": "{{pct}}", "unit": "%" }));
    if span == "month" {
        // The month as it is laid out, by weeks: the days gone filled, today ringed.
        let days: Vec<u32> = (1..=31).collect();
        let gone = el("Calendar", json!({ "key": "cells", "marked": format!("{{{{= slice({}, 0, data.now)}}}}", serde_json::to_string(&days).unwrap_or_default()) }));
        let spec = if cx.rows() == 1 {
            row(vec![(5, share), (7, gone)])
        } else {
            // The share and the days left over the month, which takes the width and the rest.
            let left = el("Metric", json!({ "key": "left", "label": left_unit, "value": "{{left}}" }));
            col(vec![row(vec![(6, share), (6, left)]), gone])
        };
        return Ok(json!({ "title": title, "spec": spec, "source": { "command": command, "every": 60 } }));
    }
    let grid = el("Heatmap", json!({ "key": "cells", "data": "{{cells}}", "rows": rows, "levels": 1, "max": 1, "highlight": "{{now}}" }));
    let spec = if cx.rows() == 1 {
        row(vec![(5, share), (7, grid)])
    } else {
        let hero = el("Display", json!({ "key": "pct", "label": cx.t("Gone, %", "Geçen, %"), "value": "{{pct}}" }));
        let left = el("KeyValue", json!({ "key": "left", "items": [{ "key": left_unit, "value": "{{left}}" }] }));
        col(vec![hero, grid, left])
    };
    Ok(json!({ "title": title, "spec": spec, "source": { "command": command, "every": 60 } }))
}

// ---------------------------------------------------------------------------------------------
// Moon: the phase drawn as a lit disc of dots, its name and how much is lit.
// ---------------------------------------------------------------------------------------------

/// awk over the unix time: the phase (0 new .. 0.5 full .. 1) from a known new moon, the lit share, the
/// phase's index (0-7) and an 11x11 disc for a Cells grid: lit cells `#`, the dark part and the corners `.`.
const MOON_AWK: &str = r##"{s=$1; syn=29.530588853; ph=((s-947182440)/86400)/syn; ph=ph-int(ph); lit=(1-cos(2*3.14159265*ph))/2;
i=int(ph*8+0.5)%8; printf "{\"lit\":%d,\"phase\":%d,\"age\":%d,\"disc\":[", lit*100+0.5, i, ph*syn;
r=5.2; for(y=0;y<11;y++){ printf "%s\"", (y?",":""); for(x=0;x<11;x++){ dx=x-5; dy=y-5; on=0;
if(dx*dx+dy*dy<=r*r){ w=sqrt(r*r-dy*dy); t=w*cos(2*3.14159265*ph); if(ph<0.5){on=(dx>=t)}else{on=(dx<=-t)} }
printf "%s", (on?"#":".") } printf "\"" } printf "]}"}"##;

fn moon(cx: &Cx) -> Result<Value, String> {
    let names: [&str; 8] = if cx.tr {
        ["Yeni ay", "Büyüyen hilal", "İlk dördün", "Büyüyen ay", "Dolunay", "Küçülen ay", "Son dördün", "Küçülen hilal"]
    } else {
        ["New moon", "Waxing crescent", "First quarter", "Waxing gibbous", "Full moon", "Waning gibbous", "Last quarter", "Waning crescent"]
    };
    // The name of the phase index: a chain of conditions (the expressions have no lists).
    let mut name = format!("'{}'", names[7]);
    for i in (0..7).rev() {
        name = format!("data.phase == {i} ? '{}' : {name}", names[i]);
    }
    let disc = el("Cells", json!({ "key": "disc", "cells": "{{disc}}" }));
    let phase = format!("{{{{= {name}}}}}");
    let spec = if cx.rows() == 1 {
        let lit = el("Display", json!({ "key": "lit", "label": format!("{{{{= {name} + ', %'}}}}"), "value": "{{lit}}" }));
        row(vec![(4, disc), (8, lit)])
    } else {
        let lit = el("Metric", json!({ "key": "lit", "label": phase, "value": "{{lit}}", "unit": cx.t("% lit", "% aydınlık") }));
        col(vec![disc, lit])
    };
    let command = format!("date +%s | awk '{MOON_AWK}'");
    Ok(json!({ "title": cx.t("Moon", "Ay"), "spec": spec, "source": { "command": command, "every": 3600 } }))
}

// ---------------------------------------------------------------------------------------------
// Ring: one machine reading as a ring of dots; the CPU keeps a minute of history for a tall tile.
// ---------------------------------------------------------------------------------------------

/// {v, status, left}: the first battery's charge, its status as the kernel names it and the time left.
const BATTERY_CMD: &str = r#"b=$(ls -d /sys/class/power_supply/BAT* 2>/dev/null | head -n 1); if [ -n "$b" ]; then n=$(cat "$b/energy_now" "$b/charge_now" 2>/dev/null | head -n 1); f=$(cat "$b/energy_full" "$b/charge_full" 2>/dev/null | head -n 1); p=$(cat "$b/power_now" "$b/current_now" 2>/dev/null | head -n 1); awk -v v="$(cat "$b/capacity")" -v s="$(cat "$b/status")" -v n="${n:-0}" -v f="${f:-0}" -v p="${p:-0}" 'BEGIN{h=-1; if(p>0&&s=="Discharging")h=n/p; if(p>0&&s=="Charging")h=(f-n)/p; l=""; if(h>=0&&h<100)l=sprintf("%d:%02d",int(h),int(h*60)%60); printf "{\"v\":%d,\"status\":\"%s\",\"left\":\"%s\"}", v, s, l}'; else printf '{"v":null,"status":"none","left":""}'; fi"#;

fn ring_command(metric: &str) -> String {
    match metric {
        "memory" => r#"free -m | awk '/^Mem:/{printf "{\"v\":%.0f,\"used\":\"%.1f\",\"free\":\"%.1f\"}", $3/$2*100, $3/1024, $7/1024}'"#.to_string(),
        "disk" => r#"df -P -k / | awk 'NR==2{printf "{\"v\":%d,\"used\":\"%.0f\",\"free\":\"%.0f\"}", $5+0, $3/1048576, $4/1048576}'"#.to_string(),
        "temp" => r#"cat /sys/class/thermal/thermal_zone*/temp 2>/dev/null | awk 'BEGIN{m=-1} {if($1>m)m=$1} END{if(m<0) printf "{\"v\":null}"; else printf "{\"v\":%d}", m/1000}'"#.to_string(),
        // `left`: H:MM to empty (discharging) or to full (charging) at the present draw, "" when the
        // battery reports no draw (full, plugged in, or no power reading).
        "battery" => BATTERY_CMD.to_string(),
        _ => r#"c=$(top -bn1 | awk '/^%Cpu/{printf "%.0f", 100-$8; exit}'); h=${XDG_RUNTIME_DIR:-/tmp}/os-ring-cpu; echo "$c" >> "$h"; tail -n 40 "$h" > "$h.new" && mv "$h.new" "$h"; printf '{"v":%s,"history":[%s]}' "$c" "$(paste -sd, "$h")""#.to_string(),
    }
}

fn ring(cx: &Cx) -> Result<Value, String> {
    let metric = cx.text("metric").unwrap_or_else(|| "cpu".into());
    let (title, label) = match metric.as_str() {
        "memory" => (cx.t("Memory", "Bellek"), cx.t("In use", "Kullanımda")),
        "disk" => (cx.t("Disk", "Disk"), cx.t("Full", "Dolu")),
        "battery" => (cx.t("Battery", "Pil"), cx.t("Charge", "Şarj")),
        "temp" => (cx.t("Temperature", "Sıcaklık"), cx.t("Hottest sensor", "En sıcak sensör")),
        _ => (cx.t("CPU", "İşlemci"), cx.t("Load", "Yük")),
    };
    let mut ring = json!({ "key": "ring", "label": label, "value": "{{v}}", "unit": if metric == "temp" { "°C" } else { "%" } });
    if metric == "temp" {
        ring["warn"] = json!(85);
    } else if metric == "battery" {
        // A machine without a battery says so where the label is, with no value.
        ring["label"] = json!(format!("{{{{= data.status == 'none' ? '{}' : '{label}'}}}}", cx.t("No battery", "Pil yok")));
        ring["value"] = json!("{{= data.v == null ? '' : data.v}}");
    } else {
        ring["warn"] = json!(90);
    }
    if cx.size == "1x1" {
        // One glance: the number alone, its unit in the label.
        let mut hero = json!({ "key": "ring", "label": ring["label"], "value": ring["value"] });
        if metric != "battery" && metric != "temp" {
            hero["label"] = json!(format!("{label}, %"));
        }
        let every = if metric == "cpu" { 5 } else { 60 };
        let spec = if metric == "temp" { el("Display", reading("temp", "thermometer", label, cx.t("No temperature sensor", "Sıcaklık sensörü yok"), None)) } else { el("Display", hero) };
        return Ok(json!({ "title": title, "spec": spec, "source": { "command": ring_command(&metric), "every": every } }));
    }
    if cx.rows() == 1 && metric == "battery" {
        // A strip: the charge, and beside it where the power comes from and how long it lasts (or
        // how long until full), as the Memory and Disk strips set their sizes beside the ring.
        let status = format!(
            "{{{{= data.status == 'Charging' ? '{}' : data.status == 'Full' ? '{}' : data.status == 'Discharging' ? '{}' : '{}'}}}}",
            cx.t("Charging", "Şarj oluyor"),
            cx.t("Full", "Dolu"),
            cx.t("On battery", "Pilde"),
            cx.t("Plugged in", "Prizde")
        );
        let left_key = format!("{{{{= data.status == 'Charging' ? '{}' : '{}'}}}}", cx.t("Until full", "Dolmasına"), cx.t("Time left", "Kalan süre"));
        let left = format!("{{{{= data.left || (data.status == 'Charging' || data.status == 'Discharging' ? '…' : '{}')}}}}", cx.t("On power", "Prizde"));
        let state = el("KeyValue", json!({ "key": "power", "when": "data.v != null", "items": [{ "key": cx.t("Power", "Güç"), "value": status }, { "key": left_key, "value": left }] }));
        let charge = el("Metric", reading("ring", "battery", label, cx.t("No battery", "Pil yok"), Some("%")));
        return Ok(json!({ "title": title, "spec": row(vec![(5, charge), (7, state)]), "source": { "command": ring_command(&metric), "every": 60 } }));
    }
    if cx.rows() == 1 && matches!(metric.as_str(), "cpu" | "memory" | "disk") {
        // A strip: the ring and, beside it, what the tall tile shows under it (the last minutes, or
        // used and free), so the width is not left empty.
        let beside = if metric == "cpu" {
            el("Sparkline", json!({ "key": "history", "data": "{{history}}", "kind": "bar", "label": cx.t("Last minutes", "Son dakikalar"), "height": 64, "when": "len(data.history) > 2" }))
        } else {
            let (used, free) = if metric == "memory" { (cx.t("Used", "Kullanılan"), cx.t("Available", "Kullanılabilir")) } else { (cx.t("Used", "Kullanılan"), cx.t("Free", "Boş")) };
            el("KeyValue", json!({ "key": "sizes", "items": [{ "key": used, "value": "{{used}} GB" }, { "key": free, "value": "{{free}} GB" }] }))
        };
        let every = if metric == "cpu" { 5 } else { 60 };
        return Ok(json!({ "title": title, "spec": row(vec![(5, el("Ring", ring)), (7, beside)]), "source": { "command": ring_command(&metric), "every": every } }));
    }
    let mut kids = vec![el("Ring", ring)];
    if cx.rows() > 1 && metric == "cpu" {
        // The last minutes as bars under the ring, taking the height the ring leaves (a chart needs
        // three readings: before them the ring has the tile).
        kids.push(el("Chart", json!({ "key": "history", "data": "{{history}}", "kind": "bar", "label": cx.t("Last minutes", "Son dakikalar"), "unit": "%", "min": 0, "max": 100, "when": "len(data.history) > 2" })));
    }
    if cx.rows() > 1 && (metric == "memory" || metric == "disk") {
        let (used, free) = if metric == "memory" { (cx.t("Used", "Kullanılan"), cx.t("Available", "Kullanılabilir")) } else { (cx.t("Used", "Kullanılan"), cx.t("Free", "Boş")) };
        kids.push(el("KeyValue", json!({ "key": "sizes", "items": [{ "key": used, "value": "{{used}} GB" }, { "key": free, "value": "{{free}} GB" }] })));
    }
    let spec = if metric == "temp" {
        el("Metric", reading("temp", "thermometer", label, cx.t("No temperature sensor", "Sıcaklık sensörü yok"), Some("°C")))
    } else if metric == "battery" {
        // A reading like the temperature's: a ring with no battery would be an empty circle.
        el("Metric", reading("ring", "battery", label, cx.t("No battery", "Pil yok"), Some("%")))
    } else if kids.len() == 1 {
        kids.remove(0)
    } else {
        col(kids)
    };
    let every = if metric == "cpu" { 5 } else { 60 };
    Ok(json!({ "title": title, "spec": spec, "source": { "command": ring_command(&metric), "every": every } }))
}

// ---------------------------------------------------------------------------------------------
// Volume: the output volume as a number and a column of ten dots; the tall tile adds icon keys.
// ---------------------------------------------------------------------------------------------

/// {v, muted, bar}: the bar is twenty columns of two dots (column by column), lit up to the volume.
/// With no output wpctl prints an error (on stdout, exit 0): that reads as 0, not as a broken tile.
const VOLUME_CMD: &str = r#"wpctl get-volume @DEFAULT_AUDIO_SINK@ 2>/dev/null | awk '$1=="Volume:"{v=int($2*100+0.5); m=($3=="[MUTED]")?"true":"false"} END{printf "{\"v\":%d,\"muted\":%s,\"bar\":[", v, (m==""?"false":m); for(c=0;c<20;c++){ on=(v>c*5)?1:0; printf "%s%d,%d", (c?",":""), on, on } printf "]}"}'"#;

fn volume(cx: &Cx) -> Result<Value, String> {
    let sink = "@DEFAULT_AUDIO_SINK@";
    let muted = cx.t("Muted", "Sessiz");
    let meter = el("Heatmap", json!({ "key": "meter", "data": "{{bar}}", "rows": 2, "levels": 1, "max": 1 }));
    let spec = match (cx.size.as_str(), cx.rows()) {
        // One glance: the level alone.
        ("1x1", _) => el("Display", json!({ "key": "level", "label": format!("{{{{= data.muted ? '{muted}' : '{}'}}}}", cx.t("Volume, %", "Ses, %")), "value": "{{v}}" })),
        // The level and a meter across the width.
        (_, 1) => row(vec![(4, el("Metric", json!({ "key": "level", "label": format!("{{{{= data.muted ? '{muted}' : '{}'}}}}", cx.t("Output", "Çıkış")), "value": "{{v}}", "unit": "%" }))), (8, meter)]),
        // The level, the meter and the keys.
        _ => {
            let hero = el("Display", json!({ "key": "level", "label": format!("{{{{= data.muted ? '{muted}' : '{}'}}}}", cx.t("Output, %", "Çıkış, %")), "value": "{{v}}" }));
            let key = |icon: &str, label: &str, run: Value| json!({ "icon": icon, "label": label, "run": run });
            let keys = el("Keypad", json!({ "key": "keys", "columns": 3, "keys": [
                key("volume-1", cx.t("Quieter", "Kıs"), json!(["wpctl", "set-volume", sink, "5%-"])),
                key("volume-x", cx.t("Mute or unmute", "Sustur ya da aç"), json!(["wpctl", "set-mute", sink, "toggle"])),
                key("volume-2", cx.t("Louder", "Yükselt"), json!(["wpctl", "set-volume", "-l", "1", sink, "5%+"])),
            ] }));
            col(vec![hero, meter, keys])
        }
    };
    Ok(json!({ "title": cx.t("Volume", "Ses"), "spec": spec, "source": { "command": VOLUME_CMD, "every": 5 } }))
}

// ---------------------------------------------------------------------------------------------
// Launch: icon keys for the OS's own apps (the icons say what they open; the words are their labels).
// ---------------------------------------------------------------------------------------------

fn launch(cx: &Cx) -> Result<Value, String> {
    let key = |icon: &str, label: &str, act: Value| {
        let mut k = json!({ "icon": icon, "label": label });
        if let (Some(k), Some(a)) = (k.as_object_mut(), act.as_object()) {
            k.extend(a.clone());
        }
        k
    };
    let keys = vec![
        key("terminal", cx.t("Terminal", "Terminal"), json!({ "run": ["os-term"] })),
        key("folder", cx.t("Files", "Dosyalar"), json!({ "run": ["os-files"] })),
        key("file-text", cx.t("Documents", "Belgeler"), json!({ "run": ["os-files", "~/Documents"] })),
        key("download", cx.t("Downloads", "İndirilenler"), json!({ "run": ["os-files", "~/Downloads"] })),
        key("link", cx.t("Browser", "Tarayıcı"), json!({ "do": [{ "launch": "firefox" }] })),
        key("music", cx.t("Music", "Müzik"), json!({ "run": ["os-files", "~/Music"] })),
        key("bot", cx.t("Agents", "Ajanlar"), json!({ "run": ["os-agents"] })),
        key("settings", cx.t("Settings", "Ayarlar"), json!({ "run": ["os-settings"] })),
    ];
    Ok(json!({ "title": cx.t("Launch", "Başlat"), "spec": el("Keypad", json!({ "key": "apps", "columns": 4, "keys": keys })) }))
}

// ---------------------------------------------------------------------------------------------
// Notepad: the tile is a page. It shows the note as Markdown and is written in place: a click opens it
// on its source, what is typed is kept as it is typed (os-genui note.rs, the shell's autosave), Escape
// or a click elsewhere leaves it. It scrolls inside, at every size from a strip to a tall page. It is
// the `notes` kit without a file (kits.rs); the catalog's sticky and quick notes are it, and the kit
// names `sticky` and `notepad` still find it.
// ---------------------------------------------------------------------------------------------

/// The notepad's sizes: a strip, the default page, then taller and wider pages.
pub(crate) const NOTEPAD_SIZES: &[&str] = &["2x2", "2x1", "2x3", "3x2", "3x3", "4x2", "4x3"];

pub(crate) fn notepad(cx: &Cx) -> Result<Value, String> {
    let note = cx.text("note").unwrap_or_default();
    let placeholder = cx.text_or("placeholder", "Write here: # heading, - [ ] task", "Buraya yaz: # başlık, - [ ] görev");
    let page = el("Input", json!({ "key": "note", "multiline": true, "markdown": true, "page": true, "autosave": true, "placeholder": placeholder }));
    Ok(json!({ "title": cx.t("Notes", "Notlar"), "spec": page, "state": { "note": note }, "acts": notepad_acts(), "user_text": ["note"] }))
}

/// tile_act on a notepad: write it over, add a line, tick a task.
pub(crate) fn notepad_acts() -> Value {
    json!({
        "set": { "about": "write the whole note over the old one", "text": "note", "op": "set" },
        "add": { "about": "add a line at the end of the note", "text": "note", "op": "add" },
        "tick": { "about": "tick or untick a - [ ] task line of the note", "text": "note", "op": "tick" }
    })
}

/// A countdown to a moment: the title says what it is, so the face carries the time left (beside it in
/// a strip the moment, the sentence and the wait gone since `from`; the month it falls in when the tile
/// is tall). The new year's wait is the year itself.
fn until(cx: &Cx) -> Result<Value, String> {
    use chrono::Datelike;
    let year = chrono::Local::now().year();
    let (to, from) = match cx.text("to") {
        Some(to) => (to, super::wait_from(cx)),
        None => (format!("{}-01-01T00:00", year + 1), cx.text("from").unwrap_or_else(|| format!("{year}-01-01T00:00"))),
    };
    let label = cx.text_or("label", "New year", "Yeni yıl");
    Ok(json!({ "title": label, "recipe": "countdown", "fields": { "to": to, "from": from } }))
}

// ---------------------------------------------------------------------------------------------
// Zones: the time in one or two places, one number each (the day under the hour is the unit).
// ---------------------------------------------------------------------------------------------

fn zones(cx: &Cx) -> Result<Value, String> {
    let n = if cx.size == "1x1" { 1 } else { 2 };
    let mut zones: Vec<String> = cx.words("zones").into_iter().take(n).collect();
    if zones.is_empty() {
        zones = vec!["Europe/London".into(), "Asia/Tokyo".into()];
        zones.truncate(n);
    }
    if zones.len() != n {
        return Err(format!("kit zones: {n} IANA zone(s) at {}, e.g. [\"Europe/London\", \"Asia/Tokyo\"]", cx.size));
    }
    if let Some(bad) = zones.iter().find(|z| !zone_ok(z)) {
        return Err(format!("kit zones: \"{bad}\" is not an IANA zone name (Europe/London)"));
    }
    let labels = cx.words("labels");
    let fmt: Vec<String> = (0..n).map(|i| format!("\\\"t{i}\\\":\\\"%s\\\",\\\"d{i}\\\":\\\"%s\\\"")).collect();
    let vals: Vec<String> = zones.iter().map(|z| format!("\"$(TZ={z} date +%H:%M)\" \"$(TZ={z} date +%a)\"")).collect();
    let command = format!("printf \"{{{}}}\" {}", fmt.join(","), vals.join(" "));
    let place = |i: usize| labels.get(i).cloned().unwrap_or_else(|| zones[i].rsplit('/').next().unwrap_or("").replace('_', " "));
    let spec = if n == 1 {
        el("Display", json!({ "key": "z0", "label": place(0), "value": "{{t0}}" }))
    } else {
        row((0..n).map(|i| (6, el("Metric", json!({ "key": format!("z{i}"), "label": place(i), "value": format!("{{{{t{i}}}}}"), "unit": format!("{{{{d{i}}}}}") })))).collect())
    };
    Ok(json!({ "title": cx.t("Clock", "Saat"), "spec": spec, "source": { "command": command, "every": 30 } }))
}

// ---------------------------------------------------------------------------------------------
// Small helpers for the kits below.
// ---------------------------------------------------------------------------------------------

/// A Keypad key that runs an allowed command: an icon, the label as its tooltip.
fn run_key(icon: &str, label: &str, run: Value) -> Value {
    json!({ "icon": icon, "label": label, "run": run })
}

/// One icon key beside a value: a Keypad key in a tall tile (a centred square), a Button in a one-row
/// tile (a Keypad costs three lines of density there). `act` is `{"run": [..]}` or `{"do": {..}}`.
fn one_key(cx: &Cx, icon: &str, label: &str, act: Value) -> Value {
    let mut key = json!({ "icon": icon, "label": label });
    if let (Some(k), Some(a)) = (key.as_object_mut(), act.as_object()) {
        k.extend(a.clone());
    }
    if cx.rows() > 1 {
        el("Keypad", json!({ "key": "key", "columns": 1, "keys": [key] }))
    } else {
        el("Button", key)
    }
}

/// A reading that says so when the device is missing: one honest line (label and icon stay, no value, no unit).
fn reading(key: &str, icon: &str, label: &str, missing: &str, value_unit: Option<&str>) -> Value {
    let mut props = json!({ "key": key, "icon": icon, "label": format!("{{{{= data.v == null ? '{missing}' : '{label}'}}}}"),
        "value": "{{= data.v == null ? '' : data.v}}" });
    if let Some(u) = value_unit {
        props["unit"] = json!(format!("{{{{= data.v == null ? '' : '{u}'}}}}"));
    }
    props
}

/// A Keypad of icon keys, one column each.
fn keypad(key: &str, keys: Vec<Value>) -> Value {
    let columns = keys.len();
    el("Keypad", json!({ "key": key, "columns": columns, "keys": keys }))
}

// ---------------------------------------------------------------------------------------------
// Uptime: how long the machine has been on, from /proc/uptime.
// ---------------------------------------------------------------------------------------------

const UPTIME_CMD: &str = r#"s=$(awk '{print int($1)}' /proc/uptime); b=$(date -d "@$(( $(date +%s) - s ))" '+%a %H:%M'); awk -v s="$s" -v b="$b" 'BEGIN{printf "{\"d\":%d,\"hm\":\"%d:%02d\",\"rest\":\"%02d:%02d\",\"since\":\"%s\"}", s/86400, s/3600, (s%3600)/60, (s%86400)/3600, (s%3600)/60, b}'"#;

fn uptime(cx: &Cx) -> Result<Value, String> {
    let spec = match (cx.size.as_str(), cx.rows()) {
        ("1x1", _) => el("Display", json!({ "key": "up", "label": cx.t("Up, h:mm", "Açık, sa:dk"), "value": "{{hm}}" })),
        (_, 1) => row(vec![
            (5, el("Metric", json!({ "key": "days", "label": cx.t("Days up", "Açık gün"), "value": "{{d}}" }))),
            (7, el("Metric", json!({ "key": "rest", "label": cx.t("Hours and minutes", "Saat ve dakika"), "value": "{{rest}}" }))),
        ]),
        _ => col(vec![
            el("Display", json!({ "key": "up", "label": cx.t("Up, h:mm", "Açık, sa:dk"), "value": "{{hm}}" })),
            el("KeyValue", json!({ "key": "boot", "items": [{ "key": cx.t("Since", "Açıldı"), "value": "{{since}}" }, { "key": cx.t("Days", "Gün"), "value": "{{d}}" }] })),
        ]),
    };
    Ok(json!({ "title": cx.t("Uptime", "Açık kalma"), "spec": spec, "source": { "command": UPTIME_CMD, "every": 60 } }))
}

// ---------------------------------------------------------------------------------------------
// Network: bytes through every interface but loopback, as KB/s between two reads (the last read and
// a short history are kept in the runtime dir, like the CPU ring's).
// ---------------------------------------------------------------------------------------------

const NETWORK_CMD: &str = r#"d=${XDG_RUNTIME_DIR:-/tmp}; n=$(date +%s); c=$(awk 'NR>2{sub(":"," ");if($1!="lo"){r+=$2;t+=$10}}END{printf "%.0f %.0f",r,t}' /proc/net/dev); p=$(cat "$d/os-net" 2>/dev/null); echo "$n $c" > "$d/os-net"; r=$(echo "$p $n $c" | awk 'NF==6{dt=$4-$1; if(dt<1)dt=1; a=($5-$2)/dt/1024; b=($6-$3)/dt/1024; if(a<0)a=0; if(b<0)b=0; printf "%.0f %.0f",a,b; exit} {print "0 0"}'); set -- $r; echo "$1" >> "$d/os-net-hist"; tail -n 30 "$d/os-net-hist" > "$d/os-net-hist.new" && mv "$d/os-net-hist.new" "$d/os-net-hist"; printf '{"down":%s,"up":%s,"history":[%s]}' "$1" "$2" "$(paste -sd, "$d/os-net-hist")""#;

fn network(cx: &Cx) -> Result<Value, String> {
    let down = |k: &str| el("Metric", json!({ "key": k, "label": cx.t("Down", "İndirme"), "value": "{{down}}", "unit": "KB/s" }));
    let up = |k: &str| el("Metric", json!({ "key": k, "label": cx.t("Up", "Yükleme"), "value": "{{up}}", "unit": "KB/s" }));
    let spec = match (cx.size.as_str(), cx.rows()) {
        ("1x1", _) => el("Display", json!({ "key": "down", "label": cx.t("Down, KB/s", "İndirme, KB/s"), "value": "{{down}}" })),
        (_, 1) => row(vec![(6, down("down")), (6, up("up"))]),
        _ => col(vec![
            row(vec![(6, down("down")), (6, up("up"))]),
            el("Sparkline", json!({ "key": "history", "data": "{{history}}", "kind": "bar", "label": cx.t("Download history", "İndirme geçmişi"), "height": 130 })),
        ]),
    };
    Ok(json!({ "title": cx.t("Network", "Ağ"), "spec": spec, "source": { "command": NETWORK_CMD, "every": 5 } }))
}

// ---------------------------------------------------------------------------------------------
// Processes: the seven busiest programs, from top's second screen (its first is a sample of a few
// milliseconds: a tick or two per process), each program once (os-term's windows, firefox's tabs added up).
// ---------------------------------------------------------------------------------------------

const PROCESSES_CMD: &str = r#"LC_ALL=C top -bn2 -d0.5 -w 512 | awk '/^top -/{f++; h=0; next} f==2 && h && $12!="top" && $12!~/^(kworker|ksoftirqd|kswapd|rcu_|migration)/ {a[$12]+=$9} f==2 && /^ *PID/{h=1} END{for(n in a) if(a[n]>=0.1) printf "%.1f %s\n", a[n], n}' | sort -rn | head -n 7 | awk 'BEGIN{printf "{\"rows\":["} {n=$2; gsub(/[^A-Za-z0-9._+-]/,"",n); printf "%s{\"key\":\"%s\",\"value\":\"%s %%\"}", (c++?",":""), n, $1} END{printf "]}"}'"#;

fn processes(cx: &Cx) -> Result<Value, String> {
    // How many to show (Edit): as many as the tile holds, two on the strip.
    let most = if cx.rows() == 1 { 2 } else { 5 };
    let n = cx.num("count").map(|n| n.round().clamp(1.0, most as f64) as usize).unwrap_or(most);
    let list = el("KeyValue", json!({ "key": "busy", "items": format!("{{{{rows|take:{n}}}}}") }));
    if cx.rows() == 1 {
        return Ok(json!({ "title": cx.t("Processes", "İşlemler"), "spec": list, "source": { "command": PROCESSES_CMD, "every": 5 } }));
    }
    let head = el("Heading", json!({ "key": "head", "text": cx.t("Busiest now, share of one core", "En yoğunlar, çekirdek payı"), "level": 3 }));
    Ok(json!({ "title": cx.t("Processes", "İşlemler"), "spec": col(vec![head, list]), "source": { "command": PROCESSES_CMD, "every": 5 } }))
}

// ---------------------------------------------------------------------------------------------
// Brightness: the backlight as a number, two icon keys; a machine without one says so.
// ---------------------------------------------------------------------------------------------

const BRIGHTNESS_CMD: &str = r#"b=$(ls -d /sys/class/backlight/* 2>/dev/null | awk 'NR==1'); if [ -n "$b" ]; then awk -v m="$(cat "$b/max_brightness")" '{printf "{\"v\":%d}", $1*100/m+0.5}' "$b/brightness"; else printf '{"v":null}'; fi"#;

fn brightness(cx: &Cx) -> Result<Value, String> {
    let level = el("Metric", reading("level", "sun-dim", cx.t("Screen", "Ekran"), cx.t("No screen backlight", "Ekran arka ışığı yok"), Some("%")));
    let keys = keypad("keys", vec![
        run_key("minus", cx.t("Dimmer", "Kıs"), json!(["brightnessctl", "set", "10%-"])),
        run_key("plus", cx.t("Brighter", "Parlat"), json!(["brightnessctl", "set", "10%+"])),
    ]);
    // No backlight (a desktop's monitor): the keys could do nothing, so there are none.
    let mut keys = keys;
    keys["props"]["when"] = json!("data.v != null");
    Ok(json!({ "title": cx.t("Brightness", "Parlaklık"), "spec": row(vec![(6, level), (6, keys)]), "source": { "command": BRIGHTNESS_CMD, "every": 30 } }))
}

// ---------------------------------------------------------------------------------------------
// Mic: the input level and one key that mutes or unmutes it.
// ---------------------------------------------------------------------------------------------

/// {v, muted}; v is null when there is no input: wpctl then prints "Translate ID error: '-1' is not a
/// valid ID" (on stdout, exit 0), so only a "Volume:" line is a reading.
const MIC_CMD: &str = r#"wpctl get-volume @DEFAULT_AUDIO_SOURCE@ 2>/dev/null | awk '$1=="Volume:"{v=int($2*100+0.5); m=($3=="[MUTED]")?"true":"false"; printf "{\"v\":%d,\"muted\":%s}", v, m; ok=1} END{if(!ok) printf "{\"v\":null,\"muted\":false}"}'"#;

fn mic(cx: &Cx) -> Result<Value, String> {
    let label = format!(
        "{{{{= data.v == null ? '{}' : data.muted ? '{}' : '{}'}}}}",
        cx.t("No microphone", "Mikrofon yok"),
        cx.t("Mic muted", "Mikrofon kapalı"),
        cx.t("Microphone", "Mikrofon")
    );
    let level = el("Metric", json!({ "key": "level", "label": label, "value": "{{= data.v == null ? '' : data.v}}", "unit": "{{= data.v == null ? '' : '%'}}" }));
    let mut key = keypad("key", vec![run_key("mic-off", cx.t("Mute or unmute", "Sustur ya da aç"), json!(["wpctl", "set-mute", "@DEFAULT_AUDIO_SOURCE@", "toggle"]))]);
    // No microphone: nothing to mute.
    key["props"]["when"] = json!("data.v != null");
    Ok(json!({ "title": cx.t("Microphone", "Mikrofon"), "spec": row(vec![(9, level), (3, key)]), "source": { "command": MIC_CMD, "every": 5 } }))
}

// ---------------------------------------------------------------------------------------------
// Folder: how many files a home folder holds and the newest ones, from ls.
// ---------------------------------------------------------------------------------------------

fn folder(cx: &Cx) -> Result<Value, String> {
    let dir = cx.text("dir").unwrap_or_else(|| "Downloads".into());
    let name = match dir.as_str() {
        "Documents" => cx.t("Documents", "Belgeler"),
        "Pictures" => cx.t("Pictures", "Resimler"),
        "Desktop" => cx.t("Desktop folder", "Masaüstü klasörü"),
        "Music" => cx.t("Music", "Müzik"),
        _ => cx.t("Downloads", "İndirilenler"),
    };
    let empty = cx.t("Empty", "Boş");
    let command = format!(
        r#"d="$HOME/{dir}"; n=$(ls "$d" 2>/dev/null | awk 'END{{print NR}}'); ls -t "$d" 2>/dev/null | awk -v n="$n" -v e="{empty}" 'NR<=4{{gsub(/["\\]/,""); a[NR]=$0}} END{{printf "{{\"n\":%d,\"newest\":\"%s\",\"names\":[", n, (a[1]==""?e:a[1]); for(i=1;i<=4&&i<=NR;i++) printf "%s\"%s\"", (i>1?",":""), a[i]; printf "]}}"}}'"#
    );
    let files = el("Metric", json!({ "key": "n", "label": cx.t("Files", "Dosya"), "value": "{{n}}" }));
    let spec = row(vec![(3, files), (9, el("List", json!({ "key": "names", "items": "{{names|take:2}}" })))]);
    Ok(json!({ "title": name, "spec": spec, "source": { "command": command, "every": 60 } }))
}

// ---------------------------------------------------------------------------------------------
// Chance: dice and a coin; the key draws with the tile's own random().
// ---------------------------------------------------------------------------------------------

fn chance(cx: &Cx) -> Result<Value, String> {
    let kind = cx.text("kind").unwrap_or_else(|| "dice".into());
    let roll = |set: Value| one_key(cx, "refresh-cw", cx.t("Roll", "At"), json!({ "do": { "set": set } }));
    // The coin and the dice are drawn tossed (os-genui toss.rs): `at` is when, and they spin or tumble
    // from then; the key, beside them on a one-row tile, under them on a taller one.
    let toss = |thing: Value, key: Value| if cx.rows() == 1 { row(vec![(9, thing), (3, key)]) } else { col(vec![thing, key]) };
    if kind == "coin" {
        let (heads, tails, mark) = (cx.t("Heads", "Yazı"), cx.t("Tails", "Tura"), cx.t("H", "Y"));
        let coin = el("Cells", json!({ "key": "coin", "toss": "coin", "at": "{{state.at}}",
            "face": format!("{{{{= state.c == 'T' ? 'T' : '{mark}'}}}}"),
            "word": format!("{{{{= state.c == 'T' ? '{tails}' : '{heads}'}}}}") }));
        let flip = roll(json!({ "c": "=random(2) == 0 ? 'H' : 'T'", "at": "=now" }));
        return Ok(json!({ "title": cx.t("Coin", "Yazı tura"), "spec": toss(coin, flip), "state": { "c": "H", "at": 0 } }));
    }
    if kind == "decide" {
        const ANSWERS_EN: [&str; 6] = ["Yes", "No", "Maybe", "Later", "Sure", "Unsure"];
        const ANSWERS_TR: [&str; 6] = ["Evet", "Hayır", "Belki", "Sonra", "Kesin", "Emin değil"];
        let words = if cx.tr { ANSWERS_TR } else { ANSWERS_EN };
        let mut answer = format!("'{}'", words[5]);
        for i in (0..5).rev() {
            answer = format!("state.k == {i} ? '{}' : {answer}", words[i]);
        }
        let answer = format!("{{{{= state.k == null ? '-' : {answer}}}}}");
        let ask = roll(json!({ "k": "=random(6)", "n": "=(state.n || 0) + 1" }));
        let face = el("Display", json!({ "key": "answer", "label": cx.t("Ask, then press", "Sor, sonra bas"), "value": answer }));
        let spec = if cx.rows() == 1 { row(vec![(9, face), (3, ask)]) } else { col(vec![face, ask]) };
        return Ok(json!({ "title": cx.t("Decide", "Karar ver"), "spec": spec, "state": { "n": 0 } }));
    }
    // The dice in the middle, one small roll key centred under them at every size.
    // The dice in the middle; a press on them rolls. A taller tile adds one small key centred under them.
    let set = json!({ "set": { "a": "=random(1, 7)", "b": "=random(1, 7)", "at": "=now" } });
    let dice = el("Cells", json!({ "key": "dice", "toss": "dice", "face": "{{= [state.a || 1, state.b || 1]}}", "at": "{{state.at}}", "do": set }));
    let spec = if cx.rows() == 1 {
        dice
    } else {
        col(vec![dice, el("Button", json!({ "icon": "refresh-cw", "label": cx.t("Roll", "At"), "align": "center", "do": set }))])
    };
    Ok(json!({ "title": cx.t("Dice", "Zar"), "spec": spec, "state": { "a": 1, "b": 1, "at": 0 } }))
}

// ---------------------------------------------------------------------------------------------
// Since: days since something happened; one key says it happened just now.
// ---------------------------------------------------------------------------------------------

fn since(cx: &Cx) -> Result<Value, String> {
    let label = cx.text_or("label", "Plants watered", "Çiçekler sulandı");
    let days = "{{= state.at ? floor((now - state.at) / 86400) : '-'}}";
    let done = one_key(cx, "check", cx.t("Done just now", "Az önce yapıldı"), json!({ "do": { "set": { "at": "=now" } } }));
    let spec = if cx.rows() == 1 {
        row(vec![(9, el("Metric", json!({ "key": "days", "label": cx.t("Days ago", "Gün önce"), "value": days }))), (3, done)])
    } else {
        let hint = "{{state.at|ago}}";
        col(vec![
            el("Display", json!({ "key": "days", "label": cx.t("Days ago", "Gün önce"), "value": days })),
            row(vec![(9, el("Text", json!({ "key": "hint", "text": hint, "tone": "muted" }))), (3, done)]),
        ])
    };
    // The count starts when the tile is added.
    let acts = json!({ "done_now": { "about": "it was done just now: the count starts again", "do": { "set": { "at": "=now" } } } });
    Ok(json!({ "title": label, "spec": spec, "state": { "at": chrono::Local::now().timestamp() }, "acts": acts }))
}

// ---------------------------------------------------------------------------------------------
// Date facts: the ISO week and the day of the year, from date.
// ---------------------------------------------------------------------------------------------

const DATEINFO_CMD: &str = r#"printf '{"week":"%s","doy":"%s","days":"%s"}' "$(date +%V | sed 's/^0*//')" "$(date +%j | sed 's/^0*//')" "$(date -d "$(date +%Y)-12-31" +%j)""#;

fn dateinfo(cx: &Cx) -> Result<Value, String> {
    let spec = if cx.size == "1x1" {
        el("Display", json!({ "key": "week", "label": cx.t("Week", "Hafta"), "value": "{{week}}" }))
    } else {
        row(vec![
            (5, el("Metric", json!({ "key": "week", "label": cx.t("Week", "Hafta"), "value": "{{week}}" }))),
            (7, el("Metric", json!({ "key": "doy", "label": cx.t("Day of the year", "Yılın günü"), "value": "{{doy}}", "unit": "/ {{days}}" }))),
        ])
    };
    Ok(json!({ "title": cx.t("Week", "Hafta"), "spec": spec, "source": { "command": DATEINFO_CMD, "every": 3600 } }))
}

// ---------------------------------------------------------------------------------------------
// Month: this month on a calendar, today ringed.
// ---------------------------------------------------------------------------------------------

/// The month with the days that have events or reminders filled, and what comes next (the Today
/// tile's source: the calendar events and the reminders `remind` sets). A day pressed opens the tile's
/// edit sheet on that day's reminders.
fn month(cx: &Cx) -> Result<Value, String> {
    let none = cx.t("Nothing coming up", "Yaklaşan bir şey yok");
    let next = |n: usize| el("Agenda", json!({ "key": "next", "items": format!("{{{{items|take:{n}}}}}"), "empty": none }));
    let month = el("Calendar", json!({ "key": "month", "edit": "day", "marked": "{{items|pluck:at}}" }));
    let spec = if cx.rows() == 1 {
        // The strip: today's date beside the next two (another day's shows its weekday).
        row(vec![(4, el("Metric", json!({ "key": "date", "value": "{{clock|date}}", "label": "{{clock|day}}" }))), (8, next(2))])
    } else if cx.wide() {
        // The month beside the agenda.
        row(vec![(6, month), (6, next(6))])
    } else {
        // The month over the next two.
        col(vec![month, next(2)])
    };
    Ok(json!({ "title": cx.t("Calendar", "Takvim"), "spec": spec, "source": upcoming() }))
}

// ---------------------------------------------------------------------------------------------
// Tick: a titled list of things to tick, kept in the tile.
// ---------------------------------------------------------------------------------------------

/// What a new Tick tile lists (the tile editor shows them as its rows).
pub(crate) const TICK_ITEMS: &[&str] = &["Milk", "Bread", "Eggs"];

/// The list as the tile keeps it: one record per item, `done` once ticked (the params seed it).
fn tick_state(items: &[String]) -> Value {
    let now = chrono::Local::now().timestamp();
    // Records list newest first: the first item is the newest, so the list reads in the given order.
    let list: Vec<Value> = items.iter().rev().enumerate().map(|(i, t)| json!({ "text": t, "done": false, "ts": now - i as i64 })).collect();
    json!({ "items": list })
}

fn tick(cx: &Cx) -> Result<Value, String> {
    let mut items: Vec<String> = cx.words("items").into_iter().take(40).collect();
    if items.is_empty() {
        items = TICK_ITEMS.iter().map(|s| s.to_string()).collect();
    }
    let open = "{{= len(filter(state.items, x => !x.done))}}";
    let left = el("Metric", json!({ "key": "left", "label": cx.t("Left", "Kalan"), "value": open }));
    let spec = if cx.rows() == 1 {
        // The strip: the next two open items, tickable, beside how many are left.
        let next = el("Records", json!({ "key": "items", "fields": ["text"], "check": "done", "where": { "done": false }, "limit": 2, "empty": cx.t("All done", "Hepsi tamam") }));
        row(vec![(8, next), (4, left)])
    } else {
        // Add in place, tick, delete, move up; one key clears what is ticked.
        let add = json!({ "type": "Form", "props": { "key": "new", "to": "items", "submit": cx.t("Add", "Ekle"), "values": { "done": false } }, "children": [
            el("Input", json!({ "key": "text", "placeholder": cx.t("Add an item", "Bir şey ekle") }))
        ] });
        // Six rows leave room for the tally and the clear key under them.
        let list = el("Records", json!({ "key": "items", "fields": ["text"], "check": "done", "delete": true, "reorder": true, "limit": 6, "empty": cx.t("Nothing on the list", "Listede bir şey yok") }));
        let clear = el("Button", json!({ "key": "clear", "icon": "trash", "label": cx.t("Clear the ticked ones", "İşaretlileri temizle"),
            "do": { "set": { "items": "=filter(state.items, x => !x.done)" } }, "when": "len(filter(state.items, x => x.done)) > 0" }));
        let foot = row(vec![(9, el("Text", json!({ "key": "tally", "text": format!("{{{{= len(filter(state.items, x => !x.done)) + ' {}'}}}}", cx.t("left", "kaldı")), "tone": "muted", "size": "sm" }))), (3, clear)]);
        col(vec![add, list, foot])
    };
    Ok(json!({ "title": cx.text_or("title", "Groceries", "Market"), "spec": spec, "state": tick_state(&items), "acts": super::list_acts("items", "text", Some("done"), "item") }))
}

// ---------------------------------------------------------------------------------------------
// Sky: one fact from Open-Meteo (the weather kit's provider; no key), for the place's coordinates.
// ---------------------------------------------------------------------------------------------

fn sky(cx: &Cx) -> Result<Value, String> {
    let (lat, lon) = (cx.num("lat").unwrap_or(41.01), cx.num("lon").unwrap_or(28.97));
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
        return Err("kit sky: lat -90..90, lon -180..180".into());
    }
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat}&longitude={lon}&current=temperature_2m,apparent_temperature,relative_humidity_2m,wind_speed_10m,wind_gusts_10m,weather_code,is_day&daily=sunrise,sunset,uv_index_max,precipitation_probability_max&hourly=temperature_2m&forecast_hours=12&forecast_days=1&timezone=auto"
    );
    let what = cx.text("what").unwrap_or_else(|| "temperature".into());
    let one = cx.size == "1x1";
    let sky_glyph = || el("Glyph", json!({ "key": "sky", "weather": "{{current.weather_code}}", "day": "{{current.is_day}}", "scale": 6 }));
    let rise_set = || {
        row(vec![
            (6, el("Metric", json!({ "key": "rise", "label": cx.t("Sunrise", "Gün doğumu"), "value": "{{daily.sunrise[0]|time}}" }))),
            (6, el("Metric", json!({ "key": "set", "label": cx.t("Sunset", "Gün batımı"), "value": "{{daily.sunset[0]|time}}" }))),
        ])
    };
    let (title, spec) = match what.as_str() {
        "wind" if one => (cx.t("Wind", "Rüzgâr"), el("Display", json!({ "key": "wind", "label": cx.t("Wind, km/h", "Rüzgâr, km/sa"), "value": "{{current.wind_speed_10m|round}}" }))),
        "wind" => (
            cx.t("Wind", "Rüzgâr"),
            row(vec![
                (6, el("Metric", json!({ "key": "wind", "label": cx.t("Wind", "Rüzgâr"), "value": "{{current.wind_speed_10m|round}}", "unit": "km/h" }))),
                (6, el("Metric", json!({ "key": "gusts", "label": cx.t("Gusts", "Hamle"), "value": "{{current.wind_gusts_10m|round}}", "unit": "km/h" }))),
            ]),
        ),
        "sun" if cx.rows() == 1 => (cx.t("Sun", "Güneş"), rise_set()),
        "sun" => {
            // A column an hour (two dots tall), lit between sunrise and sunset.
            let cells = serde_json::to_string(&(0..48).collect::<Vec<u32>>()).unwrap_or_default();
            let band = format!("{{{{= map({cells}, i => floor(i / 2) >= num(slice(data.daily.sunrise[0], 11, 13)) && floor(i / 2) < num(slice(data.daily.sunset[0], 11, 13)) ? 1 : 0)}}}}");
            let dots = el("Heatmap", json!({ "key": "day", "data": band, "rows": 2, "levels": 1, "max": 1, "label": cx.t("An hour a column", "Saat başı bir sütun") }));
            // The length of the day in hours, from the two times.
            let length = "{{= fixed(((num(slice(data.daily.sunset[0], 11, 13)) - num(slice(data.daily.sunrise[0], 11, 13))) * 60 + num(slice(data.daily.sunset[0], 14, 16)) - num(slice(data.daily.sunrise[0], 14, 16))) / 60, 1)}}";
            let hero = el("Display", json!({ "key": "length", "label": cx.t("Day length, h", "Gün uzunluğu, sa"), "value": length }));
            (cx.t("Sun", "Güneş"), col(vec![hero, rise_set(), dots]))
        }
        "rain" if one => (cx.t("Rain", "Yağmur"), el("Display", json!({ "key": "rain", "label": cx.t("Rain chance, %", "Yağış ihtimali, %"), "value": "{{daily.precipitation_probability_max[0]}}" }))),
        "rain" => (
            cx.t("Rain", "Yağmur"),
            row(vec![
                (4, el("Metric", json!({ "key": "rain", "label": cx.t("Rain", "Yağmur"), "value": "{{daily.precipitation_probability_max[0]}}", "unit": "%" }))),
                (4, el("Metric", json!({ "key": "humidity", "label": cx.t("Humidity", "Nem"), "value": "{{current.relative_humidity_2m}}", "unit": "%" }))),
                (4, el("Metric", json!({ "key": "wind", "label": cx.t("Wind", "Rüzgâr"), "value": "{{current.wind_speed_10m|round}}", "unit": "km/h" }))),
            ]),
        ),
        "uv" => (cx.t("UV index", "UV indeksi"), el("Display", json!({ "key": "uv", "label": cx.t("UV peak today", "Bugünkü UV zirvesi"), "value": "{{daily.uv_index_max[0]|round}}" }))),
        // The temperature beside the sky's own dot glyph (os-genui weather.rs).
        _ if one => (cx.t("Temperature", "Sıcaklık"), row(vec![(5, sky_glyph()), (7, el("Metric", json!({ "key": "temp", "value": "{{current.temperature_2m|round}}°" })))])),
        _ if cx.rows() == 1 => (
            cx.t("Temperature", "Sıcaklık"),
            row(vec![
                (3, sky_glyph()),
                (4, el("Metric", json!({ "key": "temp", "label": cx.t("Outside", "Dışarısı"), "value": "{{current.temperature_2m|round}}°" }))),
                (5, el("Sparkline", json!({ "key": "hours", "data": "{{hourly.temperature_2m|take:12}}", "kind": "line" }))),
            ]),
        ),
        _ => (
            cx.t("Temperature", "Sıcaklık"),
            col(vec![
                row(vec![(4, sky_glyph()), (8, el("Display", json!({ "key": "temp", "label": cx.t("Outside", "Dışarısı"), "value": "{{current.temperature_2m|round}}°" })))]),
                el("Sparkline", json!({ "key": "hours", "data": "{{hourly.temperature_2m|take:12}}", "kind": "line", "label": cx.t("Next 12 hours", "Sonraki 12 saat"), "height": 60 })),
            ]),
        ),
    };
    Ok(json!({ "title": title, "spec": spec, "source": { "url": url, "every": 900 } }))
}

// ---------------------------------------------------------------------------------------------
// Load: the kernel's load average, and the one-minute load as a share of the cores.
// ---------------------------------------------------------------------------------------------

const LOAD_CMD: &str = r#"awk -v n="$(awk '/^processor/{c++} END{print c+0}' /proc/cpuinfo)" 'BEGIN{if(n<1)n=1} {p=$1/n*100; if(p>100)p=100; printf "{\"m1\":\"%s\",\"m5\":\"%s\",\"m15\":\"%s\",\"v\":%d,\"cores\":%d}", $1, $2, $3, p, n}' /proc/loadavg"#;

fn load(cx: &Cx) -> Result<Value, String> {
    let m = |k: &str, label: &str| el("Metric", json!({ "key": k, "label": label, "value": format!("{{{{{k}}}}}") }));
    let (one, five, fifteen) = (cx.t("1 minute", "1 dakika"), cx.t("5 minutes", "5 dakika"), cx.t("15 minutes", "15 dakika"));
    let spec = match (cx.size.as_str(), cx.rows()) {
        ("1x1", _) => el("Display", json!({ "key": "m1", "label": cx.t("Load, 1 min", "Yük, 1 dk"), "value": "{{m1}}" })),
        (_, 1) => row(vec![(6, m("m1", one)), (6, el("Metric", json!({ "key": "per", "label": cx.t("Per core", "Çekirdek başına"), "value": "{{v}}", "unit": "%" })))]),
        _ => col(vec![
            el("Ring", json!({ "key": "per", "label": cx.t("Per core", "Çekirdek başına"), "value": "{{v}}", "unit": "%", "warn": 90 })),
            row(vec![(4, m("m1", one)), (4, m("m5", five)), (4, m("m15", fifteen))]),
        ]),
    };
    Ok(json!({ "title": cx.t("Load average", "Yük ortalaması"), "spec": spec, "source": { "command": LOAD_CMD, "every": 10 } }))
}

// ---------------------------------------------------------------------------------------------
// Disk use: the root filesystem's use as a dot meter, and the biggest growth os-disk found between
// its last two scans (it writes ~/.local/state/os-disk/growth.json: {path, text, delta, at}).
// ---------------------------------------------------------------------------------------------

/// {v, used, free (GB), bar (twenty columns of two dots, lit up to the use), grow ({path, text, delta,
/// at} as os-disk wrote it, or null before its first comparison)}.
const DISKUSE_CMD: &str = r#"f="$HOME/.local/state/os-disk/growth.json"; g=null; if [ -s "$f" ]; then g=$(head -c 4000 "$f" | tr -d '\n\r'); case "$g" in "{"*"}") ;; *) g=null ;; esac; fi; df -P -k / | G="$g" awk 'NR==2{v=$5+0; printf "{\"v\":%d,\"used\":\"%.0f\",\"free\":\"%.0f\",\"bar\":[", v, $3/1048576, $4/1048576; for(c=0;c<20;c++){ on=(v>c*5)?1:0; printf "%s%d,%d", (c?",":""), on, on } printf "],\"grow\":%s}", ENVIRON["G"]}'"#;

fn diskuse(cx: &Cx) -> Result<Value, String> {
    let meter = el("Heatmap", json!({ "key": "meter", "data": "{{bar}}", "rows": 2, "levels": 1, "max": 1 }));
    let grow = el("Metric", json!({ "key": "grow", "label": "{{grow.path}}", "value": "{{grow.text}}", "when": "data.grow != null" }));
    let none = el("Text", json!({ "key": "none", "text": cx.t("Scan in Disk to see growth", "Büyümeyi görmek için Diski tara"), "tone": "muted", "when": "data.grow == null" }));
    let spec = match (cx.size.as_str(), cx.rows()) {
        // One glance: the share alone.
        ("1x1", _) => el("Display", json!({ "key": "used", "label": cx.t("Disk used, %", "Disk dolu, %"), "value": "{{v}}" })),
        // The share and the growth side by side (one reading: before os-disk has compared two scans
        // its label says how to get one).
        (_, 1) => {
            let scan = cx.t("Scan in Disk to see growth", "Büyümeyi görmek için Diski tara");
            let grew = el("Metric", json!({ "key": "grow", "label": format!("{{{{= data.grow == null ? '{scan}' : data.grow.path}}}}"), "value": "{{= data.grow == null ? '' : data.grow.text}}" }));
            row(vec![(5, el("Metric", json!({ "key": "used", "label": cx.t("Used", "Dolu"), "value": "{{v}}", "unit": "%" }))), (7, grew)])
        }
        // The share, the dot meter and the growth.
        _ => col(vec![el("Display", json!({ "key": "used", "label": cx.t("Disk used, %", "Disk dolu, %"), "value": "{{v}}" })), meter, grow, none]),
    };
    Ok(json!({ "title": cx.t("Disk use", "Disk kullanımı"), "spec": spec, "source": { "command": DISKUSE_CMD, "every": 60 } }))
}

// ---------------------------------------------------------------------------------------------
// Sites: icon keys that open web pages in the browser; the label is the tooltip.
// ---------------------------------------------------------------------------------------------

/// The sites a new Sites tile opens: (label, url, icon). The tile editor shows them as its rows.
pub(crate) const SITES: &[(&str, &str, &str)] = &[
    ("Wikipedia", "https://www.wikipedia.org", "scroll-text"),
    ("OpenStreetMap", "https://www.openstreetmap.org", "crosshair"),
    ("Hacker News", "https://news.ycombinator.com", "trending-up"),
    ("Internet Archive", "https://archive.org", "archive"),
];

fn sites(cx: &Cx) -> Result<Value, String> {
    let mut keys = Vec::new();
    for l in cx.list("links").into_iter().take(8) {
        let Some(o) = l.as_object() else { return Err("kit sites: links are [{label, url, icon?}]".into()) };
        let (label, url) = (o.get("label").and_then(Value::as_str).unwrap_or(""), o.get("url").and_then(Value::as_str).unwrap_or(""));
        if !url.starts_with("https://") || label.is_empty() {
            return Err("kit sites: each link has a label and an https:// url".into());
        }
        // `site`: the shell draws the site's own icon in dots (favicon.rs); `icon` is the fallback.
        keys.push(json!({ "icon": o.get("icon").and_then(Value::as_str).unwrap_or("link"), "site": url, "label": label, "do": [{ "open": url }] }));
    }
    if keys.is_empty() {
        keys = SITES.iter().map(|(label, url, icon)| json!({ "icon": icon, "site": url, "label": label, "do": [{ "open": url }] })).collect();
    }
    let columns = keys.len().min(4);
    Ok(json!({ "title": cx.t("Sites", "Siteler"), "spec": el("Keypad", json!({ "key": "sites", "columns": columns, "keys": keys })) }))
}

// ---------------------------------------------------------------------------------------------
// Tally: a count the user keeps (glasses of water, cups of coffee, savings) with icon keys.
// ---------------------------------------------------------------------------------------------

fn tally(cx: &Cx) -> Result<Value, String> {
    let step = cx.num("step").filter(|s| *s != 0.0).unwrap_or(1.0);
    let start = cx.num("start").unwrap_or(0.0);
    let label = cx.text_or("label", "Count", "Sayaç");
    let value = "{{= state.n || 0}}";
    let key = |icon: &str, label: &str, op: Value| json!({ "icon": icon, "label": label, "do": op });
    let keys = keypad("keys", vec![
        key("minus", cx.t("One less", "Bir azalt"), json!({ "set": { "n": format!("=(state.n || 0) - {}", num_text(step)) } })),
        key("plus", cx.t("One more", "Bir artır"), json!({ "set": { "n": format!("=(state.n || 0) + {}", num_text(step)) } })),
        key("rotate-ccw", cx.t("Start over", "Sıfırla"), json!({ "set": { "n": int_or_float(start) } })),
    ]);
    let goal = cx.num("goal").filter(|g| *g > 0.0);
    let spec = if cx.rows() == 1 {
        // One row: the count is a Stepper (it writes the same state.n the keys and actions do), over
        // the goal's dots when there is one.
        let label = goal.map_or_else(|| cx.t("Count", "Sayı").to_string(), |g| format!("{} {}", cx.t("Goal", "Hedef"), num_text(g)));
        let stepper = el("Stepper", json!({ "key": "n", "label": label, "step": int_or_float(step), "min": int_or_float(start.min(0.0)), "value": int_or_float(start) }));
        match goal {
            Some(g) => col(vec![stepper, el("Progress", json!({ "key": "goal", "value": format!("{{{{= min(100, round((state.n || 0) * 100 / {}))}}}}", num_text(g)) }))]),
            None => stepper,
        }
    } else {
        let mut kids = vec![el("Metric", json!({ "key": "count", "label": cx.t("Today", "Bugün"), "value": value }))];
        if let Some(g) = cx.num("goal").filter(|g| *g > 0.0) {
            kids.push(el("Progress", json!({ "key": "goal", "label": format!("{} {}", cx.t("Goal", "Hedef"), num_text(g)), "style": "segments",
                "value": format!("{{{{= min(100, round((state.n || 0) * 100 / {}))}}}}", num_text(g)) })));
        }
        kids.push(row(vec![(8, keys)]));
        col(kids)
    };
    Ok(json!({ "title": label, "spec": spec, "state": { "n": int_or_float(start) }, "acts": super::count_acts(step, start) }))
}

// ---------------------------------------------------------------------------------------------
// Photos: a random picture from the picture folder, a new one every few minutes; and a picture the
// user picks. Both fill the tile edge to edge in colour (or the print look, tone mono).
// ---------------------------------------------------------------------------------------------

/// A picture's sizes: the default square, a strip, then wider and larger frames.
pub(crate) const PHOTO_SIZES: &[&str] = &["2x2", "2x1", "3x2", "4x2"];
/// The picture files the photo frame picks from and the picture tile takes.
pub(crate) const PICTURE_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "webp", "gif", "bmp"];

/// The picture folder (XDG_PICTURES_DIR, else ~/Pictures) or `dir` under ~; one picture file under it
/// (three folders deep, no hidden ones) picked at random each run: {src, name, n} (n: how many there
/// are; src "" when there are none). Quotes and backslashes in a name are escaped for the JSON.
fn photos_command(dir: Option<&str>) -> String {
    let base = match dir {
        Some(d) => format!("d=\"$HOME/{d}\""),
        None => r#"d=$(sed -n 's/^XDG_PICTURES_DIR="\(.*\)"$/\1/p' "$HOME/.config/user-dirs.dirs" 2>/dev/null | sed "s|^\$HOME|$HOME|"); case "$d" in "$HOME"/?*) ;; *) d="$HOME/Pictures";; esac"#.to_string(),
    };
    let names: Vec<String> = PICTURE_EXTENSIONS.iter().map(|e| format!("-iname '*.{e}'")).collect();
    format!(
        r#"{base}; l=$(find "$d" -maxdepth 3 -type f \( {} \) -not -path '*/.*' 2>/dev/null); n=$(printf '%s' "$l" | awk 'NF{{c++}} END{{print c+0}}'); f=$(printf '%s\n' "$l" | awk 'NF' | shuf -n 1 2>/dev/null); e=$(printf '%s' "$f" | sed 's/\\/\\\\/g; s/"/\\"/g'); printf '{{"src":"%s","name":"%s","n":%d}}' "$e" "$(basename "$e" 2>/dev/null)" "$n""#,
        names.join(" -o ")
    )
}

/// A folder under ~ the photo frame may read: words, spaces, dots and slashes, nothing hidden, no `..`.
fn dir_ok(d: &str) -> bool {
    !d.is_empty()
        && d.len() <= 120
        && d.chars().all(|c| c.is_alphanumeric() || " _-./".contains(c))
        && !d.split('/').any(|part| part.starts_with('.'))
}

/// The picture as the tile draws it: edge to edge, colour or the print look.
fn picture_el(cx: &Cx, src: &str) -> Value {
    let tone = cx.text("tone").unwrap_or_else(|| "color".into());
    el("Image", json!({ "key": "picture", "src": src, "tone": tone, "fit": cx.text("fit").unwrap_or_else(|| "cover".into()) }))
}

fn photos(cx: &Cx) -> Result<Value, String> {
    let dir = cx.text("dir").map(|d| d.trim_start_matches("~/").trim_end_matches('/').to_string());
    if let Some(d) = dir.as_deref().filter(|d| !dir_ok(d)) {
        return Err(format!("kit photos: dir \"{d}\" is a folder under ~ (Pictures/Trips), nothing hidden"));
    }
    // A new picture every `minutes` (one to a day): the source's interval.
    let minutes = cx.num("minutes").filter(|m| *m > 0.0).unwrap_or(15.0).clamp(1.0, 1440.0);
    // Edge to edge; with no pictures in the folder (src "") the empty state names the folder.
    let folder = dir.as_deref().unwrap_or(cx.t("Pictures", "Resimler")).to_string();
    let mut frame = picture_el(cx, "{{src}}");
    frame["props"]["empty"] = json!(cx.t("No pictures in {}", "{} klasöründe resim yok").replace("{}", &folder));
    Ok(json!({ "title": cx.t("Photos", "Fotoğraflar"), "spec": frame,
        "source": { "command": photos_command(dir.as_deref()), "every": (minutes * 60.0).round() as u64 } }))
}

/// A picture file the user may put on a tile: under ~ (the image source policy says which folders)
/// with a picture's extension.
pub(crate) fn picture_ok(f: &str) -> bool {
    let ext = f.rsplit('.').next().unwrap_or("").to_lowercase();
    (f.starts_with("~/") || f.starts_with('/')) && !f.contains("/../") && PICTURE_EXTENSIONS.contains(&ext.as_str())
}

fn picture(cx: &Cx) -> Result<Value, String> {
    let Some(file) = cx.text("file") else {
        // No picture yet: the empty state in the picture's place, its key (which opens the edit sheet
        // at the file) with its line.
        let empty = json!({ "type": "Image", "props": { "key": "picture", "src": "", "edit": "file", "empty": cx.t("No picture picked yet", "Henüz resim seçilmedi") } });
        return Ok(json!({ "title": cx.t("Picture", "Resim"), "spec": empty }));
    };
    if !picture_ok(&file) {
        return Err(format!("kit picture: file \"{file}\" is a picture (.jpg, .png, .webp, .gif) under ~/Pictures or ~/Documents"));
    }
    // A picture that cannot be opened offers the key that picks another.
    let mut frame = picture_el(cx, &file);
    frame["props"]["edit"] = json!("file");
    Ok(json!({ "title": cx.t("Picture", "Resim"), "spec": frame }))
}

#[cfg(test)]
mod tests {
    use super::super::{expand_in, find};
    use serde_json::json;

    fn expand(kit: &str, params: serde_json::Value, size: &str) -> Result<serde_json::Value, String> {
        expand_in(find(kit).unwrap(), Some(&params), size, false).map(|e| e.args)
    }

    /// Home's starter: the note in the UI language, the dot opening the guide (an allowed run).
    #[test]
    fn the_welcome_note_and_the_guide_dot() {
        let en = expand_in(find("welcome").unwrap(), None, "", false).unwrap().args;
        let tr = expand_in(find("welcome").unwrap(), None, "", true).unwrap().args;
        assert_eq!((en["size"].as_str(), en["title"].as_str(), tr["title"].as_str()), (Some("3x2"), Some("Welcome"), Some("Hoş geldin")));
        for key in ["Super+A", "Alt+W", "Alt+Tab", "Super+/", "Super+,"] {
            assert!(super::FIRST_STEPS.iter().any(|s| s.2.contains(key) && s.3.contains(key)), "{key}");
        }
        let g = expand("guide", json!({}), "2x1").unwrap();
        assert_eq!(g["spec"]["props"]["src"], super::DOT_IMAGE);
        assert_eq!(g["spec"]["props"]["run"], json!(["xdg-open", super::GUIDE_URL]));
    }

    #[test]
    fn every_widget_expands_at_each_of_its_sizes_in_both_languages() {
        for k in super::KITS {
            for size in k.sizes {
                for tr in [false, true] {
                    expand_in(k, Some(&json!({})), size, tr).unwrap_or_else(|why| panic!("{} {size} tr={tr}: {why}", k.id));
                }
            }
        }
    }

    /// The photo frame shows a new random picture every `minutes` (its source's interval), from the
    /// picture folder (or a folder under ~), never a hidden one or a file that is not a picture.
    #[test]
    fn the_photo_frame_rotates_through_the_picture_folder() {
        let a = expand("photos", json!({ "minutes": 5 }), "2x2").unwrap();
        assert_eq!(a["source"]["every"], 300);
        assert_eq!(expand("photos", json!({ "minutes": 0.1 }), "2x2").unwrap()["source"]["every"], 60, "at most once a minute");
        assert_eq!(expand("photos", json!({}), "2x2").unwrap()["source"]["every"], 900, "every 15 minutes by default");
        assert!(expand("photos", json!({ "dir": "../etc" }), "2x2").is_err());
        assert!(expand("photos", json!({ "dir": "Pictures/.secret" }), "2x2").is_err());
        assert!(expand("photos", json!({ "dir": "Pictures/x; rm -rf ~" }), "2x2").is_err());
        assert!(expand("photos", json!({ "dir": "~/Pictures/Trips 2026/" }), "2x2").is_ok());
        // The command, run in a home of its own: a picture at random, all of them over the runs.
        let home = std::env::temp_dir().join(format!("os-mcp-photos-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        for f in ["Bilder/a.jpg", "Bilder/trip/b \"x\".PNG", "Bilder/.hidden/c.jpg", "Bilder/notes.txt", "Pictures/d.jpg"] {
            let p = home.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"x").unwrap();
        }
        std::fs::create_dir_all(home.join(".config")).unwrap();
        std::fs::write(home.join(".config/user-dirs.dirs"), "XDG_PICTURES_DIR=\"$HOME/Bilder\"\n").unwrap();
        let cmd = a["source"]["command"].as_str().unwrap();
        let run = |cmd: &str| -> serde_json::Value {
            let out = std::process::Command::new("sh").args(["-c", cmd]).env("HOME", &home).output().unwrap();
            serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stdout)))
        };
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..40 {
            let v = run(cmd);
            assert_eq!(v["n"], 2, "{v}");
            seen.insert(v["name"].as_str().unwrap().to_string());
            assert!(v["src"].as_str().unwrap().starts_with(home.join("Bilder").to_str().unwrap()), "{v}");
        }
        assert_eq!(seen.into_iter().collect::<Vec<_>>(), ["a.jpg", "b \"x\".PNG"]);
        // Another folder under ~, and an empty one says so.
        let trip = expand("photos", json!({ "dir": "Pictures" }), "2x1").unwrap();
        assert_eq!(run(trip["source"]["command"].as_str().unwrap())["name"], "d.jpg");
        std::fs::create_dir_all(home.join("Empty")).unwrap();
        let empty = expand("photos", json!({ "dir": "Empty" }), "2x1").unwrap();
        assert_eq!(run(empty["source"]["command"].as_str().unwrap()), json!({ "src": "", "name": "", "n": 0 }));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_picture_is_picked_and_checked() {
        let a = expand("picture", json!({}), "2x2").unwrap();
        assert!(a["spec"].to_string().contains("\"edit\":\"file\""), "no picture yet: the key opens the edit sheet at the file");
        let a = expand("picture", json!({ "file": "~/Pictures/cat.JPG", "tone": "mono", "fit": "contain" }), "3x2").unwrap();
        assert_eq!(a["spec"]["props"]["src"], "~/Pictures/cat.JPG");
        assert_eq!((a["spec"]["props"]["tone"].as_str(), a["spec"]["props"]["fit"].as_str()), (Some("mono"), Some("contain")));
        for bad in ["~/notes.txt", "Pictures/cat.jpg", "~/Pictures/../.ssh/id.png"] {
            assert!(expand("picture", json!({ "file": bad }), "2x2").is_err(), "{bad}");
        }
    }

    #[test]
    fn zones_take_only_zone_names() {
        assert!(expand("zones", json!({ "zones": ["Europe/London", "Asia/Tokyo"] }), "2x1").is_ok());
        assert!(expand("zones", json!({ "zones": ["Europe/London", "x; rm -rf ~"] }), "2x1").is_err());
        assert!(expand("zones", json!({ "zones": ["../etc"] }), "1x1").is_err());
    }

    #[test]
    fn sites_open_https_pages_only() {
        assert!(expand("sites", json!({ "links": [{ "label": "A", "url": "https://a.example" }] }), "2x1").is_ok());
        assert!(expand("sites", json!({ "links": [{ "label": "A", "url": "http://a.example" }] }), "2x1").is_err());
        assert!(expand("sites", json!({ "links": [{ "label": "", "url": "https://a.example" }] }), "2x1").is_err());
    }

    #[test]
    fn a_folder_is_one_of_the_named_home_folders() {
        assert!(expand("folder", json!({ "dir": "Music" }), "2x1").is_ok());
        assert!(expand("folder", json!({ "dir": "../.ssh" }), "2x1").is_err());
    }

    #[test]
    fn the_countdown_defaults_to_the_next_new_year_and_has_no_label_of_its_own() {
        let a = expand("until", json!({}), "2x2").unwrap();
        assert!(a["fields"]["to"].as_str().is_some_and(|t| t.ends_with("-01-01T00:00")));
        assert!(a["fields"].get("label").is_none(), "the title says what it is");
    }

    #[test]
    fn the_tally_steps_and_starts_over_with_icon_keys() {
        let a = expand("tally", json!({ "step": 50, "start": 100, "goal": 1000 }), "2x2").unwrap();
        let text = a["spec"].to_string();
        assert!(text.contains("(state.n || 0) + 50") && text.contains("(state.n || 0) - 50"), "{text}");
        assert_eq!(a["state"]["n"], 100);
        assert!(text.contains("\"icon\":\"rotate-ccw\"") && !text.contains("\"label\":\"Reset\""));
    }

    /// The element with `key` in a spec.
    fn find_key<'a>(v: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
        if v["props"]["key"] == key {
            return Some(v);
        }
        v["children"].as_array().into_iter().flatten().find_map(|c| find_key(c, key))
    }

    /// A prop as the tile shows it with `data`: a `{{= …}}` expression evaluated, `when` as a bool.
    fn shown(el: &serde_json::Value, prop: &str, data: serde_json::Value) -> serde_json::Value {
        let raw = &el["props"][prop];
        let src = match raw.as_str() {
            Some(s) if prop == "when" => s.to_string(),
            Some(s) => match s.strip_prefix("{{=").and_then(|r| r.strip_suffix("}}")) {
                Some(e) => e.trim().to_string(),
                None => return raw.clone(),
            },
            None => return raw.clone(),
        };
        let state = json!({});
        let env = crate::spec::expr::Env::new(&state, &data, 0.0, 0.0);
        let v = crate::spec::expr::eval_str(&src, &env).unwrap_or_else(|e| panic!("{src}: {e}"));
        if prop == "when" {
            json!(crate::spec::expr::truthy(&v))
        } else {
            v
        }
    }

    #[test]
    fn a_machine_without_a_microphone_says_so_with_no_key() {
        let a = expand("mic", json!({}), "2x1").unwrap();
        let level = find_key(&a["spec"], "level").unwrap();
        let key = find_key(&a["spec"], "key").unwrap();
        assert_eq!(shown(level, "label", json!({ "v": null, "muted": false })), "No microphone");
        assert_eq!(shown(level, "value", json!({ "v": null, "muted": false })), "");
        assert_eq!(shown(key, "when", json!({ "v": null, "muted": false })), json!(false));
        assert_eq!(shown(key, "when", json!({ "v": 40, "muted": false })), json!(true));
        assert_eq!(shown(level, "label", json!({ "v": 40, "muted": true })), "Mic muted");
        assert_eq!(shown(level, "value", json!({ "v": 40, "muted": true })), 40);
        // The command reports no input as data, not as a failed tile.
    }

    /// A source command run with wpctl's output replaced by `line`.
    fn run_with(cmd: &str, wpctl: &str, line: &str) -> serde_json::Value {
        let cmd = cmd.replacen(wpctl, &format!("printf '%s\\n' \"{line}\""), 1);
        let out = std::process::Command::new("sh").args(["-c", &cmd]).output().expect("sh runs");
        serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stdout)))
    }

    #[test]
    fn wpctl_errors_are_readings_not_broken_tiles() {
        // With no device wpctl prints its error on stdout and exits 0.
        let none = "Translate ID error: '-1' is not a valid ID (returned by default-nodes-api)";
        let mic = "wpctl get-volume @DEFAULT_AUDIO_SOURCE@ 2>/dev/null";
        assert_eq!(run_with(super::MIC_CMD, mic, none), json!({ "v": null, "muted": false }));
        assert_eq!(run_with(super::MIC_CMD, mic, "Volume: 0.40 [MUTED]"), json!({ "v": 40, "muted": true }));
        let sink = "wpctl get-volume @DEFAULT_AUDIO_SINK@ 2>/dev/null";
        let v = run_with(super::VOLUME_CMD, sink, none);
        assert_eq!((v["v"].clone(), v["bar"].as_array().map(Vec::len)), (json!(0), Some(40)));
        let v = run_with(super::VOLUME_CMD, sink, "Volume: 0.55");
        assert_eq!((v["v"].clone(), v["muted"].clone()), (json!(55), json!(false)));
    }

    #[test]
    fn no_backlight_no_battery_no_keys_and_no_empty_ring() {
        let a = expand("brightness", json!({}), "2x1").unwrap();
        let keys = find_key(&a["spec"], "keys").unwrap();
        assert_eq!(shown(keys, "when", json!({ "v": null })), json!(false));
        assert_eq!(shown(keys, "when", json!({ "v": 70 })), json!(true));
        for size in ["2x1", "1x1"] {
            let a = expand("ring", json!({ "metric": "battery" }), size).unwrap();
            assert!(!a["spec"].to_string().contains("\"Ring\""), "{size}: no ring without a battery");
            let v = find_key(&a["spec"], "ring").unwrap();
            assert_eq!(shown(v, "label", json!({ "v": null, "status": "none" })), "No battery", "{size}");
            assert_eq!(shown(v, "value", json!({ "v": null, "status": "none" })), "", "{size}");
            assert_eq!(shown(v, "value", json!({ "v": 76, "status": "Charging" })), 76, "{size}");
        }
        // The strip's power and time left stand only beside a battery.
        let strip = expand("ring", json!({ "metric": "battery" }), "2x1").unwrap();
        let power = find_key(&strip["spec"], "power").unwrap();
        assert_eq!(shown(power, "when", json!({ "v": null, "status": "none", "left": "" })), json!(false));
        assert_eq!(shown(power, "when", json!({ "v": 76, "status": "Discharging", "left": "3:12" })), json!(true));
    }

    #[test]
    fn the_cpu_history_waits_for_a_second_reading() {
        let a = expand("ring", json!({ "metric": "cpu" }), "2x2").unwrap();
        let chart = find_key(&a["spec"], "history").unwrap();
        assert_eq!(chart["type"], "Chart", "the minutes take the height the ring leaves");
        assert_eq!(shown(chart, "when", json!({ "v": 9, "history": [9, 12] })), json!(false));
        assert_eq!(shown(chart, "when", json!({ "v": 9, "history": [9, 12, 30] })), json!(true));
    }

    #[test]
    fn processes_come_from_a_real_sample_one_row_per_program() {
        // top's second screen (its first is a few milliseconds), C numbers, programs added up.
        let c = super::PROCESSES_CMD;
        assert!(c.contains("LC_ALL=C top -bn2") && c.contains("a[$12]+=$9") && c.contains("sort -rn"));
    }

    #[test]
    fn chance_keys_carry_no_counters() {
        for kind in ["coin", "dice", "decide"] {
            for size in ["2x1", "2x2"] {
                let text = expand("chance", json!({ "kind": kind }), size).unwrap()["spec"].to_string();
                for counter in ["Flips", "Asked", "Total", "state.n || 0}}"] {
                    assert!(!text.contains(counter), "{kind} {size}: {counter}");
                }
            }
        }
    }

    #[test]
    fn the_sun_day_band_fits_the_expression_limit() {
        let a = expand("sky", json!({ "what": "sun" }), "2x2").unwrap();
        let band = a["spec"]["children"][2]["props"]["data"].as_str().unwrap_or_default().to_string();
        assert!(band.len() < 400, "{} characters", band.len());
    }
}

// ---------------------------------------------------------------------------------------------
// Brew: a short countdown (tea, laundry, breathing) with icon keys; the end time is the tile's state.
// ---------------------------------------------------------------------------------------------

fn brew(cx: &Cx) -> Result<Value, String> {
    let minutes = cx.num("minutes").filter(|m| *m > 0.0 && *m <= 1440.0).unwrap_or(5.0);
    let secs = (minutes * 60.0).round() as i64;
    let label = cx.text_or("label", "Timer", "Zamanlayıcı");
    let left = format!("{{{{= state.end > now ? floor((state.end - now + 59) / 60) : state.end ? 0 : {}}}}}", num_text(minutes));
    let state_word = format!("{{{{= state.end > now ? '{}' : state.end ? '{}' : '{}'}}}}", cx.t("Left", "Kalan"), cx.t("Done", "Bitti"), cx.t("Ready", "Hazır"));
    let left = el("Metric", json!({ "key": "left", "label": state_word, "value": left, "unit": cx.t("min", "dk") }));
    let go = json!({ "icon": "play", "label": cx.t("Start", "Başlat"), "do": { "set": { "end": format!("=now + {secs}") } }, "when": "!(state.end > now)" });
    let stop = json!({ "icon": "circle-stop", "label": cx.t("Stop", "Durdur"), "do": { "set": { "end": null } }, "when": "state.end > now" });
    Ok(json!({ "title": label, "spec": row(vec![(8, left), (2, el("Button", go)), (2, el("Button", stop))]), "state": { "end": null } }))
}
