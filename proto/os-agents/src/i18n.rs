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
        // App shell
        "agents" => ("AGENTS", "AJANLAR"),
        "overview" => ("Overview", "Genel bakış"),
        "sessions_h" => ("Sessions", "Oturumlar"),
        "live" => ("Live", "Canlı"),
        "harnesses" => ("HARNESSES", "ARAÇLAR"),
        "os_agent" => ("OS agent", "OS ajanı"),
        "new_session" => ("NEW SESSION", "YENİ OTURUM"),
        "new_session_title" => ("New session", "Yeni oturum"),
        "refresh_tip" => ("REFRESH  CTRL+R", "YENİLE  CTRL+R"),
        "search_tip" => ("SEARCH  CTRL+F", "ARA  CTRL+F"),
        "refreshing" => ("REFRESHING", "YENİLENİYOR"),
        "keys_hint_1" => ("CTRL+N NEW   CTRL+F SEARCH", "CTRL+N YENİ   CTRL+F ARA"),
        "keys_hint_2" => ("TAB NEXT PAGE   ESC BACK", "TAB SONRAKİ SAYFA   ESC GERİ"),
        "scanning" => ("SCANNING…", "TARANIYOR…"),
        "failed" => ("FAILED", "BAŞARISIZ"),
        "cancel" => ("CANCEL", "VAZGEÇ"),
        "close" => ("CLOSE", "KAPAT"),
        "start" => ("START", "BAŞLAT"),
        // Overview and accounts
        "signed_in" => ("SIGNED IN", "OTURUM AÇIK"),
        "api_key" => ("API KEY", "API ANAHTARI"),
        "not_signed_in" => ("NOT SIGNED IN", "OTURUM AÇILMAMIŞ"),
        "signin_expired" => ("SIGN-IN EXPIRED", "OTURUMUN SÜRESİ DOLDU"),
        "free_models" => ("FREE MODELS ONLY", "YALNIZCA ÜCRETSİZ MODELLER"),
        "sign_in" => ("SIGN IN", "OTURUM AÇ"),
        "sign_in_tip" => ("SIGN IN IN A TERMINAL", "TERMİNALDE OTURUM AÇ"),
        "signin_opened" => ("SIGN-IN OPENED IN A TERMINAL", "OTURUM AÇMA TERMİNALDE AÇILDI"),
        "not_installed" => ("NOT INSTALLED", "KURULU DEĞİL"),
        "today" => ("TODAY", "BUGÜN"),
        "yesterday" => ("YESTERDAY", "DÜN"),
        "days_14" => ("LAST 14 DAYS", "SON 14 GÜN"),
        "usage_14" => ("USAGE, LAST 14 DAYS", "KULLANIM, SON 14 GÜN"),
        "tokens" => ("TOKENS", "TOKEN"),
        "no_usage" => ("NO USAGE", "KULLANIM YOK"),
        "recent" => ("RECENT", "SON OTURUMLAR"),
        "context" => ("CONTEXT", "BAĞLAM"),
        "session_cost" => ("SESSION", "OTURUM"),
        "last_turn" => ("LAST TURN", "SON TUR"),
        "os_no_live" => ("NO LIVE OS SESSION", "CANLI OS OTURUMU YOK"),
        "no_plan_windows" => ("PAY AS YOU GO, NO PLAN WINDOWS", "KULLANDIKÇA ÖDE, PLAN PENCERESİ YOK"),
        "win_5h" => ("5-HOUR WINDOW", "5 SAATLİK PENCERE"),
        "win_week" => ("WEEK", "HAFTA"),
        "win_week_opus" => ("WEEK, OPUS", "HAFTA, OPUS"),
        "win_week_sonnet" => ("WEEK, SONNET", "HAFTA, SONNET"),
        "resets_in" => ("RESETS IN", "SIFIRLANMASINA"),
        "unit_d" => ("D", "G"),
        "unit_h" => ("H", "SA"),
        "unit_m" => ("M", "DK"),
        "unit_days" => ("DAYS", "GÜN"),
        "unit_hours" => ("HOURS", "SAAT"),
        "limits_wait" => ("Plan usage is read when this page is open.", "Plan kullanımı bu sayfa açıkken okunur."),
        "limits_signin" => ("Sign in to see the plan's usage windows.", "Planın kullanım pencerelerini görmek için oturum aç."),
        "limits_expired" => ("The sign-in expired. Run Claude Code once to renew it.", "Oturumun süresi doldu. Yenilemek için Claude Code'u bir kez çalıştır."),
        "limits_offline" => ("Plan usage could not be fetched (offline?).", "Plan kullanımı alınamadı (çevrimdışı mı?)."),
        "limits_denied" => ("The usage service refused this sign-in.", "Kullanım servisi bu oturumu reddetti."),
        "limits_unknown" => ("Plan usage is not available.", "Plan kullanımı alınamıyor."),
        "limits_codex_none" => ("Plan windows show up after the next Codex turn.", "Plan pencereleri bir sonraki Codex turundan sonra görünür."),
        // Sessions
        "search_ph" => ("SEARCH SESSIONS", "OTURUMLARDA ARA"),
        "all_projects" => ("ALL PROJECTS", "TÜM PROJELER"),
        "no_match" => ("NOTHING MATCHES", "EŞLEŞEN YOK"),
        "no_sessions" => ("NO SESSIONS YET", "HENÜZ OTURUM YOK"),
        "no_sessions_any" => ("NO AGENT SESSIONS ON THIS MACHINE YET", "BU MAKİNEDE HENÜZ AJAN OTURUMU YOK"),
        "new_hint" => ("CTRL+N STARTS ONE", "CTRL+N İLE BAŞLAT"),
        "missing_claude" => ("no ~/.claude/projects and no claude on PATH", "~/.claude/projects yok, PATH'te claude yok"),
        "missing_codex" => ("no ~/.codex/sessions and no codex on PATH", "~/.codex/sessions yok, PATH'te codex yok"),
        "missing_opencode" => ("no ~/.local/share/opencode and no opencode on PATH", "~/.local/share/opencode yok, PATH'te opencode yok"),
        "msgs" => ("MSG", "MESAJ"),
        "os_title" => ("The OS agent's conversation", "OS ajanının konuşması"),
        "open_to_export" => ("OPEN A SESSION TO EXPORT IT", "DIŞA AKTARMAK İÇİN BİR OTURUM AÇ"),
        // Live
        "running_now" => ("RUNNING NOW", "ŞU AN ÇALIŞANLAR"),
        "live_keys" => ("ENTER OPEN   F FOCUS   DEL STOP", "ENTER AÇ   F ODAKLA   DEL DURDUR"),
        "none_running" => ("NO AGENT IS RUNNING", "ÇALIŞAN AJAN YOK"),
        "none_running_sub" => ("START ONE WITH CTRL+N", "CTRL+N İLE BİR TANE BAŞLAT"),
        "working" => ("WORKING", "ÇALIŞIYOR"),
        "idle" => ("IDLE", "BOŞTA"),
        "attention" => ("NEEDS YOU", "SENİ BEKLİYOR"),
        "stopping" => ("STOPPING", "DURDURULUYOR"),
        "focus" => ("FOCUS WINDOW", "PENCEREYE ODAKLAN"),
        "focused_key" => ("FOCUSED", "ODAKLANDI"),
        "open_session" => ("OPEN SESSION", "OTURUMU AÇ"),
        "in_tmux" => ("IN TMUX", "TMUX İÇİNDE"),
        "in_app" => ("IN THIS APP", "BU UYGULAMADA"),
        "no_window" => ("NO WINDOW", "PENCERE YOK"),
        "shell" => ("OS SHELL", "OS KABUĞU"),
        "pid" => ("PID", "PID"),
        // Bays (os-bay)
        "bays" => ("BAYS", "BÖLMELER"),
        "bay_ready" => ("READY", "HAZIR"),
        "bay_running" => ("RUNNING", "ÇALIŞIYOR"),
        "bay_frozen" => ("FROZEN", "DONDURULDU"),
        "bay_landed" => ("LANDED", "TESLİM EDİLDİ"),
        "bay_closed" => ("CLOSED", "KAPANDI"),
        "bay_procs" => ("PROC", "SÜREÇ"),
        "bay_terminal" => ("TERMINAL IN BAY", "BÖLMEDE TERMİNAL"),
        "bay_diff" => ("SHOW DIFF", "FARKI GÖSTER"),
        "bay_land" => ("LAND AS BRANCH bay/NAME", "bay/AD DALI OLARAK TESLİM ET"),
        "bay_discard" => ("DISCARD", "AT"),
        "discard_bay_q" => ("Discard this bay?", "Bu bölme atılsın mı?"),
        "discard_bay_note" => ("Stops every process in the bay and deletes its copy with any work not landed. This cannot be undone.", "Bölmedeki tüm süreçleri durdurur, kopyasını teslim edilmemiş işle birlikte siler. Geri alınamaz."),
        "bay_landed_msg" => ("LANDED AS A BRANCH IN THE REPO", "REPODA DAL OLARAK TESLİM EDİLDİ"),
        "bay_no_changes" => ("THE BAY HAS NO CHANGES", "BÖLMEDE DEĞİŞİKLİK YOK"),
        "bay_discarded" => ("BAY DISCARDED", "BÖLME ATILDI"),
        "stop" => ("STOP", "DURDUR"),
        "kill" => ("KILL", "ZORLA KAPAT"),
        "stop_sent" => ("STOP SENT", "DURDURMA GÖNDERİLDİ"),
        "killed" => ("KILLED", "KAPATILDI"),
        // Reader
        "resume" => ("RESUME IN TERMINAL", "TERMİNALDE SÜRDÜR"),
        "copy_id" => ("COPY ID", "KİMLİĞİ KOPYALA"),
        "open_folder" => ("OPEN FOLDER", "KLASÖRÜ AÇ"),
        "ask" => ("ASK THE OS AGENT ABOUT THIS", "OS AJANINA BUNU SOR"),
        "rename" => ("RENAME  F2", "YENİDEN ADLANDIR  F2"),
        "export" => ("EXPORT AS MARKDOWN  CTRL+E", "MARKDOWN OLARAK DIŞA AKTAR  CTRL+E"),
        "delete" => ("DELETE", "SİL"),
        "exported" => ("SAVED TO", "KAYDEDİLDİ:"),
        "you" => ("YOU", "SEN"),
        "reading" => ("READING…", "OKUNUYOR…"),
        "empty_transcript" => ("NO MESSAGES YET", "HENÜZ MESAJ YOK"),
        "head_cut" => ("EARLIER MESSAGES NOT SHOWN", "ÖNCEKİ MESAJLAR GÖSTERİLMİYOR"),
        "compacted" => ("CONTEXT COMPACTED", "BAĞLAM SIKIŞTIRILDI"),
        "api_error" => ("API ERROR", "API HATASI"),
        "auth_error" => ("SIGN-IN FAILED", "OTURUM AÇILAMADI"),
        "output_length" => ("REPLY TOO LONG", "YANIT ÇOK UZUN"),
        "context_overflow" => ("CONTEXT FULL", "BAĞLAM DOLU"),
        "rate_limit" => ("RATE LIMITED", "HIZ SINIRI"),
        "aborted" => ("STOPPED", "DURDURULDU"),
        "refused" => ("THE MODEL REFUSED", "MODEL REDDETTİ"),
        "turn_limit" => ("TURN LIMIT REACHED", "TUR SINIRINA ULAŞILDI"),
        "error" => ("ERROR", "HATA"),
        "skipped" => ("LARGE MESSAGE SKIPPED", "BÜYÜK MESAJ ATLANDI"),
        "read_failed" => ("COULD NOT READ THIS TRANSCRIPT", "BU DÖKÜM OKUNAMADI"),
        "os_event" => ("OS EVENT", "OS OLAYI"),
        "os_heartbeat" => ("OS HEARTBEAT", "OS NABZI"),
        "os_brief" => ("OS BRIEFING", "OS TANITIMI"),
        "shell_input" => ("SHELL", "KABUK"),
        "tools" => ("TOOLS", "ARAÇ"),
        "failed_n" => ("FAILED", "HATALI"),
        "checking" => ("CHECKING…", "DENETLENİYOR…"),
        // Why a key is off
        "why_shell" => ("THE OS SHELL OWNS THIS SESSION", "BU OTURUM OS KABUĞUNUN"),
        "why_folder" => ("FOLDER NOT ON THIS MACHINE", "KLASÖR BU MAKİNEDE YOK"),
        "why_program" => ("NOT ON PATH", "PATH'TE YOK"),
        "why_id" => ("UNSAFE SESSION ID", "GÜVENSİZ OTURUM KİMLİĞİ"),
        "why_running" => ("RUNNING RIGHT NOW", "ŞU AN ÇALIŞIYOR"),
        // Composer and chat
        "composer_ph" => ("WRITE A MESSAGE, @ ATTACHES A FILE", "BİR MESAJ YAZ, @ DOSYA EKLER"),
        "send" => ("SEND", "GÖNDER"),
        "send_failed" => ("COULD NOT SEND", "GÖNDERİLEMEDİ"),
        "queued" => ("QUEUED", "SIRADA"),
        "attach" => ("ATTACH A FILE", "DOSYA EKLE"),
        "see_files" => ("See the attached files.", "Ekli dosyalara bak."),
        "resume_hint" => ("RESUME IT IN A TERMINAL", "TERMİNALDE SÜRDÜR"),
        "running_hint" => ("RUNNING IN A TERMINAL, WRITE TO IT THERE", "BİR TERMİNALDE ÇALIŞIYOR, ORADAN YAZ"),
        "os_earlier_hint" => ("AN EARLIER OS AGENT SESSION, READ ONLY", "ÖNCEKİ BİR OS AJANI OTURUMU, SALT OKUNUR"),
        "picker_hint" => ("TAB OPEN   ENTER PICK   ESC CLOSE", "TAB AÇ   ENTER SEÇ   ESC KAPAT"),
        "picker_empty" => ("NOTHING MATCHES", "EŞLEŞEN YOK"),
        "chat_starting" => ("STARTING THE AGENT…", "AJAN BAŞLATILIYOR…"),
        "chat_loading" => ("LOADING THE SESSION…", "OTURUM YÜKLENİYOR…"),
        "chat_wait" => ("THE AGENT IS STILL BUSY", "AJAN HÂLÂ MEŞGUL"),
        "chat_failed" => ("THE AGENT COULD NOT START", "AJAN BAŞLATILAMADI"),
        "needs_signin" => ("THE AGENT NEEDS A SIGN-IN", "AJAN OTURUM AÇILMASINI İSTİYOR"),
        "agent_exited" => ("THE AGENT EXITED", "AJAN KAPANDI"),
        "no_load" => ("THIS AGENT CANNOT CONTINUE OLD SESSIONS", "BU AJAN ESKİ OTURUMLARI SÜRDÜREMİYOR"),
        "an_action" => ("An action", "Bir işlem"),
        "allow_q" => ("ALLOW?", "İZİN VERİLSİN Mİ?"),
        "allow_once" => ("ALLOW ONCE", "BİR KEZ İZİN VER"),
        "allow_kind" => ("ALLOW THIS KIND", "BU TÜRE İZİN VER"),
        "allow_all" => ("ALLOW ALL", "HEPSİNE İZİN VER"),
        "deny" => ("DENY", "REDDET"),
        // Sheets
        "harness" => ("HARNESS", "ARAÇ"),
        "folder" => ("FOLDER", "KLASÖR"),
        "folder_ph" => ("~/PROJECTS/APP", "~/PROJELER/UYGULAMA"),
        "model_opt" => ("MODEL, OPTIONAL", "MODEL, İSTEĞE BAĞLI"),
        "model_ph" => ("THE HARNESS'S DEFAULT", "ARACIN VARSAYILANI"),
        "run_where" => ("RUN", "ÇALIŞTIR"),
        "in_this_app" => ("IN THIS APP", "BU UYGULAMADA"),
        "in_terminal" => ("IN A TERMINAL", "TERMİNALDE"),
        "no_acp" => ("NO ACP AGENT FOR THIS HARNESS, IT RUNS IN A TERMINAL", "BU ARAÇ İÇİN ACP AJANI YOK, TERMİNALDE ÇALIŞIR"),
        "sheet_keys" => ("TAB NEXT   ENTER START", "TAB SONRAKİ   ENTER BAŞLAT"),
        "bad_model" => ("THAT MODEL NAME IS NOT SAFE", "BU MODEL ADI GÜVENLİ DEĞİL"),
        "terminal_opened" => ("STARTED IN A TERMINAL", "TERMİNALDE BAŞLATILDI"),
        "rename_title" => ("Rename session", "Oturumu yeniden adlandır"),
        "rename_ph" => ("A NAME FOR THIS SESSION", "BU OTURUM İÇİN BİR AD"),
        "rename_note" => ("THE NAME IS KEPT IN THIS APP; THE HARNESS'S FILES STAY AS THEY ARE.", "AD BU UYGULAMADA TUTULUR; ARACIN DOSYALARI DEĞİŞMEZ."),
        "renamed" => ("RENAMED", "YENİDEN ADLANDIRILDI"),
        "delete_q" => ("Delete this session?", "Bu oturum silinsin mi?"),
        "delete_note" => ("Its transcript is removed from the harness's files. This cannot be undone.", "Dökümü aracın dosyalarından silinir. Bu geri alınamaz."),
        "deleted" => ("DELETED", "SİLİNDİ"),
        "delete_failed" => ("COULD NOT DELETE", "SİLİNEMEDİ"),
        "stop_q" => ("Stop this agent?", "Bu ajan durdurulsun mu?"),
        "stop_note" => ("It is asked to exit; work in progress may be lost.", "Kapanması istenir; süren iş kaybolabilir."),
        "kill_q" => ("Kill this agent?", "Bu ajan zorla kapatılsın mı?"),
        "kill_note" => ("It did not exit when asked. Killing it ends it at once.", "İstendiğinde kapanmadı. Zorla kapatmak onu hemen bitirir."),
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
