//! UI strings: English, with the Turkish next to each (one table). Icon-only keys use theirs as the
//! tooltip. Language: OS_LANG ("en" | "tr") or ~/.config/os/settings.json {"lang": "tr"}.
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
            let home = std::env::var_os("HOME")?;
            let text = std::fs::read_to_string(std::path::Path::new(&home).join(".config/os/settings.json")).ok()?;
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
        "title" => ("System", "Sistem"),
        "cpu" => ("CPU", "İşlemci"),
        "memory" => ("Memory", "Bellek"),
        "swap" => ("Swap", "Takas"),
        "disk" => ("Disk", "Disk"),
        "network" => ("Network", "Ağ"),
        "temps" => ("Temperature", "Sıcaklık"),
        "gpu" => ("GPU", "GPU"),
        "battery" => ("Battery", "Pil"),
        "read" => ("Read", "Okuma"),
        "write" => ("Write", "Yazma"),
        "down" => ("Down", "İnen"),
        "up" => ("Up", "Giden"),
        "load" => ("Load", "Yük"),
        "vram" => ("VRAM", "VRAM"),
        "charging" => ("Charging", "Şarj oluyor"),
        "on_battery" => ("On battery", "Pilde"),
        "no_sensors" => ("No sensors", "Sensör yok"),
        "col_name" => ("Name", "Ad"),
        "col_user" => ("User", "Kullanıcı"),
        "col_pid" => ("PID", "PID"),
        "col_cpu" => ("CPU", "CPU"),
        "col_mem" => ("Memory", "Bellek"),
        "ph_filter" => ("Filter processes", "İşlemleri süz"),
        "pause" => ("Pause", "Duraklat"),
        "resume" => ("Resume", "Sürdür"),
        "ask" => ("Ask the agent about this", "Bunu ajana sor"),
        "end" => ("End process", "İşlemi sonlandır"),
        "end_short" => ("End", "Sonlandır"),
        "force_short" => ("Force", "Zorla"),
        "cancel" => ("Cancel", "Vazgeç"),
        "ask_end" => ("End", "Sonlandırılsın mı:"),
        "ask_force" => ("Still running. Force quit", "Hâlâ çalışıyor. Zorla kapatılsın mı:"),
        "protected" => ("This process can't be ended here", "Bu işlem buradan sonlandırılamaz"),
        "kernel" => ("A kernel thread can't be ended", "Çekirdek iş parçacığı sonlandırılamaz"),
        "ended" => ("Ended", "Sonlandırıldı"),
        "sent_agent" => ("Sent to the agent", "Ajana gönderildi"),
        "no_match" => ("No process matches", "Eşleşen işlem yok"),
        _ => (key, key),
    };
    match lang() {
        Lang::En => en,
        Lang::Tr => tr,
    }
}
