//! The tile catalog: the widgets the shell's catalog panel offers (Super+T, the desktop's "New tile…").
//! Each entry is a kit (kits.rs, or a catalog widget in kits/gallery.rs) with the params it is added
//! with, its names and one line in both UI languages, its category, the grid sizes it is designed for
//! and the data its preview binds instead of running its source. Adding one is a `tile_kit` call the
//! shell makes itself: it expands locally, so no model is involved.
//!
//! `os-mcp catalog` prints every entry with its previews (the expanded, checked tile at each size and
//! the preview data), which the shell renders once with the real tile renderer.
//!
//! How to add an entry (and a kit for it): scratchpad mvp/catalog/HOWTO.md, and the tests below.
use crate::kits;
use crate::registry::{arg, object, ok, opt, Outcome, Tool};
use serde_json::{json, Value};

/// (id, English, Turkish), in the order the catalog lists them.
pub const CATEGORIES: &[(&str, &str, &str)] = &[
    ("time", "Time", "Zaman"),
    ("productivity", "Productivity", "Verimlilik"),
    ("system", "System", "Sistem"),
    ("media", "Media", "Medya"),
    ("health", "Health & habits", "Sağlık ve alışkanlıklar"),
    ("money", "Money", "Para"),
    ("weather", "Weather & world", "Hava ve dünya"),
    ("fun", "Fun & games", "Eğlence ve oyunlar"),
    ("developer", "Developer", "Geliştirici"),
    ("home", "Home", "Ev"),
    ("github", "GitHub", "GitHub"),
    ("agents", "AI agents", "Yapay zekâ ajanları"),
];

pub struct Entry {
    /// Unique in the catalog (several entries may share a kit with other params).
    pub id: &'static str,
    /// The kit's exact id.
    pub kit: &'static str,
    /// (English, Turkish).
    pub name: (&'static str, &'static str),
    /// One line, at most 60 characters: what it shows or does.
    pub about: (&'static str, &'static str),
    /// One of CATEGORIES' ids.
    pub category: &'static str,
    /// Grid sizes (tiles::SIZES) it is designed for, the default first. Each one must be filled by
    /// its content (the tests measure it): a larger size only when it shows more.
    pub sizes: &'static [&'static str],
    /// The params it is added with (`tr`: the UI is Turkish).
    pub params: fn(bool) -> Value,
    /// What its preview binds in place of its source: data shaped like the source's output (Null when
    /// the kit has no source).
    pub preview: fn(bool) -> Value,
    /// A coloured plate (os-ui plates.rs) the tile is added on, if any.
    pub plate: Option<&'static str>,
}

fn none(_: bool) -> Value {
    Value::Null
}

fn no_params(_: bool) -> Value {
    json!({})
}

pub const ENTRIES: &[Entry] = &[
    Entry {
        id: "today",
        kit: "today",
        name: ("Today", "Bugün"),
        about: ("The date, large, and the events and reminders ahead", "Büyük tarih, sıradaki etkinlikler ve hatırlatmalar"),
        category: "time",
        sizes: &["2x2", "4x2", "2x1"],
        params: no_params,
        preview: today_preview,
        plate: None,
    },
    Entry {
        id: "world-clocks",
        kit: "worldclock",
        name: ("World clocks", "Dünya saatleri"),
        about: ("The time in four cities", "Dört şehirde saat"),
        category: "time",
        sizes: &["2x2", "2x1"],
        params: clocks_params,
        preview: clocks_preview,
        plate: None,
    },
    Entry {
        id: "day-progress",
        kit: "progress",
        name: ("Day progress", "Gün ilerlemesi"),
        about: ("How much of today is gone, half an hour a dot", "Bugünün ne kadarı geçti, yarım saat bir nokta"),
        category: "time",
        sizes: &["2x1", "2x2"],
        params: |_| json!({ "span": "day" }),
        preview: |_| progress_preview(48, 29, "61.4", 9),
        plate: None,
    },
    Entry {
        id: "year-progress",
        kit: "progress",
        name: ("Year progress", "Yıl ilerlemesi"),
        about: ("The year so far, a week a dot", "Yılın geçen kısmı, bir hafta bir nokta"),
        category: "time",
        sizes: &["2x1", "2x2"],
        params: |_| json!({ "span": "year" }),
        preview: |_| progress_preview(52, 48, "92.6", 27),
        plate: None,
    },
    Entry {
        id: "countdown",
        kit: "until",
        name: ("Countdown", "Geri sayım"),
        about: ("Days and hours to a moment", "Bir ana kalan gün ve saat"),
        category: "time",
        sizes: &["2x2", "2x1", "1x1"],
        params: countdown_params,
        preview: none,
        plate: None,
    },
    Entry {
        id: "moon",
        kit: "moon",
        name: ("Moon phase", "Ay evresi"),
        about: ("Tonight's moon in dots and how much is lit", "Bu gecenin ayı noktalarla, ne kadarı aydınlık"),
        category: "weather",
        sizes: &["2x1", "2x2"],
        params: no_params,
        preview: |_| json!({ "lit": 68, "phase": 3, "age": 10, "disc": moon_disc(0.37) }),
        plate: None,
    },
    Entry {
        id: "weather",
        kit: "weather",
        name: ("Weather", "Hava durumu"),
        about: ("Now, today's range and the next hours", "Şimdi, bugünün aralığı ve sonraki saatler"),
        category: "weather",
        sizes: &["2x2", "2x1", "1x1", "3x2"],
        params: |tr| json!({ "lat": 41.01, "lon": 28.97, "place": if tr { "İstanbul" } else { "Istanbul" } }),
        preview: |_| weather_preview(),
        plate: Some("sky"),
    },
    Entry {
        id: "cpu",
        kit: "ring",
        name: ("CPU load", "İşlemci yükü"),
        about: ("The processor's load as a ring of dots", "İşlemci yükü bir nokta halkası olarak"),
        category: "system",
        sizes: &["2x1", "1x1", "2x2"],
        params: |_| json!({ "metric": "cpu" }),
        preview: |_| json!({ "v": 23, "history": [12, 18, 9, 31, 44, 27, 15, 22, 38, 51, 29, 17, 23, 19, 26, 33, 21, 14, 18, 23] }),
        plate: None,
    },
    Entry {
        id: "battery",
        kit: "ring",
        name: ("Battery", "Pil"),
        about: ("The battery's charge, its power and time left", "Pilin şarjı, güç kaynağı ve kalan süresi"),
        category: "system",
        sizes: &["2x1", "1x1"],
        params: |_| json!({ "metric": "battery" }),
        preview: |_| json!({ "v": 76, "status": "Discharging", "left": "3:12" }),
        plate: None,
    },
    Entry {
        id: "volume",
        kit: "volume",
        name: ("Volume", "Ses düzeyi"),
        about: ("Output volume as a dot column, with keys", "Çıkış sesi bir nokta sütunu olarak, tuşlarıyla"),
        category: "media",
        sizes: &["2x1", "1x1", "2x2"],
        params: no_params,
        preview: |_| json!({ "v": 45, "muted": false, "bar": (0..20).flat_map(|c| { let on = u8::from(45 > c * 5); [on, on] }).collect::<Vec<_>>() }),
        plate: None,
    },
    Entry {
        id: "launch",
        kit: "launch",
        name: ("Launch keys", "Başlatma tuşları"),
        about: ("Icon keys for apps and folders", "Uygulamalar ve klasörler için simge tuşları"),
        category: "productivity",
        sizes: &["2x1"],
        params: no_params,
        preview: none,
        plate: None,
    },
    Entry {
        id: "notepad",
        kit: "notes",
        name: ("Notepad", "Not defteri"),
        about: ("A page you write on in place, with Markdown", "Yerinde yazılan bir sayfa, Markdown ile"),
        category: "productivity",
        sizes: crate::kits::gallery::NOTEPAD_SIZES,
        params: no_params,
        preview: none,
        plate: Some("yellow"),
    },
    // The second brain: the notes vault (kits/notes.rs).
    Entry {
        id: "notes-recent",
        kit: "notesrecent",
        name: ("Recent notes", "Son notlar"),
        about: ("Your newest notes, searchable; a press opens one", "En yeni notların, aranabilir; basınca açılır"),
        category: "productivity",
        sizes: &["2x2", "2x1"],
        params: no_params,
        preview: kits::notes::recent_preview,
        plate: None,
    },
    Entry {
        id: "notes-daily",
        kit: "notesdaily",
        name: ("Daily note", "Günlük not"),
        about: ("Today's note: tick tasks, add a line", "Bugünün notu: görev işaretle, satır ekle"),
        category: "productivity",
        sizes: &["2x2", "2x1", "3x2"],
        params: no_params,
        preview: kits::notes::daily_preview,
        plate: None,
    },
    Entry {
        id: "notes-graph",
        kit: "notesgraph",
        name: ("Note graph", "Not grafiği"),
        about: ("How your notes link, in dots; a press opens one", "Notların bağları, noktalarla; basınca açılır"),
        category: "productivity",
        sizes: &["2x2", "2x1", "4x2"],
        params: no_params,
        preview: kits::notes::graph_preview,
        plate: None,
    },
    Entry {
        id: "week-progress",
        kit: "progress",
        name: ("Week progress", "Hafta ilerlemesi"),
        about: ("The week so far, six hours a dot", "Haftanın geçen kısmı, altı saat bir nokta"),
        category: "time",
        sizes: &["2x1", "2x2"],
        params: |_| json!({ "span": "week" }),
        preview: |_| progress_preview(28, 14, "53.0", 3),
        plate: None,
    },
    Entry {
        id: "month-progress",
        kit: "progress",
        name: ("Month progress", "Ay ilerlemesi"),
        about: ("The month so far, week by week", "Ayın geçen kısmı, hafta hafta"),
        category: "time",
        sizes: &["2x1", "2x2"],
        params: |_| json!({ "span": "month" }),
        preview: |_| progress_preview(31, 3, "12.0", 27),
        plate: None,
    },
    Entry {
        id: "stopwatch",
        kit: "timer",
        name: ("Stopwatch", "Kronometre"),
        about: ("Start, pause, laps and the time", "Başlat, duraklat, turlar ve süre"),
        category: "time",
        sizes: &["2x1", "2x2"],
        params: |_| json!({ "mode": "stopwatch" }),
        preview: none,
        plate: None,
    },
    Entry {
        id: "timer",
        kit: "timer",
        name: ("Timer", "Zamanlayıcı"),
        about: ("Ten minutes down to zero, then it tells you", "On dakika geri sayar, bitince haber verir"),
        category: "time",
        sizes: &["2x1", "2x2"],
        params: |_| json!({ "mode": "countdown", "minutes": 10 }),
        preview: none,
        plate: None,
    },
    Entry {
        id: "pomodoro",
        kit: "timer",
        name: ("Pomodoro", "Pomodoro"),
        about: ("Twenty-five minutes of focus, then a break", "Yirmi beş dakika odak, sonra mola"),
        category: "productivity",
        sizes: &["2x1", "2x2"],
        params: |_| json!({ "mode": "pomodoro", "minutes": 25 }),
        preview: none,
        plate: None,
    },
    Entry {
        id: "todo",
        kit: "tasks",
        name: ("To-do", "Yapılacaklar"),
        about: ("Add, tick and clear your tasks", "Görevlerini ekle, işaretle, sil"),
        category: "productivity",
        sizes: &["2x2", "2x1"],
        params: no_params,
        preview: none,
        plate: None,
    },
    Entry {
        id: "reading-list",
        kit: "reading",
        name: ("Reading list", "Okuma listesi"),
        about: ("Titles to read, ticked off when done", "Okunacak başlıklar, bitince işaretlenir"),
        category: "productivity",
        sizes: &["2x2", "2x1"],
        params: no_params,
        preview: none,
        plate: None,
    },
    Entry {
        id: "board",
        kit: "kanban",
        name: ("Board", "Pano"),
        about: ("Cards moving from to do to done", "Yapılacaktan bitene giden kartlar"),
        category: "productivity",
        sizes: &["3x2", "2x2", "2x1"],
        params: no_params,
        preview: none,
        plate: None,
    },
    Entry {
        id: "bookmarks",
        kit: "sites",
        name: ("Bookmarks", "Yer imleri"),
        about: ("Icon keys that open your sites", "Sitelerini açan simge tuşları"),
        category: "productivity",
        sizes: &["2x1"],
        params: no_params,
        preview: none,
        plate: None,
    },
    Entry {
        id: "units",
        kit: "converter",
        name: ("Unit converter", "Birim çevirici"),
        about: ("Type a number, pick the units, read the result", "Sayı yaz, birimi seç, sonucu oku"),
        category: "productivity",
        sizes: &["2x2", "2x1"],
        params: no_params,
        preview: none,
        plate: None,
    },
    Entry {
        id: "habits",
        kit: "habits",
        name: ("Habits", "Alışkanlıklar"),
        about: ("One press marks a habit done; streaks and today", "Tek dokunuşla işaretle; seriler ve bugün"),
        category: "health",
        sizes: &["2x2", "2x1"],
        params: |_| json!({ "habits": ["Water", "Walk", "Read"] }),
        preview: none,
        plate: None,
    },
    Entry {
        id: "water",
        kit: "tally",
        name: ("Water", "Su"),
        about: ("Glasses today against a goal of eight", "Bugünkü bardaklar, hedef sekiz"),
        category: "health",
        sizes: &["2x1", "2x2"],
        params: |tr| json!({ "label": if tr { "Su" } else { "Water" }, "goal": 8 }),
        preview: none,
        plate: None,
    },
    Entry {
        id: "expenses",
        kit: "expenses",
        name: ("Expenses", "Harcamalar"),
        about: ("Spending by your categories, the month's total", "Kendi kategorilerinle harcama, ayın toplamı"),
        category: "money",
        sizes: &["3x2", "2x2", "2x1", "1x1"],
        params: no_params,
        preview: none,
        plate: None,
    },
    Entry {
        id: "savings",
        kit: "tally",
        name: ("Savings jar", "Birikim kutusu"),
        about: ("Put money in, watch the jar fill", "Para ekle, kutunun dolmasını izle"),
        category: "money",
        sizes: &["2x2", "2x1"],
        params: |tr| json!({ "label": if tr { "Birikim" } else { "Savings" }, "step": 50, "goal": 1000 }),
        preview: none,
        plate: None,
    },
    Entry {
        id: "memory",
        kit: "ring",
        name: ("Memory", "Bellek"),
        about: ("Memory in use as a ring of dots", "Kullanımdaki bellek bir nokta halkası"),
        category: "system",
        sizes: &["2x1", "1x1", "2x2"],
        params: |_| json!({ "metric": "memory" }),
        preview: |_| json!({ "v": 58, "used": "9.3", "free": "6.4" }),
        plate: None,
    },
    Entry {
        id: "disk",
        kit: "ring",
        name: ("Disk space", "Disk alanı"),
        about: ("How full the system disk is", "Sistem diskinin doluluğu"),
        category: "system",
        sizes: &["2x1", "1x1", "2x2"],
        params: |_| json!({ "metric": "disk" }),
        preview: |_| json!({ "v": 41, "used": "98", "free": "139" }),
        plate: None,
    },
    Entry {
        id: "clock",
        kit: "clock",
        name: ("Clock", "Saat"),
        about: ("The time, large, and what comes next", "Büyük saat ve sıradakiler"),
        category: "time",
        sizes: &["2x1", "1x1", "2x2"],
        params: no_params,
        preview: calendar_preview,
        plate: None,
    },
    Entry {
        id: "now-playing",
        kit: "nowplaying",
        name: ("Now playing", "Çalan"),
        about: ("The track and its controls", "Parça ve kontrolleri"),
        category: "media",
        sizes: &["3x2", "2x2", "2x1"],
        params: no_params,
        preview: |_| json!({ "status": "playing", "title": "Blue in Green", "artist": "Miles Davis", "art": "", "progress": 42, "time": "1:24 / 3:20", "timed": true, "playing": true, "toggle": "Pause" }),
        plate: None,
    },
    Entry {
        id: "disk-use",
        kit: "diskuse",
        name: ("Disk use", "Disk kullanımı"),
        about: ("The root disk as dots and its biggest growth", "Kök disk noktalarla ve en çok büyüyen yer"),
        category: "system",
        sizes: &["2x2", "2x1", "1x1"],
        params: no_params,
        preview: |_| json!({ "v": 41, "used": "98", "free": "139", "bar": [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], "grow": { "path": "~/.cache/yay", "text": "+1.2 GB", "delta": 1288490188u64, "at": 1764950000u64 } }),
        plate: None,
    },
    Entry {
        id: "temperature",
        kit: "ring",
        name: ("Temperature", "Sıcaklık"),
        about: ("The hottest sensor in this machine", "Bu makinedeki en sıcak sensör"),
        category: "system",
        sizes: &["2x1", "1x1"],
        params: |_| json!({ "metric": "temp" }),
        preview: |_| json!({ "v": 54 }),
        plate: None,
    },
    Entry {
        id: "uptime",
        kit: "uptime",
        name: ("Uptime", "Açık kalma"),
        about: ("How long this machine has been on", "Bu makine ne zamandır açık"),
        category: "system",
        sizes: &["2x1", "1x1", "2x2"],
        params: no_params,
        preview: |_| json!({ "d": 2, "hm": "52:14", "rest": "04:14", "since": (chrono::Local::now() - chrono::Duration::minutes(52 * 60 + 14)).format("%a %H:%M").to_string() }),
        plate: None,
    },
    Entry {
        id: "brightness",
        kit: "brightness",
        name: ("Brightness", "Parlaklık"),
        about: ("Screen brightness with two icon keys", "İki simge tuşlu ekran parlaklığı"),
        category: "system",
        sizes: &["2x1"],
        params: no_params,
        preview: |_| json!({ "v": 70 }),
        plate: None,
    },
    Entry {
        id: "network",
        kit: "network",
        name: ("Network speed", "Ağ hızı"),
        about: ("Download and upload, and the last minutes", "İndirme ve yükleme, son dakikalar"),
        category: "developer",
        sizes: &["2x1", "1x1", "2x2"],
        params: no_params,
        preview: |_| network_preview(),
        plate: None,
    },
    Entry {
        id: "processes",
        kit: "processes",
        name: ("Busiest processes", "En yoğun işlemler"),
        about: ("The seven processes using the most CPU", "En çok işlemci kullanan yedi işlem"),
        category: "developer",
        sizes: &["2x2", "2x1"],
        params: no_params,
        preview: |_| processes_preview(),
        plate: None,
    },
    Entry {
        id: "mic",
        kit: "mic",
        name: ("Microphone", "Mikrofon"),
        about: ("Input level and a mute key", "Giriş düzeyi ve sessize alma tuşu"),
        category: "media",
        sizes: &["2x1"],
        params: no_params,
        preview: |_| json!({ "v": 100, "muted": false }),
        plate: None,
    },
    Entry {
        id: "downloads",
        kit: "folder",
        name: ("Downloads", "İndirilenler"),
        about: ("How many files wait and the newest ones", "Kaç dosya bekliyor, en yeniler"),
        category: "productivity",
        sizes: &["2x1"],
        params: |_| json!({ "dir": "Downloads" }),
        preview: |_| folder_preview("Downloads"),
        plate: None,
    },
    Entry {
        id: "pictures",
        kit: "folder",
        name: ("Pictures", "Resimler"),
        about: ("The picture folder and its newest files", "Resim klasörü ve en yeni dosyalar"),
        category: "media",
        sizes: &["2x1"],
        params: |_| json!({ "dir": "Pictures" }),
        preview: |_| folder_preview("Pictures"),
        plate: None,
    },
    Entry {
        id: "photo-frame",
        kit: "photos",
        name: ("Photo frame", "Fotoğraf çerçevesi"),
        about: ("A random picture from your folder, changing often", "Klasöründen rastgele bir resim, sık sık değişir"),
        category: "media",
        sizes: crate::kits::gallery::PHOTO_SIZES,
        params: no_params,
        preview: |_| json!({ "src": "", "name": "", "n": 12 }),
        plate: None,
    },
    Entry {
        id: "picture",
        kit: "picture",
        name: ("Picture", "Resim"),
        about: ("One picture you pick, edge to edge", "Seçtiğin bir resim, kenardan kenara"),
        category: "media",
        sizes: crate::kits::gallery::PHOTO_SIZES,
        params: no_params,
        preview: none,
        plate: None,
    },
    // Home's starter on a fresh install (work.toml): here too, so one moved to the attic can come back.
    Entry {
        id: "welcome",
        kit: "welcome",
        name: ("Welcome", "Hoş geldin"),
        about: ("Hello and the first steps on this OS", "Merhaba ve bu sistemde ilk adımlar"),
        category: "system",
        sizes: &["3x2"],
        params: no_params,
        preview: none,
        plate: None,
    },
    Entry {
        id: "guide",
        kit: "guide",
        name: ("Guide", "Rehber"),
        about: ("The dot: a click opens the offline guide", "Nokta: tıklayınca çevrimdışı rehber açılır"),
        category: "system",
        sizes: &["2x1"],
        params: no_params,
        preview: none,
        plate: None,
    },
    Entry {
        id: "calendar",
        kit: "month",
        name: ("Month", "Ay takvimi"),
        about: ("This month and the events and reminders ahead", "Bu ay, sıradaki etkinlikler ve hatırlatmalar"),
        category: "time",
        sizes: &["2x2", "2x1", "3x2"],
        params: no_params,
        preview: calendar_preview,
        plate: None,
    },
    Entry {
        id: "week-number",
        kit: "dateinfo",
        name: ("Week number", "Hafta numarası"),
        about: ("The ISO week and the day of the year", "ISO haftası ve yılın günü"),
        category: "time",
        sizes: &["1x1", "2x1"],
        params: no_params,
        preview: |_| json!({ "week": "49", "doy": "338", "days": "365" }),
        plate: None,
    },
    Entry {
        id: "dice",
        kit: "chance",
        name: ("Dice", "Zar"),
        about: ("Two dice that roll in dots", "Noktalarla yuvarlanan iki zar"),
        category: "fun",
        sizes: &["1x1", "2x1", "1x2"],
        params: |_| json!({ "kind": "dice" }),
        preview: none,
        plate: None,
    },
    Entry {
        id: "coin",
        kit: "chance",
        name: ("Coin flip", "Yazı tura"),
        about: ("A coin that spins in dots, heads or tails", "Noktalarla dönen bir para, yazı mı tura mı"),
        category: "fun",
        sizes: &["2x1", "2x2"],
        params: |_| json!({ "kind": "coin" }),
        preview: none,
        plate: None,
    },
    Entry {
        id: "groceries",
        kit: "tick",
        name: ("Groceries", "Market"),
        about: ("A shopping list to tick off", "İşaretlenecek alışveriş listesi"),
        category: "home",
        sizes: &["2x2", "2x1"],
        params: |tr| json!({ "title": if tr { "Market" } else { "Groceries" }, "items": if tr { ["Süt", "Ekmek", "Yumurta", "Domates", "Peynir", "Kahve", "Zeytin", "Çay"] } else { ["Milk", "Bread", "Eggs", "Tomatoes", "Cheese", "Coffee", "Olives", "Tea"] } }),
        preview: none,
        plate: None,
    },
    Entry {
        id: "chores",
        kit: "tick",
        name: ("Chores", "Ev işleri"),
        about: ("What is left to do around the house", "Evde yapılacak işler"),
        category: "home",
        sizes: &["2x2", "2x1"],
        params: |tr| json!({ "title": if tr { "Ev işleri" } else { "Chores" }, "items": if tr { ["Bulaşık", "Çamaşır", "Çöp", "Toz al", "Süpür", "Pencere", "Ütü", "Banyo"] } else { ["Dishes", "Laundry", "Trash", "Dust", "Vacuum", "Windows", "Ironing", "Bathroom"] } }),
        preview: none,
        plate: None,
    },
    Entry {
        id: "plants",
        kit: "since",
        name: ("Plants watered", "Çiçekler sulandı"),
        about: ("Days since the plants had water", "Çiçekler sulanalı kaç gün oldu"),
        category: "home",
        sizes: &["2x1", "2x2"],
        params: |tr| json!({ "label": if tr { "Çiçekler sulandı" } else { "Plants watered" } }),
        preview: none,
        plate: None,
    },
    Entry {
        id: "sun",
        kit: "sky",
        name: ("Sun", "Güneş"),
        about: ("Sunrise, sunset and the day in dots", "Gün doğumu, batımı ve gün noktalarla"),
        category: "weather",
        sizes: &["2x1", "2x2"],
        params: |_| json!({ "what": "sun" }),
        preview: |_| sky_preview(),
        plate: None,
    },
    Entry {
        id: "wind",
        kit: "sky",
        name: ("Wind", "Rüzgâr"),
        about: ("Wind speed and gusts outside", "Dışarıdaki rüzgâr hızı ve hamleler"),
        category: "weather",
        sizes: &["2x1", "1x1"],
        params: |_| json!({ "what": "wind" }),
        preview: |_| sky_preview(),
        plate: None,
    },
    Entry {
        id: "outside",
        kit: "sky",
        name: ("Outside", "Dışarısı"),
        about: ("The temperature now and the next hours", "Şimdiki sıcaklık ve sonraki saatler"),
        category: "weather",
        sizes: &["2x1", "1x1", "2x2"],
        params: |_| json!({ "what": "temperature" }),
        preview: |_| sky_preview(),
        plate: None,
    },
    Entry {
        id: "uv",
        kit: "sky",
        name: ("UV index", "UV indeksi"),
        about: ("Today's peak UV, for sunscreen", "Bugünkü en yüksek UV, güneş kremi için"),
        category: "weather",
        sizes: &["1x1"],
        params: |_| json!({ "what": "uv" }),
        preview: |_| sky_preview(),
        plate: None,
    },
    Entry {
        id: "eye-rest",
        kit: "brew",
        name: ("Eye rest", "Göz dinlendirme"),
        about: ("Twenty minutes, then look far away", "Yirmi dakika, sonra uzağa bak"),
        category: "health",
        sizes: &["2x1"],
        params: |tr| json!({ "minutes": 20, "label": if tr { "Göz dinlendirme" } else { "Eye rest" } }),
        preview: none,
        plate: None,
    },
    Entry {
        id: "snake",
        kit: "snake",
        name: ("Snake", "Yılan"),
        about: ("The classic on a dot grid, arrows play", "Nokta ızgarasında klasik oyun, oklarla oyna"),
        category: "fun",
        sizes: &["2x2", "3x2", "2x1"],
        params: no_params,
        preview: none,
        plate: None,
    },
    Entry {
        id: "life",
        kit: "life",
        name: ("Game of Life", "Yaşam oyunu"),
        about: ("Cells live and die on a dot grid", "Hücreler nokta ızgarasında yaşar ve ölür"),
        category: "fun",
        sizes: &["2x2", "3x2", "2x1"],
        params: no_params,
        preview: none,
        plate: None,
    },
    Entry {
        id: "load",
        kit: "load",
        name: ("Load average", "Yük ortalaması"),
        about: ("The load over 1, 5 and 15 minutes", "1, 5 ve 15 dakikalık yük"),
        category: "developer",
        sizes: &["2x1", "1x1", "2x2"],
        params: no_params,
        preview: |_| json!({ "m1": "0.52", "m5": "0.61", "m15": "0.48", "v": 13, "cores": 4 }),
        plate: None,
    },
    Entry {
        id: "inbox-note",
        kit: "notes",
        name: ("Inbox note", "Gelen not"),
        about: ("A line a time, added to ~/Notes/inbox.md", "Satır satır, ~/Notes/inbox.md dosyasına eklenir"),
        category: "productivity",
        sizes: &["2x2", "2x1"],
        params: |_| json!({ "file": "~/Notes/inbox.md" }),
        preview: inbox_preview,
        plate: None,
    },
    Entry {
        id: "music",
        kit: "folder",
        name: ("Music", "Müzik"),
        about: ("The music folder and its newest files", "Müzik klasörü ve en yeni dosyalar"),
        category: "media",
        sizes: &["2x1"],
        params: |_| json!({ "dir": "Music" }),
        preview: |_| folder_preview("Music"),
        plate: None,
    },
    Entry {
        id: "rain",
        kit: "sky",
        name: ("Rain chance", "Yağış ihtimali"),
        about: ("Today's chance of rain and the humidity", "Bugünkü yağış ihtimali ve nem"),
        category: "weather",
        sizes: &["2x1", "1x1"],
        params: |_| json!({ "what": "rain" }),
        preview: |_| sky_preview(),
        plate: None,
    },
    Entry {
        id: "gh-repo",
        kit: "ghrepo",
        name: ("Repo", "Depo"),
        about: ("Stars, open PRs and issues, last push", "Yıldız, açık PR ve sorunlar, son itme"),
        category: "github",
        sizes: &["2x2", "2x1"],
        params: |_| json!({ "repo": "cli/cli" }),
        preview: kits::github::repo_preview,
        plate: None,
    },
    Entry {
        id: "gh-my-prs",
        kit: "ghprs",
        name: ("My pull requests", "PR'larım"),
        about: ("Open PRs you wrote, newest activity first", "Yazdığın açık PR'lar, en yeni etkinlik üstte"),
        category: "github",
        sizes: &["2x2", "2x1", "3x2"],
        params: |_| json!({ "queue": "mine" }),
        preview: |tr| kits::github::prs_preview(tr, false),
        plate: None,
    },
    Entry {
        id: "gh-review",
        kit: "ghprs",
        name: ("Review queue", "İnceleme sırası"),
        about: ("PRs waiting for your review", "İncelemeni bekleyen PR'lar"),
        category: "github",
        sizes: &["2x2", "2x1", "3x2"],
        params: |_| json!({ "queue": "review" }),
        preview: |tr| kits::github::prs_preview(tr, true),
        plate: None,
    },
    Entry {
        id: "gh-ci",
        kit: "ghruns",
        name: ("CI runs", "CI çalışmaları"),
        about: ("The last ten runs as dots, the failing one marked", "Son on çalışma nokta olarak, kıran işaretli"),
        category: "github",
        sizes: &["2x2", "2x1"],
        params: |_| json!({ "repo": "cli/cli" }),
        preview: kits::github::runs_preview,
        plate: None,
    },
    Entry {
        id: "gh-issues",
        kit: "ghissues",
        name: ("Issues", "Sorunlar"),
        about: ("Open issues of a repo, newest first", "Bir deponun açık sorunları, yeniden eskiye"),
        category: "github",
        sizes: &["2x2", "2x1"],
        params: |_| json!({ "repo": "cli/cli" }),
        preview: kits::github::issues_preview,
        plate: None,
    },
    Entry {
        id: "gh-releases",
        kit: "ghreleases",
        name: ("Releases", "Sürümler"),
        about: ("The latest release and when it shipped", "Son sürüm ve ne zaman çıktığı"),
        category: "github",
        sizes: &["2x2", "2x1"],
        params: |_| json!({ "repo": "cli/cli" }),
        preview: kits::github::releases_preview,
        plate: None,
    },
    Entry {
        id: "gh-notifications",
        kit: "ghnotes",
        name: ("Notifications", "Bildirimler"),
        about: ("Unread GitHub notifications", "Okunmamış GitHub bildirimleri"),
        category: "github",
        sizes: &["2x1", "2x2"],
        params: no_params,
        preview: kits::github::notes_preview,
        plate: None,
    },
    Entry {
        id: "gh-activity",
        kit: "ghactivity",
        name: ("Streak", "Seri"),
        about: ("Days in a row with a PR or issue, four weeks in dots", "Üst üste PR ya da sorun açılan gün, dört hafta nokta"),
        category: "github",
        sizes: &["2x2", "2x1"],
        params: no_params,
        preview: kits::github::activity_preview,
        plate: None,
    },
    Entry {
        id: "gh-projects",
        kit: "ghmine",
        name: ("My projects", "Projelerim"),
        about: ("Your repos by last push, a key opens GitHub", "Depoların son itmeye göre, tuş GitHub'ı açar"),
        category: "github",
        sizes: &["2x2", "2x1", "3x2"],
        params: no_params,
        preview: kits::github::mine_preview,
        plate: None,
    },
    Entry {
        id: "gh-tracker",
        kit: "ghfeed",
        name: ("Project tracker", "Proje takibi"),
        about: ("One repo's events: pushes, PRs, issues, releases", "Bir deponun olayları: itme, PR, sorun, sürüm"),
        category: "github",
        sizes: &["3x2", "2x2", "2x1"],
        params: |_| json!({ "repo": "cli/cli" }),
        preview: |tr| kits::github::feed_preview(tr),
        plate: None,
    },
    Entry {
        id: "agent-now",
        kit: "agentnow",
        name: ("Agent now", "Ajan şimdi"),
        about: ("Working or idle, context used, the last action", "Çalışıyor mu boşta mı, bağlam, son işlem"),
        category: "agents",
        sizes: &["2x2", "2x1"],
        params: no_params,
        preview: kits::agents::now_preview,
        plate: None,
    },
    Entry {
        id: "agent-budget",
        kit: "agentbudget",
        name: ("Agent budget", "Ajan bütçesi"),
        about: ("Agent runs from automations today against the cap", "Bugünkü otomasyon ajan çalıştırmaları ve sınır"),
        category: "agents",
        sizes: &["2x2", "2x1"],
        params: no_params,
        preview: kits::agents::budget_preview,
        plate: None,
    },
    Entry {
        id: "agent-models",
        kit: "agentmodels",
        name: ("Agent models", "Ajan modelleri"),
        about: ("The model each kind of turn uses", "Her tur türünün kullandığı model"),
        category: "agents",
        sizes: &["2x2", "2x1"],
        params: no_params,
        preview: kits::agents::models_preview,
        plate: None,
    },
    Entry {
        id: "agent-jobs",
        kit: "agentjobs",
        name: ("Scheduled jobs", "Zamanlı işler"),
        about: ("When the agent's automations run next", "Ajan otomasyonları ne zaman çalışacak"),
        category: "agents",
        sizes: &["2x2", "2x1"],
        params: no_params,
        preview: kits::agents::jobs_preview,
        plate: None,
    },
    Entry {
        id: "agent-memory",
        kit: "agentmemory",
        name: ("Agent memory", "Ajan hafızası"),
        about: ("What it remembers, and what is due this week", "Neyi hatırlıyor, bu hafta neler var"),
        category: "agents",
        sizes: &["2x2", "2x1"],
        params: no_params,
        preview: kits::agents::memory_preview,
        plate: None,
    },
    Entry {
        id: "agent-actions",
        kit: "agentledger",
        name: ("Agent actions", "Ajan işlemleri"),
        about: ("What it did today, and how many can be undone", "Bugün ne yaptı, kaçı geri alınabilir"),
        category: "agents",
        sizes: &["2x2", "2x1"],
        params: no_params,
        preview: kits::agents::ledger_preview,
        plate: None,
    },
    Entry {
        id: "coding-agents",
        kit: "agentsessions",
        name: ("Coding agents", "Kodlama ajanları"),
        about: ("Claude Code, Codex and OpenCode running now", "Şu an çalışan Claude Code, Codex, OpenCode"),
        category: "agents",
        sizes: &["2x2", "2x1"],
        params: no_params,
        preview: kits::agents::sessions_preview,
        plate: None,
    },
    Entry {
        id: "local-model",
        kit: "localmodel",
        name: ("Local model", "Yerel model"),
        about: ("The model in memory, its VRAM and tokens per second", "Bellekteki model, Vram'i ve saniyede jetonu"),
        category: "agents",
        sizes: &["2x1", "2x2"],
        params: no_params,
        preview: kits::agents::local_preview,
        plate: None,
    },
    Entry {
        id: "download-queue",
        kit: "downloads",
        name: ("Downloads queue", "İndirme sırası"),
        about: ("Paste a link, get its audio or video, open it", "Bağlantı yapıştır, sesini ya da videosunu al, aç"),
        category: "media",
        sizes: &["2x2", "3x2"],
        params: no_params,
        preview: kits::library::jobs_preview,
        plate: None,
    },
    Entry {
        id: "grab-audio",
        kit: "grabaudio",
        name: ("Grab audio", "Sesi kap"),
        about: ("One key: the audio of the link you copied", "Tek tuş: kopyaladığın bağlantının sesi"),
        category: "media",
        sizes: &["1x1", "2x1"],
        params: no_params,
        preview: kits::library::jobs_preview,
        plate: None,
    },
    Entry {
        id: "artifacts",
        kit: "artifacts",
        name: ("Artifacts", "Belgeler"),
        about: ("The agent's documents, newest first, to find and open", "Ajanın belgeleri, en yenisi üstte, bul ve aç"),
        category: "agents",
        sizes: &["2x2", "2x1", "3x2"],
        params: no_params,
        preview: kits::library::artifacts_preview,
        plate: None,
    },
];

// ---------------------------------------------------------------------------------------------
// Params and preview data
// ---------------------------------------------------------------------------------------------

fn today_preview(tr: bool) -> Value {
    let items: [(&str, &str, &str); 6] = [
        ("09:30", "Standup", "Günlük toplantı"),
        ("12:30", "Lunch with Ada", "Ada ile öğle yemeği"),
        ("15:00", "Review the draft", "Taslağı gözden geçir"),
        ("17:30", "Pick up the bike", "Bisikleti al"),
        ("19:00", "Call mom", "Annemi ara"),
        ("21:00", "Water the plants", "Çiçekleri sula"),
    ];
    json!({ "items": items.iter().map(|(at, en, t)| json!({ "at": at, "text": if tr { t } else { en } })).collect::<Vec<_>>() })
}

/// The calendar source's items ({at (unix s), text, all_day, kind}): one later today, the rest on coming
/// days, one of them all day.
fn calendar_preview(tr: bool) -> Value {
    let now = crate::paths::now_secs();
    let items: [(u64, &str, &str); 5] = [
        (3, "Review the draft", "Taslağı gözden geçir"),
        (20, "Dentist", "Diş hekimi"),
        (50, "Call mom", "Annemi ara"),
        (98, "Pay the rent", "Kirayı öde"),
        (148, "Pick up the bike", "Bisikleti al"),
    ];
    json!({ "items": items.iter().enumerate().map(|(i, (h, en, t))| json!({ "at": now + h * 3600, "text": if tr { t } else { en }, "all_day": i == 3, "kind": if i == 2 { "reminder" } else { "event" } })).collect::<Vec<_>>() })
}

fn clocks_params(tr: bool) -> Value {
    json!({ "zones": ["Europe/Istanbul", "Europe/London", "America/New_York", "Asia/Tokyo"],
            "labels": if tr { ["İstanbul", "Londra", "New York", "Tokyo"] } else { ["Istanbul", "London", "New York", "Tokyo"] } })
}

/// The four cities at one afternoon of today (the weekday is the real one, so the preview agrees with
/// the Today tile's).
fn clocks_preview(tr: bool) -> Value {
    use chrono::Datelike;
    let days = if tr { ["Pzt", "Sal", "Çar", "Per", "Cum", "Cmt", "Paz"] } else { ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"] };
    let d = days[chrono::Local::now().weekday().num_days_from_monday() as usize];
    json!({ "t0": "17:32", "d0": d, "t1": "14:32", "d1": d, "t2": "09:32", "d2": d, "t3": "23:32", "d3": d })
}



fn progress_preview(n: usize, now: usize, pct: &str, left: u32) -> Value {
    json!({ "pct": pct, "now": now, "left": left, "cells": (0..n).map(|i| u8::from(i < now)).collect::<Vec<_>>() })
}

/// The next new year, local midnight, its wait the year; the kit shows the moment's name as the tile's
/// title only.
fn countdown_params(tr: bool) -> Value {
    use chrono::Datelike;
    let year = chrono::Local::now().year() + 1;
    json!({ "to": format!("{year}-01-01T00:00"), "from": format!("{}-01-01T00:00", year - 1), "label": if tr { "Yeni yıl" } else { "New year" } })
}

/// The moon kit's 11x11 disc at `phase` (0 new .. 0.5 full .. 1), as its command draws it.
pub fn moon_disc(phase: f64) -> Value {
    let r: f64 = 5.2;
    let rows: Vec<String> = (0..11)
        .map(|y| {
            (0..11)
                .map(|x| {
                    let (dx, dy) = (x as f64 - 5.0, y as f64 - 5.0);
                    if dx * dx + dy * dy > r * r {
                        return '.';
                    }
                    let t = (r * r - dy * dy).sqrt() * (2.0 * std::f64::consts::PI * phase).cos();
                    let lit = if phase < 0.5 { dx >= t } else { dx <= -t };
                    if lit {
                        '#'
                    } else {
                        '.'
                    }
                })
                .collect()
        })
        .collect();
    json!(rows)
}

/// Today, as the sample data's dates start (so a preview's weekdays are the real ones).
fn sample_day(ahead: i64) -> String {
    (chrono::Local::now().date_naive() + chrono::Duration::days(ahead)).format("%Y-%m-%d").to_string()
}

fn weather_preview() -> Value {
    json!({
        "current": { "temperature_2m": 14.2, "apparent_temperature": 12.8, "relative_humidity_2m": 71, "wind_speed_10m": 13.0, "weather_code": 2, "is_day": 1 },
        "hourly": { "time": (0..12).map(|h| format!("{}T{:02}:00", sample_day(0), 12 + h % 12)).collect::<Vec<_>>(),
                    "temperature_2m": [14.2, 14.6, 15.1, 15.0, 14.4, 13.6, 12.9, 12.1, 11.6, 11.2, 10.9, 10.7] },
        "daily": { "time": (0..5).map(sample_day).collect::<Vec<_>>(), "weather_code": [2, 61, 3, 0, 80],
                   "temperature_2m_max": [15.4, 12.1, 13.0, 16.2, 11.8], "temperature_2m_min": [9.8, 8.4, 7.9, 9.1, 6.5], "precipitation_probability_max": [20, 85, 30, 5, 60] }
    })
}

fn network_preview() -> Value {
    json!({ "down": 380, "up": 42, "history": [120, 90, 410, 380, 60, 30, 20, 240, 520, 470, 380, 150, 90, 60, 45, 300, 410, 380, 210, 120, 80, 380] })
}

fn processes_preview() -> Value {
    let rows = [("firefox", "12.5"), ("os-shell", "6.2"), ("Hyprland", "3.1"), ("pipewire", "1.4"), ("os-agent", "0.7"), ("kworker", "0.3"), ("sshd", "0.1")];
    json!({ "rows": rows.iter().map(|(k, v)| json!({ "key": k, "value": format!("{v} %") })).collect::<Vec<_>>() })
}

fn folder_preview(dir: &str) -> Value {
    let names: [&str; 4] = match dir {
        "Pictures" => ["screenshot-0412.png", "ankara.jpg", "logo.svg", "desk.jpg"],
        "Music" => ["blue-in-green.flac", "so-what.flac", "flamenco-sketches.flac", "all-blues.flac"],
        _ => ["os-notes.pdf", "invoice-12.pdf", "photo.jpg", "setup.tar.zst"],
    };
    json!({ "n": 14, "newest": names[0], "names": names })
}

fn sky_preview() -> Value {
    json!({
        "current": { "temperature_2m": 14.2, "apparent_temperature": 12.8, "relative_humidity_2m": 71, "wind_speed_10m": 13.0, "wind_gusts_10m": 27.0, "weather_code": 2, "is_day": 1 },
        "hourly": { "temperature_2m": [14.2, 14.6, 15.1, 15.0, 14.4, 13.6, 12.9, 12.1, 11.6, 11.2, 10.9, 10.7] },
        "daily": { "sunrise": [format!("{}T07:12", sample_day(0))], "sunset": [format!("{}T16:51", sample_day(0))], "uv_index_max": [1.4], "precipitation_probability_max": [20] }
    })
}

fn inbox_preview(tr: bool) -> Value {
    let lines: Vec<&str> = if tr { vec!["- süt al", "- Ada'yı ara", "- taslağı gönder", "- bisikleti tamir et", "- faturayı öde", "- pazar için kek"] } else { vec!["- buy milk", "- call Ada", "- send the draft", "- fix the bike", "- pay the invoice", "- cake for Sunday"] };
    json!({ "text": lines.join("
"), "lines": lines, "tail": lines, "count": lines.len() })
}

// ---------------------------------------------------------------------------------------------
// Previews
// ---------------------------------------------------------------------------------------------

/// An entry at `size` as the tile it adds: its title, size, the checked spec (unbound), the first
/// state, the preview data and the plate. The spec goes through the same repairs as any tile.
pub fn preview(e: &Entry, size: &str, tr: bool) -> Result<Value, String> {
    preview_with(e, &(e.params)(false), size, tr)
}

/// [`preview`] with these params instead of the entry's own.
fn preview_with(e: &Entry, params: &Value, size: &str, tr: bool) -> Result<Value, String> {
    let kit = kits::find(e.kit).ok().filter(|k| k.id == e.kit).ok_or_else(|| format!("{}: no kit \"{}\"", e.id, e.kit))?;
    // A tile's words are English in either UI language (kits.rs `expand`); `tr` only names the entry.
    let args = kits::expand_in(kit, Some(params), size, false)?.args;
    let data = (e.preview)(tr);
    let (mut spec, size, source) = match args["recipe"].as_str() {
        Some(name) => {
            let r = crate::recipes::find(name)?;
            let source = args.get("source").cloned().or_else(|| r.default_source(&args));
            let x = crate::recipes::expand(r, &args, source.is_some(), Some(&data).filter(|d| !d.is_null()))?;
            (x.spec, x.size, source)
        }
        None => (args["spec"].clone(), args["size"].as_str().unwrap_or("2x1").to_string(), args.get("source").cloned()),
    };
    crate::autofix::tree(&mut spec, "spec", &mut crate::autofix::Fixes::default());
    crate::taste::repair(&mut spec, "spec", &mut Vec::new());
    let mut view = json!({ "title": args["title"], "size": size, "spec": spec, "state": args.get("state").cloned().unwrap_or(json!({})), "data": data });
    if let Some(s) = source {
        view["source"] = s;
    }
    if let Some(p) = e.plate {
        view["plate"] = json!(p);
    }
    Ok(view)
}

/// `os-mcp catalog`: the categories and every entry with its previews, in the UI language. An entry
/// that fails to expand is left out (and named on stderr).
pub fn dump() -> Value {
    let tr = crate::paths::ui_lang() == "tr";
    let pick = |p: (&str, &str)| if tr { p.1 } else { p.0 }.to_string();
    let categories: Vec<Value> = CATEGORIES.iter().map(|(id, en, t)| json!({ "id": id, "name": if tr { t } else { en } })).collect();
    let mut entries = Vec::new();
    'entries: for e in ENTRIES {
        let mut previews = serde_json::Map::new();
        for size in e.sizes {
            match preview(e, size, tr) {
                Ok(v) => {
                    previews.insert(size.to_string(), v);
                }
                Err(why) => {
                    eprintln!("catalog: {} {size}: {why}", e.id);
                    continue 'entries;
                }
            }
        }
        entries.push(json!({
            "id": e.id, "kit": e.kit, "name": pick(e.name), "about": pick(e.about), "category": e.category,
            "sizes": e.sizes, "params": (e.params)(false), "plate": e.plate, "previews": previews,
        }));
    }
    json!({ "lang": if tr { "tr" } else { "en" }, "categories": categories, "entries": entries })
}

// ---------------------------------------------------------------------------------------------
// The agent's tools: the catalog as building blocks (find one, add it, or adapt its spec)
// ---------------------------------------------------------------------------------------------

pub const TOOLS: &[Tool] = &[
    Tool { name: "tile_catalog", describe: describe_catalog, schema: schema_catalog, run: run_catalog },
    Tool { name: "tile_spec", describe: describe_spec, schema: schema_spec, run: run_spec },
];

/// Lines tile_catalog answers with when no limit is given.
const LIMIT: usize = 8;
/// Query words that say nothing about a widget.
const STOP: &[&str] = &["the", "and", "of", "to", "in", "for", "with", "me", "my", "show", "tile", "widget", "bir", "ve", "ile", "icin", "bana", "karo"];

fn tr() -> bool {
    crate::paths::ui_lang() == "tr"
}

fn describe_catalog() -> String {
    let cats: Vec<&str> = CATEGORIES.iter().map(|c| c.0).collect();
    format!(
        "Find a designed widget among the tile catalog's {} (what the user sees in New tile): words in English or \
         Turkish (fuzzy), category ({}) or size. One line each: id (kit when other) name: what it is [sizes, default \
         first] the params it is added with, +params it also takes. Then tile_kit {{entry}} adds one as is (params, \
         size override), or tile_spec {{entry, size}} gives its spec to adapt.",
        ENTRIES.len(),
        cats.join(" ")
    )
}

fn schema_catalog() -> Value {
    object(
        json!({
            "query": { "type": "string", "description": "words, en or tr" },
            "category": { "type": "string", "enum": CATEGORIES.iter().map(|c| c.0).collect::<Vec<_>>() },
            "size": { "type": "string", "enum": crate::tiles::SIZES },
            "limit": { "type": "integer", "description": "lines (default 8)" }
        }),
        &[],
    )
}

fn describe_spec() -> String {
    "The render_ui arguments of a tile_catalog entry at a size (default its first), with views for its other sizes: \
     copy them into render_ui or render_many and change only what differs (title, a label, a key, the source). For \
     a widget close to an entry but not the same; the render checks it like any tile. views:false leaves them out."
        .into()
}

fn schema_spec() -> Value {
    object(
        json!({
            "entry": { "type": "string" },
            "size": { "type": "string", "enum": crate::tiles::SIZES },
            "params": { "type": "object", "description": "on top of the entry's own" },
            "views": { "type": "boolean" }
        }),
        &["entry"],
    )
}

/// How close a query word is to a word of an entry: the same word, one the start of the other, or a typo.
fn closeness(q: &str, h: &str) -> f32 {
    if q == h {
        return 1.0;
    }
    let (ql, hl) = (q.chars().count(), h.chars().count());
    if (ql >= 3 && h.starts_with(q)) || (hl >= 4 && q.starts_with(h)) {
        return 0.7;
    }
    let typos = match ql {
        0..=3 => return 0.0,
        4..=6 => 1,
        _ => 2,
    };
    if crate::autofix::distance(q, h) <= typos {
        0.5
    } else {
        0.0
    }
}

/// How well an entry answers the query words: per word its best match, weighted by where (id, kit and
/// names 3, category 2, the line 1), and a bonus when every word matched; 0 when none did.
fn score(e: &Entry, query: &[String]) -> f32 {
    let cat = CATEGORIES.iter().find(|c| c.0 == e.category).map_or(String::new(), |c| format!("{} {} {}", c.0, c.1, c.2));
    let fields = [
        (3.0, words(&format!("{} {} {} {}", e.id.replace('-', " "), e.kit, e.name.0, e.name.1))),
        (2.0, words(&cat)),
        (1.0, words(&format!("{} {}", e.about.0, e.about.1))),
    ];
    let mut total = 0.0;
    let mut matched = 0;
    for q in query {
        let best = fields.iter().map(|(w, hay)| w * hay.iter().map(|h| closeness(q, h)).fold(0.0, f32::max)).fold(0.0, f32::max);
        matched += usize::from(best > 0.0);
        total += best;
    }
    if matched == 0 {
        return 0.0;
    }
    total + if matched == query.len() { 1.0 } else { 0.0 }
}

fn words(s: &str) -> Vec<String> {
    crate::intents::words(s).into_iter().filter(|w| !STOP.contains(&w.as_str())).collect()
}

/// The entries that answer `query` (best first; all of them, in catalog order, without words), in
/// `category` and drawn at `size` when given. Composing a workspace leaves out the command widgets.
pub fn search(query: &str, category: Option<&str>, size: Option<&str>) -> Vec<&'static Entry> {
    let q = words(query);
    let composer = crate::workspaces::composer();
    let mut hits: Vec<(f32, usize, &Entry)> = ENTRIES
        .iter()
        .enumerate()
        .filter(|(_, e)| category.is_none_or(|c| e.category == c) && size.is_none_or(|s| e.sizes.contains(&s)))
        .filter(|(_, e)| !(composer && kits::is_command(e.kit)))
        .map(|(i, e)| (if q.is_empty() { 1.0 } else { score(e, &q) }, i, e))
        .filter(|(s, _, _)| *s > 0.0)
        .collect();
    hits.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    hits.into_iter().map(|(_, _, e)| e).collect()
}

/// The entry with this id (a near id is taken too).
pub fn find(id: &str) -> Result<&'static Entry, String> {
    let by_id = |id: &str| ENTRIES.iter().find(|e| e.id == id);
    // Entries folded into another keep their ids: the sticky note and the quick notes are the notepad.
    let id = match id {
        "sticky" | "quick-notes" => "notepad",
        other => other,
    };
    by_id(id).or_else(|| crate::autofix::closest(id, ENTRIES.iter().map(|e| e.id)).and_then(by_id)).ok_or_else(|| {
        let near: Vec<&str> = search(id, None, None).iter().take(5).map(|e| e.id).collect();
        let near = if near.is_empty() { String::new() } else { format!(" (near: {})", near.join(", ")) };
        format!("unknown catalog entry \"{id}\"{near}; tile_catalog {{query}} finds one")
    })
}

/// One compact line: `id (kit) Name: about [sizes] {params} +other,params`.
fn line(e: &Entry, _tr: bool) -> String {
    let given = (e.params)(false);
    let kit = if e.kit == e.id { String::new() } else { format!(" ({})", e.kit) };
    let mut s = format!("{}{kit} {}: {} [{}]", e.id, e.name.0, e.about.0, e.sizes.join(" "));
    if given.as_object().is_some_and(|o| !o.is_empty()) {
        s.push_str(&format!(" {given}"));
    }
    let more: Vec<String> = kits::find(e.kit).map(kits::param_names).unwrap_or_default().into_iter().filter(|n| given.get(n.trim_end_matches('*')).is_none()).collect();
    if !more.is_empty() {
        s.push_str(&format!(" +{}", more.join(",")));
    }
    s
}

fn run_catalog(call: &Value) -> Outcome {
    let category = match arg(call, "category") {
        "" => None,
        c => Some(CATEGORIES.iter().map(|x| x.0).find(|id| *id == c).ok_or_else(|| format!("category is one of {}", CATEGORIES.iter().map(|x| x.0).collect::<Vec<_>>().join(", ")))?),
    };
    let size = match arg(call, "size") {
        "" => None,
        s if crate::tiles::SIZES.contains(&s) => Some(s),
        s => return Err(format!("size {s}: one of {}", crate::tiles::SIZES.join(", "))),
    };
    let limit = call.get("limit").and_then(Value::as_u64).map_or(LIMIT, |n| (n as usize).clamp(1, ENTRIES.len()));
    let hits = search(arg(call, "query"), category, size);
    if hits.is_empty() {
        return ok("No catalog entry matches. Try other words or a category, or make it with tile_kit {kit} or render_ui.");
    }
    let tr = tr();
    let lines: Vec<String> = hits.iter().take(limit).map(|e| line(e, tr)).collect();
    let more = if hits.len() > limit { format!(" (first {limit}; limit for more)") } else { String::new() };
    ok(format!("{} of {} entries{more}:\n{}", hits.len(), ENTRIES.len(), lines.join("\n")))
}

/// The entry's params with the given ones on top.
fn merged(e: &Entry, given: Option<&Value>, _tr: bool) -> Result<Value, String> {
    let mut p = (e.params)(false);
    match given {
        None => {}
        Some(Value::Object(m)) => m.iter().for_each(|(k, v)| p[k] = v.clone()),
        Some(other) => return Err(format!("params: an object, got {other}")),
    }
    Ok(p)
}

/// Params an entry's preview shows a sample of but a new tile asks the user for.
const ASKS: &[&str] = &["repo", "file"];

/// A tile_kit call with `entry` as the kit call it stands for, and what was adjusted.
pub fn entry_call(call: &Value) -> Result<(Value, Vec<String>), String> {
    if !arg(call, "kit").is_empty() {
        return Err("tile_kit: give entry or kit, not both".into());
    }
    let asked = arg(call, "entry");
    let e = find(asked)?;
    let mut notes = Vec::new();
    if asked != e.id {
        notes.push(format!("entry {asked}->{}", e.id));
    }
    let mut c = call.clone();
    if let Some(o) = c.as_object_mut() {
        o.remove("entry");
    }
    c["kit"] = json!(e.kit);
    c["params"] = merged(e, opt(call, "params"), tr())?;
    // The target of an outside source (a repo) is the user's to pick: the entry's own shows in the
    // preview only, a new tile asks for one (its pick state opens the edit sheet at that field).
    for k in ASKS {
        if opt(call, "params").and_then(|p| p.get(*k)).is_none() {
            if let Some(o) = c["params"].as_object_mut() {
                o.remove(*k);
            }
        }
    }
    if arg(call, "size").is_empty() {
        c["size"] = json!(e.sizes[0]);
    }
    if let (None, Some(p)) = (opt(call, "plate"), e.plate) {
        c["plate"] = json!(p);
    }
    if arg(call, "id").is_empty() {
        c["id"] = json!(kits::free_id(e.id));
    }
    // The entry's other sizes go along as views: resized to one of them, the tile shows the design
    // made for it instead of its own squeezed or stretched.
    if opt(call, "views").is_none() {
        let (args, _, _) = spec_args(e, &c["params"], arg(&c, "size"), tr(), true)?;
        if let Some(v) = args.get("views") {
            c["views"] = v.clone();
        }
    }
    Ok((c, notes))
}

/// An entry as render_ui arguments at `size` ("" for its first; another size takes the nearest it is
/// designed for), with `views` for its other sizes that share the source; and the sample data its
/// source answers with (Null without one), and what was adjusted.
pub fn spec_args(e: &Entry, params: &Value, size: &str, tr: bool, views: bool) -> Result<(Value, Value, Vec<String>), String> {
    let mut notes = Vec::new();
    let size = match size {
        "" => e.sizes[0],
        s if e.sizes.contains(&s) => s,
        s => {
            let (c, r) = crate::taste::dims(s);
            let near = e.sizes.iter().min_by_key(|x| crate::taste::dims(x).0.abs_diff(c) + crate::taste::dims(x).1.abs_diff(r) * 2).unwrap_or(&e.sizes[0]);
            notes.push(format!("size {s}->{near} (entry {} is designed for {})", e.id, e.sizes.join(", ")));
            near
        }
    };
    let v = preview_with(e, params, size, tr)?;
    let mut args = json!({ "id": e.id, "title": v["title"], "size": v["size"], "spec": v["spec"] });
    for k in ["source", "plate"] {
        if let Some(x) = v.get(k) {
            args[k] = x.clone();
        }
    }
    if v["state"].as_object().is_some_and(|o| !o.is_empty()) {
        args["state"] = v["state"].clone();
    }
    if views {
        let mut map = serde_json::Map::new();
        for s in e.sizes.iter().filter(|s| v["size"] != **s) {
            let o = preview_with(e, params, s, tr)?;
            if o["size"] == *s && o.get("source") == v.get("source") {
                map.insert(s.to_string(), o["spec"].clone());
            }
        }
        if !map.is_empty() {
            args["views"] = Value::Object(map);
        }
    }
    Ok((args, v["data"].clone(), notes))
}

fn run_spec(call: &Value) -> Outcome {
    let e = find(arg(call, "entry"))?;
    let tr = tr();
    let params = merged(e, opt(call, "params"), tr)?;
    let views = call.get("views").and_then(Value::as_bool) != Some(false);
    let (mut args, data, mut notes) = spec_args(e, &params, arg(call, "size"), tr, views)?;
    if arg(call, "entry") != e.id {
        notes.insert(0, format!("entry {}->{}", arg(call, "entry"), e.id));
    }
    args["id"] = json!(kits::free_id(e.id));
    let mut text = format!("render_ui args of entry {} at {}; change only what differs, keep the rest:\n{args}", e.id, args["size"].as_str().unwrap_or(""));
    if !data.is_null() {
        text.push_str(&format!("\nIts source answers like: {data}"));
    }
    if !notes.is_empty() {
        text.push_str(&format!("\nFIXED: {}", notes.join("; ")));
    }
    ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::{lint_tile, Report, TileContext};

    /// The emptiest a tile of the catalog may be: its content fills at least this share of the body.
    const FILL_MIN: f32 = 0.65;

    #[test]
    fn entries_are_well_formed() {
        let cats: Vec<&str> = CATEGORIES.iter().map(|c| c.0).collect();
        assert!(cats.len() >= 10);
        for (i, e) in ENTRIES.iter().enumerate() {
            assert!(ENTRIES[..i].iter().all(|o| o.id != e.id), "{}: ids are unique", e.id);
            assert!(cats.contains(&e.category), "{}: category {}", e.id, e.category);
            assert!(kits::find(e.kit).is_ok_and(|k| k.id == e.kit), "{}: kit {} is not an exact kit id", e.id, e.kit);
            for (en, tr) in [e.name, e.about] {
                assert!(!en.trim().is_empty() && !tr.trim().is_empty(), "{}: both languages", e.id);
            }
            assert!(e.about.0.chars().count() <= 60 && e.about.1.chars().count() <= 60, "{}: the line is at most 60 characters", e.id);
            assert!(!e.sizes.is_empty(), "{}: at least one size", e.id);
            for (j, s) in e.sizes.iter().enumerate() {
                assert!(crate::tiles::SIZES.contains(s), "{}: {s} is not a grid size", e.id);
                assert!(!e.sizes[..j].contains(s), "{}: {s} twice", e.id);
            }
            if let Some(p) = e.plate {
                assert!(crate::plates::PLATES.contains(&p), "{}: plate {p}", e.id);
            }
            for tr in [false, true] {
                assert!((e.params)(tr).is_object(), "{}: params are an object", e.id);
            }
        }
    }

    /// Every entry, at every size it claims and in both languages, is a valid tile that keeps that size,
    /// fills it without overflowing or cutting text, needs no repair, and binds its preview data.
    #[test]
    fn every_entry_is_a_designed_tile_at_every_size() {
        let mut faults = Vec::new();
        for e in ENTRIES {
            for size in e.sizes {
                for tr in [false, true] {
                    let at = format!("{} {size}{}", e.id, if tr { " tr" } else { "" });
                    faults.extend(designed(e, size, tr).err().map(|why| format!("{at}: {why}")));
                }
            }
        }
        assert!(faults.is_empty(), "
{}", faults.join("
"));
    }

    /// What is wrong with an entry at a size, if anything.
    fn designed(e: &Entry, size: &str, tr: bool) -> Result<(), String> {
        designed_with(e, &(e.params)(false), size, tr)
    }

    /// Every entry saved unchanged from the tile editor (its form's values sent back as params) is
    /// rebuilt by its kit into a tile that is still designed at every size.
    #[test]
    fn an_entry_saved_from_the_tile_editor_stays_designed() {
        let mut faults = Vec::new();
        for e in ENTRIES {
            let kit = kits::find(e.kit).unwrap();
            let x = kits::expand_in(kit, Some(&(e.params)(false)), "", false).unwrap();
            let view = json!({ "acts": x.args["acts"], "kit": { "id": e.kit, "params": x.params } });
            let form = crate::tileform::form_of(e.id, &view, &json!({}));
            let mut params = serde_json::Map::new();
            for f in form["fields"].as_array().unwrap() {
                let (Some(name), true) = (f["key"].as_str().and_then(|k| k.strip_prefix("params.")), f["value"] != json!("") && !f["value"].is_null()) else { continue };
                params.insert(name.to_string(), f["value"].clone());
            }
            for size in e.sizes {
                faults.extend(designed_with(e, &Value::Object(params.clone()), size, false).err().map(|why| format!("{} {size}: {why}", e.id)));
            }
        }
        assert!(faults.is_empty(), "
{}", faults.join("
"));
    }

    #[test]
    fn a_repo_widget_is_added_without_the_sample_repo() {
        let e = ENTRIES.iter().find(|e| e.kit == "ghrepo").unwrap();
        let (c, _) = entry_call(&json!({ "entry": e.id })).unwrap();
        assert!(c["params"].get("repo").is_none(), "the new tile asks for its repo");
        let (c, _) = entry_call(&json!({ "entry": e.id, "params": { "repo": "octo/hello" } })).unwrap();
        assert_eq!(c["params"]["repo"], "octo/hello");
    }

    fn designed_with(e: &Entry, params: &Value, size: &str, tr: bool) -> Result<(), String> {
        let v = preview_with(e, params, size, tr)?;
        let spec = &v["spec"];
        if v["size"].as_str() != Some(size) {
            return Err(format!("the kit drew {} instead", v["size"]));
        }
        let r = Report::check(spec, "spec");
        if !r.errors.is_empty() {
            return Err(format!("{:?}", r.errors));
        }
        let verdict = crate::taste::judge(spec, "spec", size, true);
        // The Turkish preview reads Turkish on purpose: only a mismatch in the other direction is a fault.
        let lints: Vec<&String> = verdict.lints.iter().filter(|l| !(tr && l.starts_with("LANG text reads tr"))).collect();
        if !verdict.errors.is_empty() || !lints.is_empty() {
            return Err(format!("{:?} {:?}", verdict.errors, lints));
        }
        if verdict.size != size {
            return Err(format!("the content fits a smaller size: {:?}", verdict.fixed));
        }
        let (share, cuts) = crate::taste::fill_share(spec, size);
        if !cuts.is_empty() {
            return Err(format!("cut off: {cuts:?}"));
        }
        // Measured again with the preview data in: a real value can be longer than a binding's guess.
        if !v["data"].is_null() {
            let (_, cuts) = crate::taste::fill_share(&bound(spec, &v["data"]), size);
            if !cuts.is_empty() {
                return Err(format!("cut off with its preview data: {cuts:?}"));
            }
        }
        if !(FILL_MIN..=1.0).contains(&share) {
            return Err(format!("the content fills {:.0}% of the body", share * 100.0));
        }
        let mut fixes = crate::autofix::Fixes::default();
        crate::autofix::tree(&mut spec.clone(), "spec", &mut fixes);
        if let Some(f) = fixes.line() {
            return Err(format!("needs a repair: {f}"));
        }
        let title = v["title"].as_str().unwrap_or("");
        if title.is_empty() {
            return Err("no title".into());
        }
        let every = v.get("source").map(|_| 60);
        let lints = lint_tile(&r, &TileContext { title, size, material: None, source_every: every, data_file: false });
        if lints.iter().any(|l| ["UNSOURCED", "DENSITY", "RECORDS"].iter().any(|k| l.starts_with(k))) {
            return Err(format!("{lints:?}"));
        }
        let has_source = v.get("source").is_some();
        if has_source == v["data"].is_null() {
            return Err("preview data exactly when the tile has a source".into());
        }
        if has_source {
            let lints = crate::probe::lint(&Some(Ok(v["data"].clone())), &[spec]);
            let missing: Vec<&String> = lints.iter().filter(|l| l.starts_with("UNBOUND")).collect();
            if !missing.is_empty() {
                return Err(format!("the preview data does not bind: {missing:?}"));
            }
        }
        Ok(())
    }

    /// `spec` with each string that is exactly one plain binding (`{{a.b}}`, no filter or expression)
    /// replaced by that value of `data`, as the tile will show it.
    fn bound(spec: &Value, data: &Value) -> Value {
        match spec {
            Value::String(s) => {
                let path = s.strip_prefix("{{").and_then(|r| r.strip_suffix("}}")).map(str::trim).filter(|p| p.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.'));
                let found = path.and_then(|p| p.split('.').try_fold(data, |d, k| d.get(k).filter(|v| !v.is_null())));
                match found {
                    Some(Value::String(x)) => json!(x),
                    Some(Value::Number(n)) => json!(n.to_string()),
                    _ => spec.clone(),
                }
            }
            Value::Array(a) => Value::Array(a.iter().map(|x| bound(x, data)).collect()),
            Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), bound(x, data))).collect()),
            other => other.clone(),
        }
    }

    #[test]
    fn preview_data_binds_plain_bindings_only() {
        let data = json!({ "unix": "1796391120", "n": 4, "a": { "b": "x" } });
        assert_eq!(
            bound(&json!({ "a": "{{unix}}", "b": ["{{n}}", "{{n|round}}", "x {{n}}", "{{a.b}}", "{{gone}}"] }), &data),
            json!({ "a": "1796391120", "b": ["4", "{{n|round}}", "x {{n}}", "x", "{{gone}}"] })
        );
    }

    #[test]
    fn widgets_with_a_command_are_the_command_kits() {
        for k in kits::gallery::KITS {
            let e = kits::expand_in(k, Some(&json!({})), "", false).unwrap_or_else(|why| panic!("{}: {why}", k.id));
            let command = e.args["source"].get("command").is_some();
            assert_eq!(command, kits::is_command(k.id), "{}", k.id);
        }
    }

    /// The widgets whose commands need only date, awk and a shell run here: their output has the keys
    /// their preview data has (so a preview shows what the tile will).
    #[test]
    fn local_commands_answer_like_their_previews() {
        for e in ENTRIES.iter().filter(|e| ["progress", "moon", "uptime", "dateinfo", "brightness", "processes", "folder", "load"].contains(&e.kit)) {
            let v = preview(e, e.sizes[0], false).unwrap();
            let cmd = v["source"]["command"].as_str().unwrap_or_else(|| panic!("{}: no command", e.id));
            let out = crate::probe::run_kit_command(cmd).unwrap_or_else(|why| panic!("{}: {why}", e.id));
            let keys = |d: &Value| d.as_object().map(|o| o.keys().cloned().collect::<Vec<_>>()).unwrap_or_default();
            assert_eq!(keys(&out), keys(&v["data"]), "{}: {out}", e.id);
        }
    }

    #[test]
    fn the_moon_disc_waxes_from_the_right() {
        let lit = |p: f64| moon_disc(p).as_array().unwrap().iter().map(|r| r.as_str().unwrap().matches('#').count()).sum::<usize>();
        assert!(lit(0.02) < 10 && lit(0.5) > 80, "new {} full {}", lit(0.02), lit(0.5));
        let row = moon_disc(0.25)[5].as_str().unwrap().to_string();
        assert!(row.ends_with('#') && row.starts_with('.'), "first quarter lights the right half: {row}");
    }

    #[test]
    fn the_dump_lists_every_entry_with_its_previews() {
        let d = dump();
        let entries = d["entries"].as_array().unwrap();
        assert_eq!(entries.len(), ENTRIES.len());
        for (e, v) in ENTRIES.iter().zip(entries) {
            assert_eq!(v["previews"].as_object().unwrap().len(), e.sizes.len(), "{}", e.id);
        }
    }

    fn top(query: &str) -> &'static str {
        search(query, None, None).first().map_or("", |e| e.id)
    }

    #[test]
    fn search_ranks_by_words_in_both_languages() {
        for (q, id) in [
            ("moon phase", "moon"),
            ("ay evresi", "moon"),
            ("weather", "weather"),
            ("hava durumu", "weather"),
            ("wether", "weather"),
            ("pil", "battery"),
            ("battery level", "battery"),
            ("İşlemci", "cpu"),
            ("kronometre", "stopwatch"),
            ("ev işleri", "chores"),
            ("dünya saati", "world-clocks"),
            ("world clock", "world-clocks"),
            ("groceries", "groceries"),
            ("yapılacaklar listesi", "todo"),
        ] {
            assert_eq!(top(q), id, "{q}: {:?}", search(q, None, None).iter().take(3).map(|e| e.id).collect::<Vec<_>>());
        }
        assert!(search("xyzzy qwerty", None, None).is_empty());
        let system = search("", Some("system"), None);
        assert!(!system.is_empty() && system.iter().all(|e| e.category == "system"));
        let small = search("", None, Some("1x1"));
        assert!(!small.is_empty() && small.iter().all(|e| e.sizes.contains(&"1x1")));
        assert_eq!(search("", None, None).len(), ENTRIES.len());
    }

    /// Every line is short: the whole catalog costs little more than a line per entry.
    #[test]
    fn catalog_lines_are_compact() {
        let all = run_catalog(&json!({ "limit": 500 })).unwrap().text;
        assert_eq!(all.lines().count(), ENTRIES.len() + 1);
        for l in all.lines() {
            assert!(l.chars().count() <= 220, "{l}");
        }
        let some = run_catalog(&json!({ "query": "clock" })).unwrap().text;
        assert!(some.lines().count() <= LIMIT + 1 && some.contains("world-clocks"), "{some}");
        assert!(run_catalog(&json!({ "category": "space" })).is_err());
    }

    #[test]
    fn an_entry_is_its_kit_call() {
        let (args, tag, _) = kits::to_args(&json!({ "entry": "weather" })).unwrap();
        assert_eq!((tag["id"].as_str(), args["size"].as_str(), args["plate"].as_str()), (Some("weather"), Some("2x2"), Some("sky")));
        assert!(args["id"].as_str().unwrap().starts_with("weather") && tag["params"]["lat"].is_number());
        let (args, tag, _) = kits::to_args(&json!({ "entry": "weather", "size": "2x1", "params": { "place": "Ankara" }, "cell": [2, 0] })).unwrap();
        assert_eq!((tag["params"]["place"].as_str(), args["size"].as_str(), &args["cell"]), (Some("Ankara"), Some("2x1"), &json!([2, 0])));
        assert!(tag["params"]["lat"].is_number(), "the entry's other params stay");
        let (_, tag, notes) = kits::to_args(&json!({ "entry": "world-clock" })).unwrap();
        assert_eq!(tag["id"], "worldclock");
        assert!(notes.contains(&"entry world-clock->world-clocks".to_string()), "{notes:?}");
    }

    /// A widget added from the catalog carries a view for each of its other sizes, so a tile the user
    /// resizes shows the design made for that size (the shell refuses sizes a kit tile has no view for).
    #[test]
    fn an_added_entry_carries_a_view_for_each_of_its_sizes() {
        let mut faults = Vec::new();
        for e in ENTRIES {
            for size in e.sizes {
                let (args, _, _) = kits::to_args(&json!({ "entry": e.id, "size": size })).unwrap();
                let mut have: Vec<String> = args["views"].as_object().map(|v| v.keys().cloned().collect()).unwrap_or_default();
                have.push(args["size"].as_str().unwrap_or("").to_string());
                have.sort();
                let mut want: Vec<String> = e.sizes.iter().map(|s| s.to_string()).collect();
                want.sort();
                if have != want {
                    faults.push(format!("{} {size}: drawn at {have:?}, designed for {want:?}", e.id));
                }
            }
        }
        assert!(faults.is_empty(), "
{}", faults.join("
"));
    }

    #[test]
    fn unknown_entries_are_refused_with_near_ones() {
        let err = find("weathr station").map(|e| e.id).unwrap_err();
        assert!(err.contains("unknown catalog entry") && err.contains("weather"), "{err}");
        assert!(kits::to_args(&json!({ "entry": "spaceship" })).unwrap_err().contains("unknown catalog entry"));
        assert!(kits::to_args(&json!({ "entry": "moon", "kit": "moon" })).is_err());
        assert!(kits::to_args(&json!({})).unwrap_err().contains("entry"));
        assert!(run_spec(&json!({ "entry": "spaceship" })).is_err());
    }

    /// tile_spec at every size of every entry is the designed preview, and its views pass the checks
    /// render_ui runs on views.
    #[test]
    fn an_entry_spec_at_every_size_passes_the_checks() {
        let mut faults = Vec::new();
        for e in ENTRIES {
            for size in e.sizes {
                for tr in [false, true] {
                    let at = format!("{} {size}{}", e.id, if tr { " tr" } else { "" });
                    let (args, data, notes) = spec_args(e, &(e.params)(false), size, tr, true).unwrap();
                    let p = preview(e, size, tr).unwrap();
                    if args["size"] != *size || args["spec"] != p["spec"] || data != p["data"] || !notes.is_empty() {
                        faults.push(format!("{at}: not the designed preview"));
                    }
                    if args.get("source").is_some() == data.is_null() {
                        faults.push(format!("{at}: sample data exactly with a source"));
                    }
                    match crate::tiles::check_views(&args, size, &mut Vec::new()) {
                        Ok((_, lints)) if lints.is_empty() => {}
                        Ok((_, lints)) => faults.push(format!("{at}: {lints:?}")),
                        Err(why) => faults.push(format!("{at}: {why}")),
                    }
                }
            }
        }
        assert!(faults.is_empty(), "\n{}", faults.join("\n"));
        let (args, _, notes) = spec_args(find("moon").unwrap(), &json!({}), "4x2", false, false).unwrap();
        assert!(args.get("views").is_none() && args["size"] == "2x2" && notes[0].starts_with("size 4x2->2x2"), "{notes:?}");
    }
}
