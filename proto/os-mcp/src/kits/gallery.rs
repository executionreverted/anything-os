//! The catalog's widgets: kits the user adds from the shell's tile catalog (catalog.rs lists them with
//! their names, categories, sizes and preview data). They expand locally like every kit, so adding one
//! costs no model call, and the agent can ask for them too (`tile_kit {kit: "moon"}`): every param is
//! optional.
//!
//! A widget is a small instrument in the Paper Instrument language: one hero (a dot-matrix number, a
//! ring, a dot grid), a label in mono caps, ink only and at most one red datum. Live values come from a
//! source (a command for local facts, a url for the web); the words the OS writes follow the UI language
//! (`cx.t(en, tr)`).
use super::{col, el, p, row, Cx, Kit, P};
use serde_json::{json, Value};

const SPANS: &[&str] = &["day", "week", "month", "year"];
const METRICS: &[&str] = &["cpu", "memory", "disk", "battery"];

pub const KITS: &[Kit] = &[
    Kit { id: "today", about: "big date and the reminders ahead", params: &[], sizes: &["2x2", "4x2"], build: today },
    Kit { id: "progress", about: "share of the day|week|month|year gone, as a dot grid", params: &[p("span", P::Choice(SPANS))], sizes: &["2x1", "2x2"], build: progress },
    Kit { id: "moon", about: "the moon's phase in dots", params: &[], sizes: &["2x2", "2x1"], build: moon },
    Kit { id: "ring", about: "cpu|memory|disk|battery as a ring of dots", params: &[p("metric", P::Choice(METRICS))], sizes: &["2x1", "2x2"], build: ring },
    Kit { id: "volume", about: "output volume as a dot column, with keys", params: &[], sizes: &["2x1", "2x2"], build: volume },
    Kit { id: "launch", about: "icon keys that open apps and folders", params: &[], sizes: &["2x1"], build: launch },
    Kit { id: "sticky", about: "one note on paper, rewritten in place", params: &[p("note", P::Text)], sizes: &["2x1"], build: sticky },
];

/// The widgets whose source is a shell command (composing a workspace allows url sources only).
pub const COMMAND_KITS: &[&str] = &["today", "progress", "moon", "ring", "volume"];

/// One line for tile_kit's description: the widgets with their params.
pub fn line() -> String {
    let kits: Vec<String> = KITS
        .iter()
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
// Today: the date as the hero, the reminders ahead under it (os-mcp `remind` writes them).
// ---------------------------------------------------------------------------------------------

const TODAY_CMD: &str = "f=\"$HOME/.local/state/os-shell/reminders.json\"; if [ -s \"$f\" ]; then printf '{\"items\":%s}' \"$(cat \"$f\")\"; else printf '{\"items\":[]}'; fi";

fn today(cx: &Cx) -> Result<Value, String> {
    let date = el("Display", json!({ "key": "date", "value": "{{clock|date}}", "label": "{{clock|day}}" }));
    let rows = if cx.wide() { 6 } else { 3 };
    let agenda = el("Agenda", json!({ "key": "next", "items": format!("{{{{items|take:{rows}}}}}"), "when": "len(data.items) > 0" }));
    let none = el("Text", json!({ "key": "none", "text": cx.t("Nothing reminded today", "Bugün hatırlatma yok"), "tone": "muted", "when": "len(data.items) == 0" }));
    let spec = if cx.wide() { row(vec![(5, date), (7, col(vec![agenda, none]))]) } else { col(vec![date, agenda, none]) };
    Ok(json!({ "title": cx.t("Today", "Bugün"), "spec": spec, "source": { "command": TODAY_CMD, "every": 60 } }))
}

// ---------------------------------------------------------------------------------------------
// Progress: how much of the day (week, month, year) is gone: the share as the hero, one dot per slice
// with the current one lit in the datum colour.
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
/// phase's index (0-7) and an 11x11 disc: lit cells `1`, the dark part and the corners `0`.
const MOON_AWK: &str = r#"{s=$1; syn=29.530588853; ph=((s-947182440)/86400)/syn; ph=ph-int(ph); lit=(1-cos(2*3.14159265*ph))/2;
i=int(ph*8+0.5)%8; printf "{\"lit\":%d,\"phase\":%d,\"age\":%d,\"disc\":[", lit*100+0.5, i, ph*syn;
r=5.2; for(y=0;y<11;y++){ printf "%s\"", (y?",":""); for(x=0;x<11;x++){ dx=x-5; dy=y-5; on=0;
if(dx*dx+dy*dy<=r*r){ w=sqrt(r*r-dy*dy); t=w*cos(2*3.14159265*ph); if(ph<0.5){on=(dx>=t)}else{on=(dx<=-t)} }
printf "%d", on } printf "\"" } printf "]}"}"#;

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
    let disc = el("Glyph", json!({ "key": "disc", "bitmap": "{{disc}}" }));
    let mut lit = json!({ "key": "lit", "label": format!("{{{{= {name}}}}}"), "value": "{{lit}}", "unit": "%" });
    if cx.rows() > 1 {
        lit["delta"] = json!(cx.t("lit", "aydınlık"));
    }
    let lit = el("Metric", lit);
    let spec = if cx.rows() == 1 { row(vec![(4, disc), (8, lit)]) } else { col(vec![disc, lit]) };
    let command = format!("date +%s | awk '{MOON_AWK}'");
    Ok(json!({ "title": cx.t("Moon", "Ay"), "spec": spec, "source": { "command": command, "every": 3600 } }))
}

// ---------------------------------------------------------------------------------------------
// Ring: one machine reading as a ring of dots; the CPU keeps a minute of history for a tall tile.
// ---------------------------------------------------------------------------------------------

fn ring_command(metric: &str) -> String {
    match metric {
        "memory" => r#"free | awk '/^Mem:/{printf "{\"v\":%.0f}", $3/$2*100}'"#.to_string(),
        "disk" => r#"df -P / | awk 'NR==2{printf "{\"v\":%d}", $5+0}'"#.to_string(),
        "battery" => r#"b=$(ls -d /sys/class/power_supply/BAT* 2>/dev/null | head -n 1); if [ -n "$b" ]; then printf '{"v":%s,"status":"%s"}' "$(cat "$b/capacity")" "$(cat "$b/status")"; else printf '{"v":null,"status":"none"}'; fi"#.to_string(),
        _ => r#"c=$(top -bn1 | awk '/^%Cpu/{printf "%.0f", 100-$8; exit}'); h=${XDG_RUNTIME_DIR:-/tmp}/os-ring-cpu; echo "$c" >> "$h"; tail -n 40 "$h" > "$h.new" && mv "$h.new" "$h"; printf '{"v":%s,"history":[%s]}' "$c" "$(paste -sd, "$h")""#.to_string(),
    }
}

fn ring(cx: &Cx) -> Result<Value, String> {
    let metric = cx.text("metric").unwrap_or_else(|| "cpu".into());
    let (title, label) = match metric.as_str() {
        "memory" => (cx.t("Memory", "Bellek"), cx.t("In use", "Kullanımda")),
        "disk" => (cx.t("Disk", "Disk"), cx.t("Full", "Dolu")),
        "battery" => (cx.t("Battery", "Pil"), cx.t("Charge", "Şarj")),
        _ => (cx.t("CPU", "İşlemci"), cx.t("Load", "Yük")),
    };
    let mut ring = json!({ "key": "ring", "label": label, "value": "{{v}}", "unit": "%" });
    if metric == "battery" {
        // A machine without a battery says so where the label is (the ring stays dark).
        ring["label"] = json!(format!("{{{{= data.status == 'none' ? '{}' : '{label}'}}}}", cx.t("No battery", "Pil yok")));
    } else {
        ring["warn"] = json!(90);
    }
    let mut kids = vec![el("Ring", ring)];
    if cx.rows() > 1 && metric == "cpu" {
        kids.push(el("Sparkline", json!({ "key": "history", "data": "{{history}}", "kind": "bar", "label": cx.t("Last minutes", "Son dakikalar"), "height": 40 })));
    }
    let spec = if kids.len() == 1 { kids.remove(0) } else { col(kids) };
    let every = if metric == "cpu" { 5 } else { 60 };
    Ok(json!({ "title": title, "spec": spec, "source": { "command": ring_command(&metric), "every": every } }))
}

// ---------------------------------------------------------------------------------------------
// Volume: the output volume as a number and a column of ten dots; the tall tile adds icon keys.
// ---------------------------------------------------------------------------------------------

const VOLUME_CMD: &str = r#"wpctl get-volume @DEFAULT_AUDIO_SINK@ | awk '{v=int($2*100+0.5); m=($3=="[MUTED]")?"true":"false"; printf "{\"v\":%d,\"muted\":%s,\"col\":[", v, m; for(i=9;i>=0;i--) printf "%s%d", (i<9?",":""), (v>i*10)?1:0; printf "]}"}'"#;

fn volume(cx: &Cx) -> Result<Value, String> {
    let sink = "@DEFAULT_AUDIO_SINK@";
    let meter = el("Heatmap", json!({ "key": "meter", "data": "{{col}}", "rows": 10, "levels": 1, "max": 1 }));
    let muted = cx.t("Muted", "Sessiz");
    let spec = if cx.rows() == 1 {
        let level = el("Metric", json!({ "key": "level", "label": format!("{{{{= data.muted ? '{muted}' : '{}'}}}}", cx.t("Output", "Çıkış")), "value": "{{v}}", "unit": "%" }));
        row(vec![(9, level), (3, meter)])
    } else {
        let level = el("Display", json!({ "key": "level", "label": format!("{{{{= data.muted ? '{muted}' : '{}'}}}}", cx.t("Output, %", "Çıkış, %")), "value": "{{v}}" }));
        let key = |icon: &str, label: &str, run: Value| json!({ "icon": icon, "label": label, "run": run });
        let keys = el("Keypad", json!({ "key": "keys", "columns": 3, "keys": [
            key("volume-1", cx.t("Quieter", "Kıs"), json!(["wpctl", "set-volume", sink, "5%-"])),
            key("volume-x", cx.t("Mute or unmute", "Sustur ya da aç"), json!(["wpctl", "set-mute", sink, "toggle"])),
            key("volume-2", cx.t("Louder", "Aç"), json!(["wpctl", "set-volume", "-l", "1", sink, "5%+"])),
        ] }));
        col(vec![row(vec![(9, level), (3, meter)]), keys])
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
// Sticky: a note on paper; typing a new one and pressing Enter writes over it.
// ---------------------------------------------------------------------------------------------

fn sticky(cx: &Cx) -> Result<Value, String> {
    let note = cx.text_or("note", "Water the plants. Call mom about Sunday. Buy coffee beans.", "Çiçekleri sula. Pazar için annemi ara. Kahve çekirdeği al.");
    let text = el("Text", json!({ "key": "note", "text": "{{state.note}}" }));
    let input = el("Input", json!({ "key": "draft", "placeholder": cx.t("New note, Enter", "Yeni not, Enter"),
        "do": [{ "set": { "note": "=state.draft" } }, { "clear": "draft" }] }));
    Ok(json!({ "title": cx.t("Note", "Not"), "spec": row(vec![(7, text), (5, input)]), "state": { "note": note } }))
}
