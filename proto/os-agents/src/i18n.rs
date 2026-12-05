//! UI string table. Code is English; every user-visible string goes through `t(key)`.
//! Strings are stored in sentence case per language. Identifiers
//! (tool names, folders, models) are shown as written, or with `os_ui::sentence`.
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
        "agents" => ("Agents", "Ajanlar"),
        "overview" => ("Overview", "Genel bakış"),
        "sessions_h" => ("Sessions", "Oturumlar"),
        "live" => ("Live", "Canlı"),
        "harnesses" => ("Harnesses", "Araçlar"),
        "os_agent" => ("OS agent", "OS ajanı"),
        "new_session" => ("New session", "Yeni oturum"),
        "new_session_title" => ("New session", "Yeni oturum"),
        "refresh_tip" => ("Refresh  CTRL+R", "Yenile  CTRL+R"),
        "search_tip" => ("Search  CTRL+F", "Ara  CTRL+F"),
        "refreshing" => ("Refreshing", "Yenileniyor"),
        "keys_hint_1" => ("CTRL+N new   CTRL+F search", "CTRL+N yeni   CTRL+F ara"),
        "keys_hint_2" => ("TAB next page   ESC back", "TAB sonraki sayfa   ESC geri"),
        "scanning" => ("Scanning…", "Taranıyor…"),
        "failed" => ("Failed", "Başarısız"),
        "cancel" => ("Cancel", "Vazgeç"),
        "close" => ("Close", "Kapat"),
        "start" => ("Start", "Başlat"),
        // Overview and accounts
        "signed_in" => ("Signed in", "Oturum açık"),
        "api_key" => ("API key", "API anahtarı"),
        "not_signed_in" => ("Not signed in", "Oturum açılmamış"),
        "signin_expired" => ("Sign-in expired", "Oturumun süresi doldu"),
        "free_models" => ("Free models only", "Yalnızca ücretsiz modeller"),
        "sign_in" => ("Sign in", "Oturum aç"),
        "sign_in_tip" => ("Sign in in a terminal", "Terminalde oturum aç"),
        "signin_opened" => ("Sign-in opened in a terminal", "Oturum açma terminalde açıldı"),
        // The sign-in sheet ({} is the harness's name)
        "signin_title" => ("Sign in to {}", "{} oturumu aç"),
        "signin_starting" => ("Starting the sign-in…", "Oturum açma başlatılıyor…"),
        "signin_browser" => ("Finish signing in in your browser", "Oturum açmayı tarayıcında tamamla"),
        "signin_browser_note" => ("The page opened in your browser. This closes by itself once you are signed in.", "Sayfa tarayıcında açıldı. Oturum açınca bu pencere kendiliğinden kapanır."),
        "signin_link" => ("Sign-in link", "Oturum açma bağlantısı"),
        "copy_link" => ("Copy link", "Bağlantıyı kopyala"),
        "open_again" => ("Open again", "Yeniden aç"),
        "link_copied" => ("Link copied", "Bağlantı kopyalandı"),
        "signin_code" => ("Code from the page", "Sayfadaki kod"),
        "code_ph" => ("Paste the code, then press Enter", "Kodu yapıştır, sonra Enter'a bas"),
        "signin_checking" => ("Checking the code…", "Kod denetleniyor…"),
        "signin_code_retry" => ("That code was not accepted. Paste it again.", "Bu kod kabul edilmedi. Yeniden yapıştır."),
        "signin_failed" => ("The sign-in did not finish", "Oturum açma tamamlanmadı"),
        "signin_no_start" => ("The sign-in could not start", "Oturum açma başlatılamadı"),
        "try_terminal" => ("Try in terminal", "Terminalde dene"),
        "signed_in_to" => ("Signed in to {}", "{} oturumu açıldı"),
        "signin_checking_state" => ("Checking the sign-in", "Oturum denetleniyor"),
        "not_installed" => ("Not installed", "Kurulu değil"),
        "today" => ("Today", "Bugün"),
        "yesterday" => ("Yesterday", "Dün"),
        "days_14" => ("Last 14 days", "Son 14 gün"),
        "usage_14" => ("Usage, last 14 days", "Kullanım, son 14 gün"),
        "tokens" => ("tokens", "token"),
        "no_usage" => ("No usage", "Kullanım yok"),
        "recent" => ("Recent", "Son oturumlar"),
        "context" => ("Context", "Bağlam"),
        "session_cost" => ("Session", "Oturum"),
        "last_turn" => ("Last turn", "Son tur"),
        "os_no_live" => ("No live os session", "Canlı os oturumu yok"),
        "no_plan_windows" => ("Pay as you go, no plan windows", "Kullandıkça öde, plan penceresi yok"),
        "win_5h" => ("5-hour window", "5 saatlik pencere"),
        "win_week" => ("Week", "Hafta"),
        "win_week_opus" => ("Week, opus", "Hafta, opus"),
        "win_week_sonnet" => ("Week, sonnet", "Hafta, sonnet"),
        "resets_in" => ("Resets in", "Sıfırlanmasına"),
        "unit_d" => ("d", "g"),
        "unit_h" => ("h", "sa"),
        "unit_m" => ("m", "dk"),
        "unit_days" => ("days", "gün"),
        "unit_hours" => ("hours", "saat"),
        "limits_wait" => ("Plan usage is read when this page is open.", "Plan kullanımı bu sayfa açıkken okunur."),
        "limits_signin" => ("Sign in to see the plan's usage windows.", "Planın kullanım pencerelerini görmek için oturum aç."),
        "limits_expired" => ("The sign-in expired. Run Claude Code once to renew it.", "Oturumun süresi doldu. Yenilemek için Claude Code'u bir kez çalıştır."),
        "limits_offline" => ("Plan usage could not be fetched (offline?).", "Plan kullanımı alınamadı (çevrimdışı mı?)."),
        "limits_denied" => ("The usage service refused this sign-in.", "Kullanım servisi bu oturumu reddetti."),
        "limits_unknown" => ("Plan usage is not available.", "Plan kullanımı alınamıyor."),
        "limits_codex_none" => ("Plan windows show up after the next Codex turn.", "Plan pencereleri bir sonraki Codex turundan sonra görünür."),
        // Sessions
        "search_ph" => ("Search sessions", "Oturumlarda ara"),
        "all_projects" => ("All projects", "Tüm projeler"),
        "no_match" => ("Nothing matches", "Eşleşen yok"),
        "no_sessions" => ("No sessions yet", "Henüz oturum yok"),
        "no_sessions_any" => ("No agent sessions on this machine yet", "Bu makinede henüz ajan oturumu yok"),
        "new_hint" => ("CTRL+N starts one", "CTRL+N ile başlat"),
        "missing_claude" => ("no ~/.claude/projects and no claude on PATH", "~/.claude/projects yok, PATH'te claude yok"),
        "missing_codex" => ("no ~/.codex/sessions and no codex on PATH", "~/.codex/sessions yok, PATH'te codex yok"),
        "missing_opencode" => ("no ~/.local/share/opencode and no opencode on PATH", "~/.local/share/opencode yok, PATH'te opencode yok"),
        "msgs" => ("msg", "mesaj"),
        "os_title" => ("The OS agent's conversation", "OS ajanının konuşması"),
        "open_to_export" => ("Open a session to export it", "Dışa aktarmak için bir oturum aç"),
        // Live
        "running_now" => ("Running now", "Şu an çalışanlar"),
        "live_keys" => ("ENTER open   f focus   del stop", "ENTER aç   f odakla   del durdur"),
        "none_running" => ("No agent is running", "Çalışan ajan yok"),
        "none_running_sub" => ("Start one with CTRL+N", "CTRL+N ile bir tane başlat"),
        "working" => ("Working", "Çalışıyor"),
        "idle" => ("Idle", "Boşta"),
        "attention" => ("Needs you", "Seni bekliyor"),
        "stopping" => ("Stopping", "Durduruluyor"),
        "focus" => ("Focus window", "Pencereye odaklan"),
        "focused_key" => ("Focused", "Odaklandı"),
        "open_session" => ("Open session", "Oturumu aç"),
        "in_tmux" => ("In tmux", "Tmux içinde"),
        "in_app" => ("In this app", "Bu uygulamada"),
        "no_window" => ("No window", "Pencere yok"),
        "shell" => ("Os shell", "Os kabuğu"),
        "pid" => ("Pid", "Pıd"),
        // Bays (os-bay)
        "bays" => ("Bays", "Bölmeler"),
        "bay_ready" => ("Ready", "Hazır"),
        "bay_running" => ("Running", "Çalışıyor"),
        "bay_frozen" => ("Frozen", "Donduruldu"),
        "bay_landed" => ("Landed", "Teslim edildi"),
        "bay_closed" => ("Closed", "Kapandı"),
        "bay_procs" => ("processes", "süreç"),
        "bay_terminal" => ("Terminal in bay", "Bölmede terminal"),
        "bay_diff" => ("Show diff", "Farkı göster"),
        "bay_land" => ("LAND AS BRANCH bay/NAME", "bay/AD DALI OLARAK TESLİM ET"),
        "bay_discard" => ("Discard", "At"),
        "discard_bay_q" => ("Discard this bay?", "Bu bölme atılsın mı?"),
        "discard_bay_note" => ("Stops every process in the bay and deletes its copy with any work not landed. This cannot be undone.", "Bölmedeki tüm süreçleri durdurur, kopyasını teslim edilmemiş işle birlikte siler. Geri alınamaz."),
        "bay_landed_msg" => ("Landed as a branch in the repo", "Repoda dal olarak teslim edildi"),
        "bay_no_changes" => ("The bay has no changes", "Bölmede değişiklik yok"),
        "bay_discarded" => ("Bay discarded", "Bölme atıldı"),
        "stop" => ("Stop", "Durdur"),
        "kill" => ("Kill", "Zorla kapat"),
        "stop_sent" => ("Stop sent", "Durdurma gönderildi"),
        "killed" => ("Killed", "Kapatıldı"),
        // Reader
        "resume" => ("Resume in terminal", "Terminalde sürdür"),
        "copy_id" => ("Copy ID", "Kimliği kopyala"),
        "open_folder" => ("Open folder", "Klasörü aç"),
        "ask" => ("Ask the os agent about this", "Os ajanına bunu sor"),
        "rename" => ("Rename  f2", "Yeniden adlandır  f2"),
        "export" => ("Export as markdown  CTRL+E", "Markdown olarak dışa aktar  CTRL+E"),
        "delete" => ("Delete", "Sil"),
        "exported" => ("Saved to", "Kaydedildi:"),
        "you" => ("You", "Sen"),
        "reading" => ("Reading…", "Okunuyor…"),
        "empty_transcript" => ("No messages yet", "Henüz mesaj yok"),
        "head_cut" => ("Earlier messages not shown", "Önceki mesajlar gösterilmiyor"),
        "compacted" => ("Context compacted", "Bağlam sıkıştırıldı"),
        "api_error" => ("API error", "API hatası"),
        "auth_error" => ("Sign-in failed", "Oturum açılamadı"),
        "output_length" => ("Reply too long", "Yanıt çok uzun"),
        "context_overflow" => ("Context full", "Bağlam dolu"),
        "rate_limit" => ("Rate limited", "Hız sınırı"),
        "aborted" => ("Stopped", "Durduruldu"),
        "refused" => ("The model refused", "Model reddetti"),
        "turn_limit" => ("Turn limit reached", "Tur sınırına ulaşıldı"),
        "error" => ("Error", "Hata"),
        "skipped" => ("Large message skipped", "Büyük mesaj atlandı"),
        "read_failed" => ("Could not read this transcript", "Bu döküm okunamadı"),
        "os_event" => ("Os event", "Os olayı"),
        "os_heartbeat" => ("Os heartbeat", "Os nabzı"),
        "os_brief" => ("Os briefing", "Os tanıtımı"),
        "shell_input" => ("Shell", "Kabuk"),
        "tools" => ("Tools", "Araç"),
        "failed_n" => ("Failed", "Hatalı"),
        "checking" => ("Checking…", "Denetleniyor…"),
        // Why a key is off
        "why_shell" => ("The os shell owns this session", "Bu oturum os kabuğunun"),
        "why_folder" => ("Folder not on this machine", "Klasör bu makinede yok"),
        "why_program" => ("Not on path", "Path'te yok"),
        "why_id" => ("Unsafe session ID", "Güvensiz oturum kimliği"),
        "why_running" => ("Running right now", "Şu an çalışıyor"),
        // Composer and chat
        "composer_ph" => ("Write a message, @ attaches a file", "Bir mesaj yaz, @ dosya ekler"),
        "send" => ("Send", "Gönder"),
        "send_failed" => ("Could not send", "Gönderilemedi"),
        "queued" => ("Queued", "Sırada"),
        "attach" => ("Attach a file", "Dosya ekle"),
        "see_files" => ("See the attached files.", "Ekli dosyalara bak."),
        "resume_hint" => ("Resume it in a terminal", "Terminalde sürdür"),
        "running_hint" => ("Running in a terminal, write to it there", "Bir terminalde çalışıyor, oradan yaz"),
        "os_earlier_hint" => ("An earlier os agent session, read only", "Önceki bir os ajanı oturumu, salt okunur"),
        "picker_hint" => ("TAB open   ENTER pick   ESC close", "TAB aç   ENTER seç   ESC kapat"),
        "picker_empty" => ("Nothing matches", "Eşleşen yok"),
        "chat_starting" => ("Starting the agent…", "Ajan başlatılıyor…"),
        "chat_loading" => ("Loading the session…", "Oturum yükleniyor…"),
        "chat_wait" => ("The agent is still busy", "Ajan hÂlÂ meşgul"),
        "chat_failed" => ("The agent could not start", "Ajan başlatılamadı"),
        "needs_signin" => ("The agent needs a sign-in", "Ajan oturum açılmasını istiyor"),
        "agent_exited" => ("The agent exited", "Ajan kapandı"),
        "no_load" => ("This agent cannot continue old sessions", "Bu ajan eski oturumları sürdüremiyor"),
        "an_action" => ("An action", "Bir işlem"),
        "allow_q" => ("Allow?", "İzin verilsin mi?"),
        "allow_once" => ("Allow once", "Bir kez izin ver"),
        "allow_kind" => ("Allow this kind", "Bu türe izin ver"),
        "allow_all" => ("Allow all", "Hepsine izin ver"),
        "deny" => ("Deny", "Reddet"),
        // Sheets
        "harness" => ("Harness", "Araç"),
        "folder" => ("Folder", "Klasör"),
        "folder_ph" => ("~/projects/app", "~/projeler/uygulama"),
        "model_opt" => ("Model, optional", "Model, isteğe bağlı"),
        "model_ph" => ("The harness's default", "Aracın varsayılanı"),
        "run_where" => ("Run", "Çalıştır"),
        "in_this_app" => ("In this app", "Bu uygulamada"),
        "in_terminal" => ("In a terminal", "Terminalde"),
        "no_acp" => ("No ACP agent for this harness, it runs in a terminal", "Bu araç için ACP ajanı yok, terminalde çalışır"),
        "sheet_keys" => ("TAB next   ENTER start", "TAB sonraki   ENTER başlat"),
        "bad_model" => ("That model name is not safe", "Bu model adı güvenli değil"),
        "terminal_opened" => ("Started in a terminal", "Terminalde başlatıldı"),
        "rename_title" => ("Rename session", "Oturumu yeniden adlandır"),
        "rename_ph" => ("A name for this session", "Bu oturum için bir ad"),
        "rename_note" => ("The name is kept in this app; the harness's files stay as they are.", "Ad bu uygulamada tutulur; aracın dosyaları değişmez."),
        "renamed" => ("Renamed", "Yeniden adlandırıldı"),
        "delete_q" => ("Delete this session?", "Bu oturum silinsin mi?"),
        "delete_note" => ("Its transcript is removed from the harness's files. This cannot be undone.", "Dökümü aracın dosyalarından silinir. Bu geri alınamaz."),
        "deleted" => ("Deleted", "Silindi"),
        "delete_failed" => ("Could not delete", "Silinemedi"),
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
    const EN: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    const TR: [&str; 12] = ["Oca", "Şub", "Mar", "Nis", "May", "Haz", "Tem", "Ağu", "Eyl", "Eki", "Kas", "Ara"];
    let i = (m.clamp(1, 12) - 1) as usize;
    if lang() == Lang::Tr { TR[i] } else { EN[i] }
}

/// Compact age: "now", "5 min", "3 h", "2 d" (tr: "şimdi", "5 dk", "3 sa", "2 g").
pub fn age(ms: i64) -> String {
    let s = (ms / 1000).max(0);
    let tr = lang() == Lang::Tr;
    match s {
        0..=59 => (if tr { "şimdi" } else { "now" }).to_string(),
        60..=3599 => format!("{} {}", s / 60, if tr { "dk" } else { "min" }),
        3600..=86399 => format!("{} {}", s / 3600, if tr { "sa" } else { "h" }),
        _ => format!("{} {}", s / 86400, if tr { "g" } else { "d" }),
    }
}
