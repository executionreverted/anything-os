//! The launcher's verbs: a query that starts with a known verb ("open ", "play ", "send ", "resize ")
//! narrows the results to the groups that verb can act on, and names the action of the DO row. The
//! verb counts once a space follows it, so "play" alone still finds an app called Play. Verbs are read
//! in English and Turkish whatever the UI language.
use os_ui::icons::Icon;
use std::path::Path;

/// A group of launcher results, in the order they are listed.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) enum Group {
    Apps,
    Windows,
    Files,
    People,
    Settings,
}

impl Group {
    /// The i18n key of the group's small-caps header.
    pub fn title_key(self) -> &'static str {
        match self {
            Group::Apps => "verb_g_apps",
            Group::Windows => "verb_g_windows",
            Group::Files => "verb_g_files",
            Group::People => "verb_g_people",
            Group::Settings => "verb_g_settings",
        }
    }
}

/// What files a verb takes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum FileKind {
    Any,
    /// Audio and video.
    Media,
    /// Images, documents and text: what one views or edits.
    Viewable,
}

const AUDIO: &[&str] = &["mp3", "flac", "ogg", "opus", "wav", "m4a", "aac", "wma"];
const VIDEO: &[&str] = &["mp4", "mkv", "webm", "mov", "avi", "m4v", "wmv"];
const VIEWABLE: &[&str] = &[
    "png", "jpg", "jpeg", "webp", "gif", "svg", "bmp", "tiff", "pdf", "txt", "md", "log", "json", "toml", "yaml", "yml", "csv", "rs", "py", "js", "ts", "html", "css", "sh",
    "odt", "docx", "xlsx", "pptx", "epub",
];

impl FileKind {
    /// Whether a file (or a folder, `dir`) is something this kind takes.
    pub fn takes(self, path: &Path, dir: bool) -> bool {
        let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
        match self {
            FileKind::Any => true,
            FileKind::Media => !dir && (AUDIO.contains(&ext.as_str()) || VIDEO.contains(&ext.as_str())),
            FileKind::Viewable => !dir && VIEWABLE.contains(&ext.as_str()),
        }
    }
}

/// What Enter on a result does under a verb.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Act {
    /// Opens or starts the result here (an app, a file, a settings page, a window brought forward).
    Open,
    /// The agent does it, with the result as context (send it, resize that window).
    Agent,
}

pub(crate) struct Verb {
    /// A stable id ("open", "play"...).
    pub id: &'static str,
    /// The words that name it, lowercase.
    words: &'static [&'static str],
    /// The groups it lists, in order.
    pub groups: &'static [Group],
    pub files: FileKind,
    pub act: Act,
    /// The i18n key of the DO row's action ("Open {}", "Play {}").
    pub do_key: &'static str,
}

pub(crate) const VERBS: &[Verb] = &[
    Verb { id: "open", words: &["open", "launch", "start", "run", "aç", "başlat", "çalıştır"], groups: &[Group::Apps, Group::Files, Group::Settings], files: FileKind::Any, act: Act::Open, do_key: "verb_do_open" },
    Verb { id: "find", words: &["find", "search", "locate", "where", "bul", "ara"], groups: &[Group::Files], files: FileKind::Any, act: Act::Open, do_key: "verb_do_find" },
    Verb { id: "play", words: &["play", "listen", "watch", "çal", "oynat", "dinle", "izle"], groups: &[Group::Files], files: FileKind::Media, act: Act::Open, do_key: "verb_do_play" },
    Verb { id: "view", words: &["view", "show", "preview", "edit", "göster", "düzenle"], groups: &[Group::Files], files: FileKind::Viewable, act: Act::Open, do_key: "verb_do_view" },
    Verb { id: "send", words: &["send", "mail", "email", "share", "message", "gönder", "paylaş", "yolla"], groups: &[Group::People, Group::Files], files: FileKind::Any, act: Act::Agent, do_key: "verb_do_send" },
    Verb { id: "focus", words: &["focus", "switch", "go", "odakla", "geç"], groups: &[Group::Windows], files: FileKind::Any, act: Act::Open, do_key: "verb_do_focus" },
    Verb {
        id: "window",
        words: &["resize", "move", "close", "maximize", "minimize", "tile", "boyutlandır", "taşı", "kapat", "büyüt", "küçült"],
        groups: &[Group::Windows],
        files: FileKind::Any,
        act: Act::Agent,
        do_key: "verb_do_window",
    },
    Verb { id: "set", words: &["set", "turn", "change", "enable", "disable", "toggle", "ayarla", "değiştir"], groups: &[Group::Settings], files: FileKind::Any, act: Act::Open, do_key: "verb_do_set" },
];

/// A settings page the launcher lists: the os-settings section id (`os-settings <id>` opens it), the
/// i18n key of its title, its icon and the words that find it (the same as os-settings' own search).
pub(crate) struct Setting {
    pub id: &'static str,
    pub key: &'static str,
    pub icon: Icon,
    pub words: &'static str,
}

pub(crate) const SETTINGS: &[Setting] = &[
    Setting { id: "network", key: "verb_set_network", icon: Icon::Wifi, words: "internet wifi wi-fi wlan ethernet ip dns ssh firewall kablosuz internet güvenlik duvarı" },
    Setting { id: "bluetooth", key: "verb_set_bluetooth", icon: Icon::Bluetooth, words: "bt wireless headphones kulaklık eşle" },
    Setting { id: "display", key: "verb_set_display", icon: Icon::Desktop, words: "monitor screen resolution night light ekran monitör çözünürlük gece ışığı" },
    Setting { id: "sound", key: "verb_set_sound", icon: Icon::Volume, words: "audio volume speaker microphone ses hoparlör mikrofon" },
    Setting { id: "uisounds", key: "verb_set_uisounds", icon: Icon::Music, words: "ui sounds clicks feedback arayüz sesleri tık" },
    Setting { id: "appearance", key: "verb_set_appearance", icon: Icon::Palette, words: "look theme style font görünüm tema yazı tipi" },
    Setting { id: "input", key: "verb_set_input", icon: Icon::Keyboard, words: "keyboard mouse touchpad pointer klavye fare dokunmatik" },
    Setting { id: "shortcuts", key: "verb_set_shortcuts", icon: Icon::Keyboard, words: "keyboard shortcuts hotkeys keybindings binds keys combination klavye kısayolları kısayol tuşlar tuş ataması" },
    Setting { id: "power", key: "verb_set_power", icon: Icon::Power, words: "battery brightness sleep lock idle güç pil parlaklık uyku kilit" },
    Setting { id: "notifications", key: "verb_set_notifications", icon: Icon::Bell, words: "alerts bell dnd bildirim uyarı zil" },
    Setting { id: "datetime", key: "verb_set_datetime", icon: Icon::Clock, words: "clock time zone date saat tarih saat dilimi" },
    Setting { id: "language", key: "verb_set_language", icon: Icon::Languages, words: "locale language dil türkçe english" },
    Setting { id: "apps", key: "verb_set_apps", icon: Icon::AppWindow, words: "default applications open with mime varsayılan uygulamalar birlikte aç" },
    Setting { id: "workspaces", key: "verb_set_workspaces", icon: Icon::Grid, words: "intent work focus fun çalışma alanları" },
    Setting { id: "agent", key: "verb_set_agent", icon: Icon::Sparkles, words: "ai assistant model harness llm yapay zeka asistan" },
    Setting { id: "memory", key: "verb_set_memory", icon: Icon::ScrollText, words: "remember recall forget facts preferences plans reminders people projects hatırla hafıza unut bilgi tercih plan hatırlatma kişi proje" },
    Setting { id: "automations", key: "verb_set_automations", icon: Icon::Clock, words: "rules automation automate triggers schedule every when routine otomasyon kural otomatik tetikleyici zamanlama her rutin" },
    Setting { id: "collections", key: "verb_set_collections", icon: Icon::Database, words: "collections records data tables expenses lists tiles koleksiyon kayıt veri tablo harcama liste" },
    Setting { id: "permissions", key: "verb_set_permissions", icon: Icon::Shield, words: "approvals grants allow security izin onay güvenlik" },
    Setting { id: "user", key: "verb_set_user", icon: Icon::User, words: "account password login kullanıcı hesap şifre parola" },
    Setting { id: "data", key: "verb_set_data", icon: Icon::Database, words: "storage attic artifacts disk clipboard privacy desktop cleanup depolama çatı pano gizlilik masaüstü temizlik" },
    Setting { id: "updates", key: "verb_set_updates", icon: Icon::Refresh, words: "upgrade pacman packages os release version rollback güncelleme paket sürüm geri al" },
    Setting { id: "installed", key: "verb_set_installed", icon: Icon::Package, words: "installed apps extensions add-ons plugins programs eklentiler yüklü uygulamalar eklenti program" },
    Setting { id: "about", key: "verb_set_about", icon: Icon::Info, words: "system info version hardware sistem bilgi donanım" },
];

/// The groups listed without a verb.
pub(crate) const DEFAULT_GROUPS: &[Group] = &[Group::Apps, Group::Files, Group::Settings];

/// Splits a query into its verb and the rest ("play  daft punk" → play, "daft punk"). A verb counts only
/// with a space after it; the rest may be empty ("open " lists everything open can act on).
pub(crate) fn parse(query: &str) -> (Option<&'static Verb>, &str) {
    let q = query.trim_start();
    let Some((first, rest)) = q.split_once(char::is_whitespace) else { return (None, q) };
    let first = first.to_lowercase();
    match VERBS.iter().find(|v| v.words.contains(&first.as_str())) {
        Some(v) => (Some(v), rest.trim()),
        None => (None, q),
    }
}

/// The groups shown for a verb (or none), less those with no source (`people`: a contacts source).
pub(crate) fn groups(verb: Option<&Verb>, people: bool) -> Vec<Group> {
    let all = verb.map_or(DEFAULT_GROUPS, |v| v.groups);
    all.iter().copied().filter(|g| *g != Group::People || people).collect()
}

/// Whether a file shows under a verb.
pub(crate) fn takes_file(verb: Option<&Verb>, path: &Path, dir: bool) -> bool {
    verb.map_or(true, |v| v.files.takes(path, dir))
}

/// The verb the word names, if any (for the footer's and the DO row's label).
pub(crate) fn by_word(word: &str) -> Option<&'static Verb> {
    let w = word.to_lowercase();
    VERBS.iter().find(|v| v.words.contains(&w.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_verb_needs_a_space_after_it() {
        assert_eq!(parse("play daft punk").0.map(|v| v.id), Some("play"));
        assert_eq!(parse("play daft punk").1, "daft punk");
        assert_eq!(parse("play").0.map(|v| v.id), None);
        assert_eq!(parse("play").1, "play");
        assert_eq!(parse("Open ").0.map(|v| v.id), Some("open"));
        assert_eq!(parse("open ").1, "");
        assert_eq!(parse("  resize   firefox ").1, "firefox");
        assert_eq!(parse("firefox nightly").0.map(|v| v.id), None);
        assert_eq!(parse("firefox nightly").1, "firefox nightly");
        assert_eq!(parse("gönder rapor").0.map(|v| v.id), Some("send"));
        assert_eq!(parse("kapat terminal").0.map(|v| v.id), Some("window"));
    }

    #[test]
    fn verbs_narrow_the_groups() {
        assert_eq!(groups(None, false), [Group::Apps, Group::Files, Group::Settings]);
        assert_eq!(groups(parse("open x").0, false), [Group::Apps, Group::Files, Group::Settings]);
        assert_eq!(groups(parse("play x").0, false), [Group::Files]);
        assert_eq!(groups(parse("find x").0, false), [Group::Files]);
        assert_eq!(groups(parse("resize x").0, false), [Group::Windows]);
        assert_eq!(groups(parse("focus x").0, false), [Group::Windows]);
        assert_eq!(groups(parse("set x").0, false), [Group::Settings]);
        // People only with a contacts source.
        assert_eq!(groups(parse("send x").0, false), [Group::Files]);
        assert_eq!(groups(parse("send x").0, true), [Group::People, Group::Files]);
    }

    #[test]
    fn verbs_narrow_the_files() {
        let play = parse("play x").0;
        assert!(takes_file(play, Path::new("/m/song.FLAC"), false));
        assert!(takes_file(play, Path::new("/m/clip.mkv"), false));
        assert!(!takes_file(play, Path::new("/m/notes.txt"), false));
        assert!(!takes_file(play, Path::new("/m/Music"), true));
        let view = parse("view x").0;
        assert!(takes_file(view, Path::new("/d/report.pdf"), false));
        assert!(!takes_file(view, Path::new("/d/song.mp3"), false));
        assert!(takes_file(parse("open x").0, Path::new("/d/Music"), true));
        assert!(takes_file(None, Path::new("/d/anything.bin"), false));
    }

    #[test]
    fn what_enter_does_under_a_verb() {
        assert_eq!(parse("send x").0.map(|v| v.act), Some(Act::Agent));
        assert_eq!(parse("resize x").0.map(|v| v.act), Some(Act::Agent));
        assert_eq!(parse("open x").0.map(|v| v.act), Some(Act::Open));
        assert_eq!(by_word("PLAY").map(|v| v.id), Some("play"));
    }
}
