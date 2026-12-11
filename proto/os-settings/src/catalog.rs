//! What can be found: the sections (the keys on the home grid) and every setting in them, with search
//! words in English and Turkish. Search matches both languages whatever the UI language is, folds
//! Turkish letters (ı/i/İ, ş, ğ, ü, ö, ç) and accents, and ranks label hits above keyword hits.
use crate::i18n;
use os_ui::icons::Icon;

pub struct Section {
    pub id: &'static str,
    /// i18n key of the title.
    pub title: &'static str,
    /// The key's icon on the home grid and in search results.
    pub icon: Icon,
    /// Extra search words (both languages).
    pub words: &'static str,
}

/// Home grid order: connectivity and output first, then look and input, then system and agent.
pub const SECTIONS: [Section; 25] = [
    Section { id: "network", title: "sec_network", icon: Icon::Wifi, words: "internet wifi wi-fi wlan ethernet ip dns ssh firewall kablosuz internet güvenlik duvarı" },
    Section { id: "bluetooth", title: "sec_bluetooth", icon: Icon::Bluetooth, words: "bt wireless headphones kulaklık eşle" },
    Section { id: "display", title: "sec_display", icon: Icon::Desktop, words: "monitor screen resolution night light ekran monitör çözünürlük gece ışığı" },
    Section { id: "sound", title: "sec_sound", icon: Icon::Volume, words: "audio volume speaker microphone ses hoparlör mikrofon" },
    Section { id: "uisounds", title: "sec_uisounds", icon: Icon::Music, words: "ui sounds clicks feedback arayüz sesleri tık" },
    Section { id: "appearance", title: "sec_appearance", icon: Icon::Palette, words: "look theme style font görünüm tema yazı tipi" },
    Section { id: "input", title: "sec_input", icon: Icon::Keyboard, words: "keyboard mouse touchpad pointer klavye fare dokunmatik" },
    Section { id: "shortcuts", title: "sec_shortcuts", icon: Icon::Keyboard, words: "keyboard shortcuts hotkeys keybindings binds keys combination klavye kısayolları kısayol tuşlar tuş ataması" },
    Section { id: "power", title: "sec_power", icon: Icon::Power, words: "battery brightness sleep lock idle güç pil parlaklık uyku kilit" },
    Section { id: "notifications", title: "sec_notifications", icon: Icon::Bell, words: "alerts bell dnd bildirim uyarı zil" },
    Section { id: "datetime", title: "sec_datetime", icon: Icon::Clock, words: "clock time zone date saat tarih saat dilimi" },
    Section { id: "calendar", title: "sec_calendar", icon: Icon::Calendar, words: "calendar caldav icloud fastmail nextcloud owncloud google events sync accounts agenda takvim etkinlik eşitle hesap ajanda" },
    Section { id: "language", title: "sec_language", icon: Icon::Languages, words: "locale language dil türkçe english" },
    Section { id: "apps", title: "sec_apps", icon: Icon::AppWindow, words: "default applications open with mime varsayılan uygulamalar birlikte aç" },
    Section { id: "workspaces", title: "sec_workspaces", icon: Icon::Grid, words: "intent work focus fun çalışma alanları" },
    Section { id: "agent", title: "sec_agent", icon: Icon::Sparkles, words: "ai assistant model harness llm yapay zeka asistan" },
    Section { id: "memory", title: "sec_memory", icon: Icon::ScrollText, words: "remember recall forget facts preferences plans reminders people projects hatırla hafıza unut bilgi tercih plan hatırlatma kişi proje" },
    Section { id: "automations", title: "sec_automations", icon: Icon::Clock, words: "rules automation automate triggers schedule every when routine otomasyon kural otomatik tetikleyici zamanlama her rutin" },
    Section { id: "collections", title: "sec_collections", icon: Icon::Database, words: "collections records data tables expenses lists tiles koleksiyon kayıt veri tablo harcama liste" },
    Section { id: "permissions", title: "sec_permissions", icon: Icon::Shield, words: "approvals grants allow security izin onay güvenlik" },
    Section { id: "user", title: "sec_user", icon: Icon::User, words: "account password login kullanıcı hesap şifre parola" },
    Section { id: "data", title: "sec_data", icon: Icon::Database, words: "storage attic artifacts disk clipboard privacy desktop cleanup depolama çatı pano gizlilik masaüstü temizlik" },
    Section { id: "updates", title: "sec_updates", icon: Icon::Refresh, words: "upgrade pacman packages os release version rollback güncelleme paket sürüm geri al" },
    Section { id: "installed", title: "sec_installed", icon: Icon::Package, words: "installed apps extensions add-ons plugins programs eklentiler yüklü uygulamalar eklenti program" },
    Section { id: "about", title: "sec_about", icon: Icon::Info, words: "system info version hardware sistem bilgi donanım" },
];

pub fn section_index(id: &str) -> Option<usize> {
    SECTIONS.iter().position(|s| s.id == id)
}

pub struct Item {
    pub id: &'static str,
    pub section: &'static str,
    /// i18n keys.
    pub label: &'static str,
    pub hint: &'static str,
    pub words: &'static str,
}

macro_rules! items {
    ($($id:literal, $sec:literal, $label:literal, $hint:literal, $words:literal;)*) => {
        &[$(Item { id: $id, section: $sec, label: $label, hint: $hint, words: $words }),*]
    };
}

/// Every setting. A section renders its generic rows from these ids; ids whose control is "open"
/// stand for a custom module (lists, pickers) and appear only in search.
pub const ITEMS: &[Item] = items![
    "wifi", "network", "l_wifi", "h_wifi", "wifi wireless radio kablosuz radyo";
    "wifi_networks", "network", "l_wifi_networks", "", "wifi ssid password connect hidden network şifre bağlan gizli ağ";
    "saved_networks", "network", "l_saved_networks", "", "forget known unut bilinen";
    "ssh_access", "network", "l_ssh_access", "h_ssh_access", "ssh remote login firewall ufw port uzaktan giriş güvenlik duvarı";
    "bt_power", "bluetooth", "l_bt_power", "", "on off aç kapat";
    "bt_visible", "bluetooth", "l_bt_visible", "h_bt_visible", "discoverable visible görünür";
    "bt_devices", "bluetooth", "l_bt_devices", "", "pair connect headphones speaker mouse eşle bağlan kulaklık";
    "display_mode", "display", "l_display_mode", "", "resolution refresh rate hz çözünürlük yenileme";
    "display_scale", "display", "l_display_scale", "", "ui scale zoom hidpi size ölçek büyüt boyut";
    "night_light", "display", "l_night_light", "h_night_light", "night shift blue light warm evening gece mavi ışık sıcak akşam";
    "night_temp", "display", "l_night_temp", "", "warmth temperature kelvin color sıcaklık renk";
    "night_start", "display", "l_night_start", "", "schedule sunset evening zamanlama gün batımı akşam";
    "night_end", "display", "l_night_end", "", "schedule sunrise morning zamanlama gün doğumu sabah";
    "volume", "sound", "l_volume", "", "loudness speaker output ses düzeyi hoparlör çıkış";
    "mute", "sound", "l_mute", "", "silence quiet sessiz";
    "mic", "sound", "l_mic", "", "microphone input level mikrofon giriş";
    "mic_mute", "sound", "l_mic_mute", "", "microphone off mikrofon kapat";
    "sound_devices", "sound", "l_sound_devices", "", "output input speakers headphones hdmi çıkış giriş hoparlör";
    "sound_apps", "sound", "l_sound_apps", "", "playing recording streams çalan kaydeden";
    "dictation", "sound", "l_dictation", "h_dictation", "dictation microphone speech to text voice typing whisper dikte mikrofon konuşma yazı ses";
    "dictation_language", "sound", "l_dictation_language", "h_dictation_language", "language speak auto detect english turkish chinese hindi spanish french arabic bengali portuguese russian urdu german japanese indonesian dil konuşma türkçe ingilizce";
    "dictation_models", "sound", "l_dictation_models", "h_dictation_models", "speech model whisper tiny base small medium large turbo download install remove offline konuşma modeli indir kur kaldır çevrimdışı";
    "dictation_custom", "sound", "l_dictation_custom", "h_dictation_custom", "custom own model file ggml bin whisper.cpp add path kendi model dosya ekle";
    "ui_sounds", "uisounds", "l_ui_sounds", "h_ui_sounds", "sound effects feedback ses efekt";
    "ui_sound_level", "uisounds", "l_ui_sound_level", "", "volume loudness ses düzeyi";
    "key_clicks", "uisounds", "l_key_clicks", "h_key_clicks", "typing keyboard click yazma klavye tık";
    "sound_preview", "uisounds", "l_sound_preview", "", "test listen dinle dene";
    "theme", "appearance", "l_theme", "h_theme", "colours colors light dark paper graphite signal renk açık koyu kağıt grafit sinyal";
    "theme_new", "appearance", "l_theme_new", "h_theme_new", "new custom own theme colours colors file copy yeni özel kendi tema renk dosya kopya";
    "theme_folder", "appearance", "l_theme_folder", "h_theme_folder", "themes folder custom own files temalar klasör özel kendi dosya";
    "performance", "appearance", "l_performance", "h_performance", "turbo fps speed fast old slow computer animation performans hız hızlı eski yavaş bilgisayar animasyon";
    "look", "appearance", "l_look", "h_look", "effects glass blur quality performance efekt cam kalite performans";
    "reduce_motion", "appearance", "l_reduce_motion", "h_reduce_motion", "animation accessibility animasyon erişilebilirlik";
    "transition_fx", "appearance", "l_transition_fx", "h_transition_fx", "effects transition dots ring prism animation efekt geçiş nokta halka animasyon";
    "backdrop_mode", "appearance", "l_backdrop_mode", "h_backdrop_mode", "backdrop wallpaper background desktop gradient aquarium fish jellyfish blob logo penguin dots stars constellations oscilloscope life contours map wave clock agent pulse arka plan duvar kağıdı masaüstü balık denizanası penguen nokta yıldız takımyıldız osiloskop hayat harita dalga saat ajan nabız";
    "backdrop_tone", "appearance", "l_backdrop_tone", "h_backdrop_tone", "backdrop tone light dark white black ground arka plan ton açık koyu beyaz siyah zemin";
    "backdrop_motion", "appearance", "l_backdrop_motion", "h_backdrop_motion", "backdrop animation speed movement arka plan hareket hız";
    "backdrop_palette", "appearance", "l_backdrop_palette", "h_backdrop_palette", "backdrop colours colors palette ocean rose sunset arka plan renk palet okyanus gül gün batımı";
    "dock_scale", "appearance", "l_dock_scale", "h_dock_scale", "dock size scale bigger smaller keys dock boyut büyüt küçült tuş";
    "companion", "appearance", "l_companion", "h_companion", "mascot character agent orb nib oru dock maskot karakter ajan";
    "companion_bubble", "appearance", "l_companion_bubble", "h_companion_bubble", "speech bubble reply balloon konuşma balonu yanıt";
    "bar_bluetooth", "appearance", "l_bar_bluetooth", "h_bar_bluetooth", "top bar module bluetooth headphones üst çubuk modül kulaklık";
    "bar_layout", "appearance", "l_bar_layout", "h_bar_layout", "top bar keyboard layout language üst çubuk klavye düzeni dil";
    "bar_privacy", "appearance", "l_bar_privacy", "h_bar_privacy", "top bar privacy microphone camera screen share indicator üst çubuk gizlilik mikrofon kamera ekran paylaşımı gösterge";
    "bar_updates", "appearance", "l_bar_updates", "h_bar_updates", "top bar updates release üst çubuk güncelleme sürüm";
    "bar_meter", "appearance", "l_bar_meter", "h_bar_meter", "top bar cpu ram memory system monitor usage üst çubuk işlemci bellek sistem izleyici kullanım";
    "bar_clipboard", "appearance", "l_bar_clipboard", "h_bar_clipboard", "top bar clipboard history paste üst çubuk pano geçmişi yapıştır";
    "bar_capture", "appearance", "l_bar_capture", "h_bar_capture", "top bar screenshot recording capture üst çubuk ekran görüntüsü kayıt yakala";
    "font_size", "appearance", "l_font_size", "h_font_size", "text size font yazı boyutu";
    "font_mono_size", "appearance", "l_font_mono_size", "", "monospace code terminal kod";
    "cursor_size", "appearance", "l_cursor_size", "", "pointer mouse işaretçi fare";
    "gaps_in", "appearance", "l_gaps_in", "", "window spacing pencere boşluk";
    "gaps_out", "appearance", "l_gaps_out", "", "window margin pencere kenar";
    "radius", "appearance", "l_radius", "", "corners rounding köşe yuvarlak";
    "border", "appearance", "l_border", "", "window outline pencere çerçeve";
    "window_opacity", "appearance", "l_window_opacity", "h_window_opacity", "transparency translucent glass see-through saydamlık şeffaf cam";
    "panel_opacity", "appearance", "l_panel_opacity", "h_panel_opacity", "panel dock bar menu transparency translucent see-through saydamlık şeffaf";
    "theme_reset", "appearance", "l_theme_reset", "h_theme_reset", "default restore varsayılan geri";
    "kb_layouts", "input", "l_kb_layouts", "", "keyboard language layout klavye düzeni q f";
    "kb_switch", "input", "l_kb_switch", "h_kb_switch", "switch layout shortcut düzen değiştir kısayol";
    "repeat_rate", "input", "l_repeat_rate", "", "keyboard repeat speed klavye tekrar hız";
    "repeat_delay", "input", "l_repeat_delay", "", "keyboard repeat delay klavye tekrar gecikme";
    "sensitivity", "input", "l_sensitivity", "", "mouse speed acceleration fare hız";
    "natural_scroll", "input", "l_natural_scroll", "h_natural_scroll", "mouse wheel reverse fare tekerlek ters";
    "tp_natural_scroll", "input", "l_tp_natural_scroll", "", "touchpad scroll reverse dokunmatik ters";
    "tap_to_click", "input", "l_tap_to_click", "", "touchpad tap dokunmatik dokun";
    "dwt", "input", "l_dwt", "", "touchpad typing palm dokunmatik yazarken";
    "shortcut_list", "shortcuts", "l_shortcut_list", "h_shortcut_list", "keyboard shortcuts hotkeys keys bindings record change klavye kısayol tuş atama kaydet değiştir";
    "shortcut_add", "shortcuts", "l_shortcut_add", "h_shortcut_add", "custom new command agent prompt os-ctl özel yeni komut ajan istem";
    "shortcuts_reset", "shortcuts", "l_shortcuts_reset", "h_shortcuts_reset", "keyboard shortcuts default restore klavye kısayol varsayılan geri yükle";
    "battery", "power", "l_battery", "", "charge charging şarj";
    "brightness", "power", "l_brightness", "", "screen backlight display dim bright ekran parlaklık arka ışık karart";
    "power_profile", "power", "l_power_profile", "h_power_profile", "performance balanced saver performans dengeli tasarruf";
    "charge_limit", "power", "l_charge_limit", "h_charge_limit", "battery health charge limit threshold 80 pil sağlık şarj sınır eşik";
    "battery_60hz", "power", "l_battery_60hz", "h_battery_60hz", "refresh rate hz screen battery yenileme hızı ekran pil";
    "idle_dim", "power", "l_idle_dim", "", "dim brightness backlight karart parlaklık";
    "idle_lock", "power", "l_idle_lock", "", "lock screen timeout kilit ekran süre";
    "idle_screen_off", "power", "l_idle_screen_off", "", "display sleep blank ekran uyku kapan";
    "idle_screen_off_battery", "power", "l_idle_screen_off_battery", "h_idle_screen_off_battery", "display sleep blank battery ekran uyku kapan pil";
    "idle_suspend", "power", "l_idle_suspend", "h_idle_suspend", "sleep suspend battery lid uyku askıya al pil kapak";
    "lock_now", "power", "l_lock_now", "", "lock screen kilitle";
    "dnd", "notifications", "l_dnd", "h_dnd", "do not disturb quiet focus rahatsız etme sessiz odak";
    "notif_dismiss", "notifications", "l_notif_dismiss", "", "clear dismiss history temizle kapat geçmiş";
    "focus_minutes", "notifications", "l_focus_minutes", "h_focus_minutes", "focus session timer deep work pomodoro length odak oturum zamanlayıcı süre";
    "focus_workspace", "notifications", "l_focus_workspace", "h_focus_workspace", "focus workspace switch odak çalışma alanı geç";
    "timezone", "datetime", "l_timezone", "", "zone region city bölge şehir";
    "ntp", "datetime", "l_ntp", "h_ntp", "automatic sync network time otomatik eşitle";
    "calendar_accounts", "calendar", "l_calendar_accounts", "", "caldav icloud fastmail nextcloud owncloud google connect account sync password app password bağla hesap eşitle şifre uygulama şifresi";
    "calendar_list", "calendar", "l_calendar_list", "", "calendars show hide default new events takvimler göster gizle varsayılan yeni etkinlik";
    "lang", "language", "l_lang", "h_lang", "english turkish türkçe ingilizce";
    "restart_shell", "language", "l_restart_shell", "h_restart_shell", "reload desktop yeniden başlat masaüstü";
    "app_browser", "apps", "l_app_browser", "", "web firefox internet tarayıcı";
    "app_image", "apps", "l_app_image", "", "pictures photos viewer resim fotoğraf görüntüleyici";
    "app_video", "apps", "l_app_video", "", "movies player film oynatıcı";
    "app_audio", "apps", "l_app_audio", "", "music player müzik oynatıcı";
    "app_pdf", "apps", "l_app_pdf", "", "documents reader belge okuyucu";
    "app_text", "apps", "l_app_text", "", "editor notes düzenleyici not";
    "app_folder", "apps", "l_app_folder", "", "files folders dosya klasör";
    "ws_list", "workspaces", "l_ws_list", "", "label brief hints urls apps refresh ad özet ipucu adres uygulama yenileme";
    "ws_prompts", "workspaces", "l_ws_prompts", "", "compose budget per day düzenleme günlük";
    "harness", "agent", "l_harness", "", "opencode claude codex";
    "agent_cmd", "agent", "l_agent_cmd", "", "acp command komut";
    "heartbeat", "agent", "l_heartbeat", "h_heartbeat", "interval review aralık";
    "heartbeat_edit", "agent", "l_heartbeat_edit", "h_heartbeat_edit", "heartbeat prompt instructions standing markdown talimat";
    "heartbeat_reset", "agent", "l_heartbeat_reset", "h_heartbeat_reset", "heartbeat prompt default restore varsayılan geri";
    "model_prefs", "agent", "l_model_prefs", "", "model thinking effort düşünme";
    "api_keys", "agent", "l_api_keys", "", "key token secret anthropic openai anahtar gizli";
    "providers", "agent", "l_providers", "", "provider fallback quota openrouter anthropic openai gemini ollama local llama sağlayıcı kota yedek yerel";
    "task_models", "agent", "l_task_models", "", "model task background heartbeat composer free görev arka plan ücretsiz";
    "restart_agent", "agent", "l_restart_agent", "", "reconnect yeniden bağlan";
    "memory_on", "memory", "l_memory_on", "h_memory_on", "remember agent memory on off hatırla ajan hafıza aç kapat";
    "memory_list", "memory", "l_memory_list", "", "memories facts preferences plans reminders pin edit forget search bilgiler tercihler planlar sabitle düzenle unut ara";
    "memory_clear", "memory", "l_memory_clear", "h_memory_clear", "forget everything delete all clear memories her şeyi unut hepsini sil temizle";
    "automations_list", "automations", "l_automations_list", "", "rules run now history on off delete kurallar şimdi çalıştır geçmiş aç kapat sil";
    "jobs_list", "automations", "l_jobs", "", "scheduled jobs prompt morning brief schedule cron daily limit zamanlanmış iş sabah özeti istem günlük sınır";
    "collections_list", "collections", "l_collections", "", "collections records tables schema fields delete koleksiyonlar kayıtlar tablolar alanlar sil";
    "approvals", "permissions", "l_approvals", "", "ask allow approve sor izin ver onayla";
    "forget_approvals", "permissions", "l_forget_approvals", "", "session reset oturum sıfırla";
    "agent_sudo", "permissions", "l_agent_sudo", "h_agent_sudo", "sudo root administrator admin no_new_privs yönetici";
    "grants", "permissions", "l_grants", "", "always allowed revoke her zaman geri al";
    "user_name", "user", "l_user_name", "", "name login ad giriş";
    "password", "user", "l_password", "h_password", "change passwd şifre parola değiştir";
    "attic_days", "data", "l_attic_days", "h_attic_days", "retention trash keep saklama çöp";
    "desktop_cleanup", "data", "l_desktop_cleanup", "h_desktop_cleanup", "desktop cleanup tiles unused stale pin attic masaüstü temizlik karo kullanılmayan sabitle çatı";
    "cleanup_days", "data", "l_cleanup_days", "", "desktop cleanup days custom masaüstü temizlik gün özel";
    "open_attic", "data", "l_open_attic", "", "trash discarded çöp atılan";
    "artifacts", "data", "l_artifacts", "", "files outputs dosyalar çıktılar";
    "clip_history", "data", "l_clip_history", "h_clip_history", "clipboard history copy paste privacy pano geçmiş kopyala yapıştır gizlilik";
    "clip_clear", "data", "l_clip_clear", "", "clipboard history forget delete pano geçmiş unut sil";
    "tl_record", "data", "l_tl_record", "h_tl_record", "timeline history activity journal record privacy pause recall zaman çizelgesi geçmiş etkinlik kayıt gizlilik duraklat";
    "tl_days", "data", "l_tl_days", "", "timeline retention keep days zaman çizelgesi saklama gün";
    "tl_exclude", "data", "l_tl_exclude", "h_tl_exclude", "timeline exclude apps titles private password zaman çizelgesi hariç uygulama başlık gizli parola";
    "tl_day", "data", "l_tl_day", "", "timeline day zaman çizelgesi gün";
    "tl_delete_day", "data", "l_tl_delete_day", "", "timeline delete day forget zaman çizelgesi gün sil unut";
    "tl_delete_all", "data", "l_tl_delete_all", "", "timeline delete all forget erase zaman çizelgesi tümünü sil unut";
    "snapshots", "data", "l_snapshots", "", "snapshot snapper backup restore rollback undo yedek geri yükle anlık görüntü";
    "updates_check", "updates", "l_updates_check", "h_updates_check", "check pending kontrol bekleyen";
    "updates_run", "updates", "l_updates_run", "h_updates_run", "upgrade install yükselt kur";
    "upd_version", "updates", "l_upd_version", "h_upd_version", "os version release sürüm";
    "upd_check", "updates", "l_upd_check", "h_upd_check", "check github release new kontrol yeni sürüm";
    "upd_install", "updates", "l_upd_install", "h_upd_install", "install upgrade kur yükselt";
    "upd_when", "updates", "l_upd_when", "", "restart now later yeniden başlat şimdi sonra";
    "upd_channel", "updates", "l_upd_channel", "h_upd_channel", "beta stable channel kanal kararlı";
    "upd_auto", "updates", "l_upd_auto", "h_upd_auto", "daily automatic check günlük otomatik denetim";
    "upd_rollback", "updates", "l_upd_rollback", "h_upd_rollback", "rollback undo previous version geri al önceki sürüm";
    "hostname", "about", "l_hostname", "", "computer name makine adı";
    "kernel", "about", "l_kernel", "", "linux version sürüm";
    "cpu", "about", "l_cpu", "", "processor işlemci";
    "memory", "about", "l_memory", "", "ram bellek";
    "gpu", "about", "l_gpu", "", "graphics card ekran kartı";
    "uptime", "about", "l_uptime", "", "running since açık kalma";
    "run_setup", "about", "l_run_setup", "h_run_setup", "onboarding first run setup welcome tour kurulum ilk açılış tanıtım";
];

pub fn item(id: &str) -> Option<&'static Item> {
    ITEMS.iter().find(|i| i.id == id)
}

/// Lowercase with Turkish letters and accents folded to ASCII ("Işık" → "isik", "AĞ" → "ag").
pub fn fold(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'ı' | 'î' | 'ï' | 'í' | 'ì' => 'i',
            'ş' => 's',
            'ğ' => 'g',
            'ü' | 'û' | 'ú' | 'ù' => 'u',
            'ö' | 'ô' | 'ó' | 'ò' => 'o',
            'ç' => 'c',
            'â' | 'á' | 'à' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            // The combining dot of "İ".to_lowercase() ("i̇").
            '\u{307}' => '\0',
            c => c,
        })
        .filter(|c| *c != '\0')
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    Section(usize),
    Item(usize),
    /// A section an installed app added (index into the `exts` given to `search`), and one of its rows.
    ExtSection(usize),
    ExtRow(usize, usize),
}

/// How well `token` matches `field`: 2 at a word start, 1 inside a word, 0 not at all.
fn token_score(field: &str, token: &str) -> u32 {
    let mut best = 0;
    for (i, _) in field.match_indices(token) {
        let start = i == 0 || !field[..i].chars().next_back().is_some_and(char::is_alphanumeric);
        best = best.max(if start { 2 } else { 1 });
    }
    best
}

/// Score of one candidate: every token must hit some field; labels weigh 3, words 2, the rest 1.
fn score(tokens: &[String], fields: &[(String, u32)]) -> u32 {
    let mut total = 0;
    for t in tokens {
        let best = fields.iter().map(|(f, w)| token_score(f, t) * w).max().unwrap_or(0);
        if best == 0 {
            return 0;
        }
        total += best;
    }
    total
}

fn both(key: &'static str) -> String {
    let (en, tr) = i18n::both(key);
    fold(&format!("{en} {tr}"))
}

/// Sections and settings matching `query`, best first (sections before settings on equal score), the
/// installed apps' sections (`exts`) and their rows among them.
pub fn search(query: &str, exts: &[os_setext::Ext]) -> Vec<Hit> {
    let tokens: Vec<String> = fold(query).split_whitespace().map(str::to_string).collect();
    if tokens.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<(u32, usize, Hit)> = Vec::new();
    for (i, s) in SECTIONS.iter().enumerate() {
        let fields = [(both(s.title), 3), (fold(s.words), 2)];
        let sc = score(&tokens, &fields);
        if sc > 0 {
            hits.push((sc + 1, i, Hit::Section(i)));
        }
    }
    for (i, it) in ITEMS.iter().enumerate() {
        let sec = SECTIONS.iter().find(|s| s.id == it.section).map(|s| both(s.title)).unwrap_or_default();
        let mut fields = vec![(both(it.label), 3), (fold(it.words), 2), (sec, 1)];
        if !it.hint.is_empty() {
            fields.push((both(it.hint), 1));
        }
        let sc = score(&tokens, &fields);
        if sc > 0 {
            hits.push((sc, SECTIONS.len() + i, Hit::Item(i)));
        }
    }
    let installed = both("sec_installed");
    let mut order = SECTIONS.len() + ITEMS.len();
    for (si, x) in exts.iter().enumerate() {
        let title = fold(&x.title.both());
        let sc = score(&tokens, &[(title.clone(), 3), (fold(&x.words), 2), (installed.clone(), 1)]);
        if sc > 0 {
            hits.push((sc + 1, order, Hit::ExtSection(si)));
        }
        order += 1;
        for (ri, r) in x.rows.iter().enumerate().filter(|(_, r)| !r.label.is_empty()) {
            let mut fields = vec![(fold(&r.label.both()), 3), (title.clone(), 1)];
            if !r.hint.is_empty() {
                fields.push((fold(&r.hint.both()), 1));
            }
            let sc = score(&tokens, &fields);
            if sc > 0 {
                hits.push((sc, order, Hit::ExtRow(si, ri)));
            }
            order += 1;
        }
    }
    hits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    hits.into_iter().map(|(_, _, h)| h).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folding_is_turkish_aware() {
        assert_eq!(fold("IŞIK"), "isik");
        assert_eq!(fold("İzin"), "izin");
        assert_eq!(fold("Ağ Güç Çözünürlük"), "ag guc cozunurluk");
    }

    #[test]
    fn every_item_has_a_section_and_labels() {
        for it in ITEMS {
            assert!(section_index(it.section).is_some(), "{}", it.id);
            assert!(i18n::has(it.label), "{} label", it.id);
            assert!(it.hint.is_empty() || i18n::has(it.hint), "{} hint", it.id);
        }
        for s in &SECTIONS {
            assert!(i18n::has(s.title), "{}", s.id);
        }
        let mut ids: Vec<&str> = ITEMS.iter().map(|i| i.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), ITEMS.len(), "duplicate item id");
    }

    #[test]
    fn finds_in_both_languages() {
        let first_item = |q: &str| {
            search(q, &[]).into_iter().find_map(|h| match h {
                Hit::Item(i) => Some(ITEMS[i].id),
                _ => None,
            })
        };
        assert_eq!(first_item("volume"), Some("volume"));
        assert_eq!(first_item("ses duzeyi"), Some("volume"));
        assert_eq!(first_item("rahatsız"), Some("dnd"));
        assert_eq!(first_item("RAHATSIZ"), Some("dnd"));
        assert_eq!(first_item("tap"), Some("tap_to_click"));
        assert_eq!(first_item("saat dilimi"), Some("timezone"));
        assert!(search("zzzz", &[]).is_empty());
        assert!(search("  ", &[]).is_empty());
        assert_eq!(search("wifi", &[]).first(), Some(&Hit::Section(0)));
    }

    #[test]
    fn finds_installed_sections_and_rows() {
        let env = os_setext::Env { home: "/home/u".into(), path: Vec::new() };
        let x = os_setext::parse(
            &serde_json::json!({"id": "mpv", "title": {"en": "Video player", "tr": "Video oynatıcı"}, "words": "mpv film", "rows": [
                {"key": "hwdec", "label": {"en": "Hardware decoding", "tr": "Donanım çözme"}, "type": "toggle", "file": "~/.config/mpv/mpv.conf", "field": "hwdec"}
            ]}),
            false,
            &env,
        )
        .unwrap();
        let exts = [x];
        assert_eq!(search("mpv", &exts).first(), Some(&Hit::ExtSection(0)));
        assert_eq!(search("oynatıcı", &exts).first(), Some(&Hit::ExtSection(0)));
        assert!(search("donanim", &exts).contains(&Hit::ExtRow(0, 0)));
        assert!(search("hardware decoding", &exts).first() == Some(&Hit::ExtRow(0, 0)));
    }
}
