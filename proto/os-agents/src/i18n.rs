//! UI string table. Code is English; every user-visible string goes through `t(key)`.
//! Strings are stored already upper-cased per language (Turkish İ/I handled in the table). Identifiers
//! (tool names, folders, models) are upper-cased with ASCII rules, never the Turkish ones.
//! Language: OS_LANG env ("en" | "tr") or ~/.config/os/settings.json {"lang": "tr"}; default English.
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq)]
pub enum Lang {
    En,
    Tr,
}

static LANG: OnceLock<Lang> = OnceLock::new();

pub fn lang() -> Lang {
    *LANG.get_or_init(|| {
        let from_env = std::env::var("OS_LANG").ok().filter(|s| !s.is_empty());
        let from_file = || {
            let path = crate::model::home().join(".config/os/settings.json");
            let text = std::fs::read_to_string(path).ok()?;
            let v: serde_json::Value = serde_json::from_str(&text).ok()?;
            v["lang"].as_str().map(str::to_string)
        };
        match from_env.or_else(from_file).as_deref() {
            Some(l) if l.starts_with("tr") => Lang::Tr,
            _ => Lang::En,
        }
    })
}

pub fn t(key: &'static str) -> &'static str {
    let (en, tr) = match key {
        "agents" => ("AGENTS", "AJANLAR"),
        "active" => ("ACTIVE", "AKTİF"),
        "sessions" => ("SESSIONS", "OTURUM"),
        "live" => ("LIVE", "CANLI"),
        "sessions_h" => ("SESSIONS", "OTURUMLAR"),
        "all" => ("ALL", "TÜMÜ"),
        "none_running" => ("NO AGENT IS RUNNING", "ÇALIŞAN AJAN YOK"),
        "none_running_sub" => ("START claude, codex OR opencode IN A TERMINAL", "BİR TERMİNALDE claude, codex YA DA opencode BAŞLAT"),
        "working" => ("WORKING", "ÇALIŞIYOR"),
        "idle" => ("IDLE", "BOŞTA"),
        "attention" => ("NEEDS YOU", "SENİ BEKLİYOR"),
        "focus" => ("FOCUS", "ODAKLA"),
        "open_session" => ("OPEN SESSION", "OTURUMU AÇ"),
        "in_tmux" => ("IN TMUX", "TMUX İÇİNDE"),
        "no_window" => ("NO WINDOW", "PENCERE YOK"),
        "shell" => ("OS SHELL", "OS KABUĞU"),
        "today" => ("TODAY", "BUGÜN"),
        "yesterday" => ("YESTERDAY", "DÜN"),
        "filter" => ("FILTER", "SÜZGEÇ"),
        "hint" => ("TYPE TO FILTER · TAB HARNESS", "YAZARAK SÜZ · TAB İLE ARAÇ SEÇ"),
        "scanning" => ("SCANNING…", "TARANIYOR…"),
        "no_match" => ("NOTHING MATCHES", "EŞLEŞEN YOK"),
        "no_sessions" => ("NO SESSIONS YET", "HENÜZ OTURUM YOK"),
        "no_sessions_any" => ("NO AGENT SESSIONS ON THIS MACHINE YET", "BU MAKİNEDE HENÜZ AJAN OTURUMU YOK"),
        "not_installed" => ("NOT INSTALLED", "KURULU DEĞİL"),
        "missing_claude" => ("no ~/.claude/projects and no claude on PATH", "~/.claude/projects yok, PATH'te claude yok"),
        "missing_codex" => ("no ~/.codex/sessions and no codex on PATH", "~/.codex/sessions yok, PATH'te codex yok"),
        "missing_opencode" => ("no ~/.local/share/opencode and no opencode on PATH", "~/.local/share/opencode yok, PATH'te opencode yok"),
        "msgs" => ("MSG", "MESAJ"),
        "os_title" => ("The OS agent's conversation", "OS ajanının konuşması"),
        // Reader
        "reader" => ("TRANSCRIPT", "DÖKÜM"),
        "esc" => ("ESC CLOSE", "ESC KAPAT"),
        "resume" => ("RESUME IN TERMINAL", "TERMİNALDE SÜRDÜR"),
        "copy_id" => ("COPY ID", "KİMLİĞİ KOPYALA"),
        "open_folder" => ("OPEN FOLDER", "KLASÖRÜ AÇ"),
        "ask" => ("ASK OS AGENT ABOUT THIS", "OS AJANINA BUNU SOR"),
        "you" => ("YOU", "SEN"),
        "agent" => ("AGENT", "AJAN"),
        "reading" => ("READING…", "OKUNUYOR…"),
        "empty_transcript" => ("NO MESSAGES", "MESAJ YOK"),
        "head_cut" => ("EARLIER MESSAGES NOT SHOWN", "ÖNCEKİ MESAJLAR GÖSTERİLMİYOR"),
        "compacted" => ("CONTEXT COMPACTED", "BAĞLAM SIKIŞTIRILDI"),
        "api_error" => ("API ERROR", "API HATASI"),
        "auth_error" => ("SIGN-IN FAILED", "OTURUM AÇILAMADI"),
        "output_length" => ("REPLY TOO LONG", "YANIT ÇOK UZUN"),
        "context_overflow" => ("CONTEXT FULL", "BAĞLAM DOLU"),
        "rate_limit" => ("RATE LIMITED", "HIZ SINIRI"),
        "aborted" => ("ABORTED", "İPTAL EDİLDİ"),
        "error" => ("ERROR", "HATA"),
        "skipped" => ("LARGE MESSAGE SKIPPED", "BÜYÜK MESAJ ATLANDI"),
        "read_failed" => ("COULD NOT READ THIS TRANSCRIPT", "BU DÖKÜM OKUNAMADI"),
        "os_event" => ("OS EVENT", "OS OLAYI"),
        "os_heartbeat" => ("OS HEARTBEAT", "OS NABZI"),
        "os_brief" => ("OS BRIEFING", "OS TANITIMI"),
        "shell_input" => ("SHELL", "KABUK"),
        "tools" => ("TOOLS", "ARAÇ"),
        "failed_n" => ("FAILED", "HATALI"),
        "close" => ("CLOSE", "KAPAT"),
        // Composer
        "composer_ph" => ("MESSAGE THE OS AGENT", "OS AJANINA YAZ"),
        "send" => ("SEND", "GÖNDER"),
        "send_failed" => ("COULD NOT SEND", "GÖNDERİLEMEDİ"),
        "queued" => ("QUEUED", "SIRADA"),
        "resume_hint" => ("CONTINUE THIS SESSION IN ITS OWN TERMINAL — RESUME", "BU OTURUMA KENDİ TERMİNALİNDE DEVAM ET — SÜRDÜR"),
        "os_earlier_hint" => ("AN EARLIER OS AGENT SESSION — READ ONLY", "ÖNCEKİ BİR OS AJANI OTURUMU — SALT OKUNUR"),
        "picker_hint" => ("TAB OPEN · ENTER PICK · ESC CLOSE", "TAB AÇ · ENTER SEÇ · ESC KAPAT"),
        "picker_empty" => ("NOTHING MATCHES", "EŞLEŞEN YOK"),
        // Key feedback (the pressed key itself says what happened)
        "copied_key" => ("COPIED ✓", "KOPYALANDI ✓"),
        "sent_key" => ("SENT ✓", "GÖNDERİLDİ ✓"),
        "opened_key" => ("OPENED ✓", "AÇILDI ✓"),
        "focused_key" => ("FOCUSED ✓", "ODAKLANDI ✓"),
        "failed" => ("FAILED", "BAŞARISIZ"),
        // Why a key is disabled
        "why_shell" => ("OS SHELL OWNS THIS SESSION", "BU OTURUM OS KABUĞUNUN"),
        "why_folder" => ("FOLDER NOT ON THIS MACHINE", "KLASÖR BU MAKİNEDE YOK"),
        "why_program" => ("NOT ON PATH", "PATH'TE YOK"),
        "why_id" => ("UNSAFE SESSION ID", "GÜVENSİZ OTURUM KİMLİĞİ"),
        "checking" => ("CHECKING…", "DENETLENİYOR…"),
        "shown" => ("SHOWN", "GÖSTERİLEN"),
        "up" => ("UP", "SÜRE"),
        "pid" => ("PID", "PID"),
        "unknown_dir" => ("FOLDER NOT ON THIS MACHINE", "KLASÖR BU MAKİNEDE YOK"),
        // Status
        "copied" => ("ID COPIED", "KİMLİK KOPYALANDI"),
        "sent" => ("SENT TO THE OS AGENT", "OS AJANINA GÖNDERİLDİ"),
        "opening" => ("OPENING", "AÇILIYOR"),
        "focused" => ("FOCUSED", "ODAKLANDI"),
        "cant_focus" => ("WINDOW NOT FOUND", "PENCERE BULUNAMADI"),
        "cant_resume" => ("CAN'T RESUME HERE", "BURADA SÜRDÜRÜLEMEZ"),
        _ => (key, key),
    };
    match lang() {
        Lang::En => en,
        Lang::Tr => tr,
    }
}

/// Short month name for day headers.
pub fn month(m: u32) -> &'static str {
    const EN: [&str; 12] = ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"];
    const TR: [&str; 12] = ["OCA", "ŞUB", "MAR", "NİS", "MAY", "HAZ", "TEM", "AĞU", "EYL", "EKİ", "KAS", "ARA"];
    let i = (m.clamp(1, 12) - 1) as usize;
    if lang() == Lang::Tr { TR[i] } else { EN[i] }
}

/// Compact age: "NOW", "5 MIN", "3 H", "2 D" (tr: "ŞİMDİ", "5 DK", "3 SA", "2 G").
pub fn age(ms: i64) -> String {
    let s = (ms / 1000).max(0);
    let tr = lang() == Lang::Tr;
    match s {
        0..=59 => (if tr { "ŞİMDİ" } else { "NOW" }).to_string(),
        60..=3599 => format!("{} {}", s / 60, if tr { "DK" } else { "MIN" }),
        3600..=86399 => format!("{} {}", s / 3600, if tr { "SA" } else { "H" }),
        _ => format!("{} {}", s / 86400, if tr { "G" } else { "D" }),
    }
}
