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
        about: ("The date, large, and the reminders ahead", "Büyük tarih ve sıradaki hatırlatmalar"),
        category: "time",
        sizes: &["2x2", "4x2"],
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
        sizes: &["2x2"],
        params: clocks_params,
        preview: clocks_preview,
        plate: None,
    },
    Entry {
        id: "two-clocks",
        kit: "zones",
        name: ("Two clocks", "İki saat"),
        about: ("Home and one far place side by side", "Evin ve uzaktaki bir yerin saati yan yana"),
        category: "time",
        sizes: &["2x1"],
        params: clocks2_params,
        preview: clocks2_preview,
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
        sizes: &["2x2"],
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
        about: ("The battery's charge as a ring of dots", "Pilin şarjı bir nokta halkası olarak"),
        category: "system",
        sizes: &["2x1", "1x1"],
        params: |_| json!({ "metric": "battery" }),
        preview: |_| json!({ "v": 76, "status": "Discharging" }),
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
        id: "sticky",
        kit: "sticky",
        name: ("Sticky note", "Yapışkan not"),
        about: ("One note on yellow paper, rewritten in place", "Sarı kağıtta tek not, yerinde yeniden yazılır"),
        category: "productivity",
        sizes: &["2x1"],
        params: no_params,
        preview: none,
        plate: Some("yellow"),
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
        about: ("The month so far, a day a dot", "Ayın geçen kısmı, bir gün bir nokta"),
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
        about: ("Start, stop and read the time", "Başlat, durdur ve süreyi oku"),
        category: "time",
        sizes: &["2x1"],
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
        sizes: &["2x2"],
        params: no_params,
        preview: none,
        plate: None,
    },
    Entry {
        id: "quick-notes",
        kit: "notes",
        name: ("Quick notes", "Hızlı notlar"),
        about: ("Short notes saved on this machine", "Bu makinede saklanan kısa notlar"),
        category: "productivity",
        sizes: &["2x2", "3x2"],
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
        sizes: &["2x2"],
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
        sizes: &["3x2"],
        params: no_params,
        preview: none,
        plate: None,
    },
    Entry {
        id: "bookmarks",
        kit: "links",
        name: ("Bookmarks", "Yer imleri"),
        about: ("Icon keys that open your sites", "Sitelerini açan simge tuşları"),
        category: "productivity",
        sizes: &["2x1"],
        params: |_| json!({ "links": [{ "label": "Wikipedia", "url": "https://wikipedia.org" }, { "label": "OpenStreetMap", "url": "https://openstreetmap.org" }, { "label": "Hacker News", "url": "https://news.ycombinator.com" }] }),
        preview: none,
        plate: None,
    },
    Entry {
        id: "km-mi",
        kit: "converter",
        name: ("Kilometres to miles", "Kilometre mil"),
        about: ("Type kilometres, read miles", "Kilometre yaz, mili oku"),
        category: "productivity",
        sizes: &["2x1"],
        params: |_| json!({ "pair": "km-mi" }),
        preview: none,
        plate: None,
    },
    Entry {
        id: "c-f",
        kit: "converter",
        name: ("Celsius to Fahrenheit", "Celsius Fahrenheit"),
        about: ("Type degrees C, read degrees F", "Santigrat yaz, Fahrenheit oku"),
        category: "productivity",
        sizes: &["2x1"],
        params: |_| json!({ "pair": "c-f" }),
        preview: none,
        plate: None,
    },
    Entry {
        id: "kg-lb",
        kit: "converter",
        name: ("Kilograms to pounds", "Kilogram libre"),
        about: ("Type kilograms, read pounds", "Kilogram yaz, librayı oku"),
        category: "productivity",
        sizes: &["2x1"],
        params: |_| json!({ "pair": "kg-lb" }),
        preview: none,
        plate: None,
    },
    Entry {
        id: "habits",
        kit: "habits",
        name: ("Habits", "Alışkanlıklar"),
        about: ("Mark a habit done and see today's tally", "Alışkanlığı işaretle, bugünün sayısını gör"),
        category: "health",
        sizes: &["2x2", "3x2"],
        params: |tr| json!({ "habits": if tr { ["Su", "Yürüyüş", "Okuma"] } else { ["Water", "Walk", "Read"] } }),
        preview: none,
        plate: None,
    },
    Entry {
        id: "water",
        kit: "counter",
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
        about: ("Log what you spend and see the sums", "Harcadığını kaydet, toplamları gör"),
        category: "money",
        sizes: &["3x2"],
        params: no_params,
        preview: none,
        plate: None,
    },
    Entry {
        id: "savings",
        kit: "counter",
        name: ("Savings jar", "Birikim kutusu"),
        about: ("Put money in, watch the jar fill", "Para ekle, kutunun dolmasını izle"),
        category: "money",
        sizes: &["2x2"],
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
        about: ("The time, large, and the date", "Büyük saat ve tarih"),
        category: "time",
        sizes: &["2x1", "1x1", "2x2"],
        params: no_params,
        preview: none,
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
        preview: |_| json!({ "title": "Blue in Green", "artist": "Miles Davis", "art": "", "progress": 42, "time": "1:24 / 3:20", "playing": true, "toggle": "Pause" }),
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
        preview: |_| json!({ "d": 2, "hm": "52:14", "rest": "04:14", "since": "Wed 11:20" }),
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
        sizes: &["2x2"],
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
        id: "media-keys",
        kit: "mediakeys",
        name: ("Media keys", "Medya tuşları"),
        about: ("Previous, play or pause, next", "Önceki, çal ya da duraklat, sonraki"),
        category: "media",
        sizes: &["2x1"],
        params: no_params,
        preview: none,
        plate: None,
    },
    Entry {
        id: "downloads",
        kit: "folder",
        name: ("Downloads", "İndirilenler"),
        about: ("How many files wait and the newest ones", "Kaç dosya bekliyor, en yeniler"),
        category: "productivity",
        sizes: &["2x1", "2x2"],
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
        sizes: &["2x1", "2x2"],
        params: |_| json!({ "dir": "Pictures" }),
        preview: |_| folder_preview("Pictures"),
        plate: None,
    },
    Entry {
        id: "calendar",
        kit: "month",
        name: ("Month", "Ay takvimi"),
        about: ("This month, today ringed", "Bu ay, bugün halkalı"),
        category: "time",
        sizes: &["2x2"],
        params: no_params,
        preview: none,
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
        about: ("Two dice and their total", "İki zar ve toplamları"),
        category: "fun",
        sizes: &["2x1", "2x2"],
        params: |_| json!({ "kind": "dice" }),
        preview: none,
        plate: None,
    },
    Entry {
        id: "coin",
        kit: "chance",
        name: ("Coin flip", "Yazı tura"),
        about: ("Heads or tails, and how many flips", "Yazı mı tura mı, kaç kez atıldı"),
        category: "fun",
        sizes: &["2x1", "2x2"],
        params: |_| json!({ "kind": "coin" }),
        preview: none,
        plate: None,
    },
    Entry {
        id: "decide",
        kit: "chance",
        name: ("Decide", "Karar ver"),
        about: ("Ask a yes or no question and press", "Evet ya da hayır sorusu sor ve bas"),
        category: "fun",
        sizes: &["2x1", "2x2"],
        params: |_| json!({ "kind": "decide" }),
        preview: none,
        plate: None,
    },
    Entry {
        id: "tip",
        kit: "bill",
        name: ("Tip", "Bahşiş"),
        about: ("A tip and a total from the bill you type", "Yazdığın hesaptan bahşiş ve toplam"),
        category: "money",
        sizes: &["2x2"],
        params: |_| json!({ "mode": "tip" }),
        preview: none,
        plate: None,
    },
    Entry {
        id: "split-bill",
        kit: "bill",
        name: ("Split a bill", "Hesabı böl"),
        about: ("What each person pays", "Kişi başı ne düşer"),
        category: "money",
        sizes: &["2x2"],
        params: |_| json!({ "mode": "split" }),
        preview: none,
        plate: None,
    },
    Entry {
        id: "payday",
        kit: "until",
        name: ("Payday", "Maaş günü"),
        about: ("Days and hours to the first of the month", "Ayın birine kalan gün ve saat"),
        category: "money",
        sizes: &["2x2"],
        params: payday_params,
        preview: none,
        plate: None,
    },
    Entry {
        id: "groceries",
        kit: "tick",
        name: ("Groceries", "Market"),
        about: ("A shopping list to tick off", "İşaretlenecek alışveriş listesi"),
        category: "home",
        sizes: &["2x2"],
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
        sizes: &["2x2"],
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
        id: "sheets",
        kit: "since",
        name: ("Sheets changed", "Çarşaf değişti"),
        about: ("Days since the bed had fresh sheets", "Yatak çarşafı değişeli kaç gün oldu"),
        category: "home",
        sizes: &["2x1", "2x2"],
        params: |tr| json!({ "label": if tr { "Çarşaf değişti" } else { "Sheets changed" } }),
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
        id: "breathe",
        kit: "timer",
        name: ("Breathe", "Nefes"),
        about: ("Two minutes to slow down", "Yavaşlamak için iki dakika"),
        category: "health",
        sizes: &["2x1"],
        params: |tr| json!({ "mode": "countdown", "minutes": 2, "label": if tr { "Nefes" } else { "Breathe" } }),
        preview: none,
        plate: None,
    },
    Entry {
        id: "eye-rest",
        kit: "timer",
        name: ("Eye rest", "Göz dinlendirme"),
        about: ("Twenty minutes, then look far away", "Yirmi dakika, sonra uzağa bak"),
        category: "health",
        sizes: &["2x1"],
        params: |tr| json!({ "mode": "countdown", "minutes": 20, "label": if tr { "Göz dinlendirme" } else { "Eye rest" } }),
        preview: none,
        plate: None,
    },
    Entry {
        id: "snake",
        kit: "snake",
        name: ("Snake", "Yılan"),
        about: ("The classic on a dot grid, arrows play", "Nokta ızgarasında klasik oyun, oklarla oyna"),
        category: "fun",
        sizes: &["2x2", "3x2"],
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
        sizes: &["2x2", "3x2"],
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
        id: "dev-time",
        kit: "devtime",
        name: ("Dev time", "Geliştirici saati"),
        about: ("UTC and the unix timestamp", "UTC ve unix zaman damgası"),
        category: "developer",
        sizes: &["2x1", "1x1"],
        params: no_params,
        preview: |_| json!({ "utc": "13:32", "unix": "1796391120" }),
        plate: None,
    },
    Entry {
        id: "inbox-note",
        kit: "notes",
        name: ("Inbox note", "Gelen not"),
        about: ("A line a time, added to ~/Notes/inbox.md", "Satır satır, ~/Notes/inbox.md dosyasına eklenir"),
        category: "productivity",
        sizes: &["2x2"],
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
        sizes: &["2x1", "2x2"],
        params: |_| json!({ "dir": "Music" }),
        preview: |_| folder_preview("Music"),
        plate: None,
    },
    Entry {
        id: "coffee",
        kit: "counter",
        name: ("Coffee", "Kahve"),
        about: ("Cups today, against a goal of four", "Bugünkü fincanlar, hedef dört"),
        category: "health",
        sizes: &["2x1", "2x2"],
        params: |tr| json!({ "label": if tr { "Kahve" } else { "Coffee" }, "goal": 4 }),
        preview: none,
        plate: None,
    },
    Entry {
        id: "laundry",
        kit: "timer",
        name: ("Laundry", "Çamaşır"),
        about: ("Forty-five minutes until the wash is done", "Yıkama bitene kırk beş dakika"),
        category: "home",
        sizes: &["2x1"],
        params: |tr| json!({ "mode": "countdown", "minutes": 45, "label": if tr { "Çamaşır" } else { "Laundry" } }),
        preview: none,
        plate: None,
    },
    Entry {
        id: "tea",
        kit: "timer",
        name: ("Tea", "Çay"),
        about: ("Four minutes for the tea to steep", "Çayın demlenmesi için dört dakika"),
        category: "home",
        sizes: &["2x1"],
        params: |tr| json!({ "mode": "countdown", "minutes": 4, "label": if tr { "Çay" } else { "Tea" } }),
        preview: none,
        plate: None,
    },
    Entry {
        id: "packing",
        kit: "tick",
        name: ("Packing list", "Bavul listesi"),
        about: ("Things to pack, ticked off", "Bavula girecekler, işaretlenir"),
        category: "home",
        sizes: &["2x2"],
        params: |tr| json!({ "title": if tr { "Bavul" } else { "Packing" }, "items": if tr { ["Pasaport", "Şarj aleti", "Diş fırçası", "Ceket", "Kulaklık", "İlaçlar", "Cüzdan", "Gözlük"] } else { ["Passport", "Charger", "Toothbrush", "Jacket", "Headphones", "Medicine", "Wallet", "Glasses"] } }),
        preview: none,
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

fn clocks_params(tr: bool) -> Value {
    json!({ "zones": ["Europe/Istanbul", "Europe/London", "America/New_York", "Asia/Tokyo"],
            "labels": if tr { ["İstanbul", "Londra", "New York", "Tokyo"] } else { ["Istanbul", "London", "New York", "Tokyo"] } })
}

fn clocks_preview(tr: bool) -> Value {
    let (a, b) = if tr { ("Per", "Cum") } else { ("Thu", "Fri") };
    json!({ "t0": "17:32", "d0": a, "t1": "14:32", "d1": a, "t2": "09:32", "d2": a, "t3": "23:32", "d3": b })
}

fn clocks2_params(tr: bool) -> Value {
    json!({ "zones": ["Europe/Istanbul", "America/New_York"], "labels": if tr { ["İstanbul", "New York"] } else { ["Istanbul", "New York"] } })
}

fn clocks2_preview(tr: bool) -> Value {
    let a = if tr { "Per" } else { "Thu" };
    json!({ "t0": "17:32", "d0": a, "t1": "09:32", "d1": a })
}

fn progress_preview(n: usize, now: usize, pct: &str, left: u32) -> Value {
    json!({ "pct": pct, "now": now, "left": left, "cells": (0..n).map(|i| u8::from(i < now)).collect::<Vec<_>>() })
}

/// The next new year, local midnight; the kit shows the moment's name as the tile's title only.
fn countdown_params(tr: bool) -> Value {
    use chrono::Datelike;
    let year = chrono::Local::now().year() + 1;
    json!({ "to": format!("{year}-01-01T00:00"), "label": if tr { "Yeni yıl" } else { "New year" } })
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

fn weather_preview() -> Value {
    json!({
        "current": { "temperature_2m": 14.2, "apparent_temperature": 12.8, "relative_humidity_2m": 71, "wind_speed_10m": 13.0, "weather_code": 2 },
        "hourly": { "time": (0..12).map(|h| format!("2026-12-04T{:02}:00", 12 + h % 12)).collect::<Vec<_>>(),
                    "temperature_2m": [14.2, 14.6, 15.1, 15.0, 14.4, 13.6, 12.9, 12.1, 11.6, 11.2, 10.9, 10.7] },
        "daily": { "temperature_2m_max": [15.4], "temperature_2m_min": [9.8], "precipitation_probability_max": [20] }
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

/// The next first of the month, local midnight.
fn payday_params(tr: bool) -> Value {
    use chrono::Datelike;
    let now = chrono::Local::now();
    let (y, m) = if now.month() == 12 { (now.year() + 1, 1) } else { (now.year(), now.month() + 1) };
    json!({ "to": format!("{y}-{m:02}-01T00:00"), "label": if tr { "Maaş günü" } else { "Payday" } })
}

fn sky_preview() -> Value {
    json!({
        "current": { "temperature_2m": 14.2, "apparent_temperature": 12.8, "relative_humidity_2m": 71, "wind_speed_10m": 13.0, "wind_gusts_10m": 27.0 },
        "hourly": { "temperature_2m": [14.2, 14.6, 15.1, 15.0, 14.4, 13.6, 12.9, 12.1, 11.6, 11.2, 10.9, 10.7] },
        "daily": { "sunrise": ["2026-12-04T07:12"], "sunset": ["2026-12-04T16:51"], "uv_index_max": [1.4], "precipitation_probability_max": [20] }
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
    let kit = kits::find(e.kit).ok().filter(|k| k.id == e.kit).ok_or_else(|| format!("{}: no kit \"{}\"", e.id, e.kit))?;
    let args = kits::expand_in(kit, Some(&(e.params)(tr)), size, tr)?.args;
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
            "sizes": e.sizes, "params": (e.params)(tr), "plate": e.plate, "previews": previews,
        }));
    }
    json!({ "lang": if tr { "tr" } else { "en" }, "categories": categories, "entries": entries })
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
        assert_eq!(cats.len(), 10);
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
        let v = preview(e, size, tr)?;
        let spec = &v["spec"];
        if v["size"].as_str() != Some(size) {
            return Err(format!("the kit drew {} instead", v["size"]));
        }
        let r = Report::check(spec, "spec");
        if !r.errors.is_empty() {
            return Err(format!("{:?}", r.errors));
        }
        let verdict = crate::taste::judge(spec, "spec", size, true);
        if !verdict.errors.is_empty() || !verdict.lints.is_empty() {
            return Err(format!("{:?} {:?}", verdict.errors, verdict.lints));
        }
        if verdict.size != size {
            return Err(format!("the content fits a smaller size: {:?}", verdict.fixed));
        }
        let (share, cuts) = crate::taste::fill_share(spec, size);
        if !cuts.is_empty() {
            return Err(format!("cut off: {cuts:?}"));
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
        for e in ENTRIES.iter().filter(|e| ["progress", "moon", "today", "uptime", "dateinfo", "brightness", "processes", "folder", "load", "devtime"].contains(&e.kit)) {
            let v = preview(e, e.sizes[0], false).unwrap();
            let out = crate::probe::fetch(&v["source"]).unwrap_or_else(|| panic!("{}: no command", e.id));
            let out = out.unwrap_or_else(|why| panic!("{}: {why}", e.id));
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
}
