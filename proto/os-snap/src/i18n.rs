//! UI strings: English, with the Turkish next to each (one table). Icon-only keys use theirs as the
//! tooltip. Language: OS_LANG ("en" | "tr") or ~/.config/os/settings.json {"lang": "tr"}.
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq)]
pub enum Lang {
    En,
    Tr,
}

static RAW: OnceLock<Option<String>> = OnceLock::new();

/// The language as set (OS_LANG, else the settings file), e.g. "tr" or "de_DE.UTF-8".
pub fn raw() -> Option<&'static str> {
    RAW.get_or_init(|| {
        let from_env = std::env::var("OS_LANG").ok().filter(|s| !s.is_empty());
        let from_file = || {
            let text = std::fs::read_to_string(crate::fsops::home().join(".config/os/settings.json")).ok()?;
            let v: serde_json::Value = serde_json::from_str(&text).ok()?;
            v["lang"].as_str().map(str::to_string)
        };
        from_env.or_else(from_file)
    })
    .as_deref()
}

pub fn lang() -> Lang {
    match raw() {
        Some(l) if l.starts_with("tr") => Lang::Tr,
        _ => Lang::En,
    }
}

pub fn t(key: &'static str) -> &'static str {
    let (en, tr) = match key {
        // Tools
        "t_arrow" => ("Arrow", "Ok"),
        "t_rect" => ("Box", "Kutu"),
        "t_ellipse" => ("Ellipse", "Elips"),
        "t_pen" => ("Pen", "Kalem"),
        "t_text" => ("Text", "Metin"),
        "t_highlight" => ("Highlight", "Vurgula"),
        "t_pixelate" => ("Pixelate (redact)", "Pikselleştir (gizle)"),
        "t_step" => ("Numbered step", "Numaralı adım"),
        "t_crop" => ("Crop", "Kırp"),
        "t_ocr" => ("Read text", "Metni oku"),
        "h_arrow" => ("Drag from the note to what it points at", "Nottan gösterdiği yere sürükleyin"),
        "h_rect" => ("Drag a box", "Bir kutu sürükleyin"),
        "h_ellipse" => ("Drag an ellipse", "Bir elips sürükleyin"),
        "h_pen" => ("Draw freely", "Serbest çizin"),
        "h_text" => ("Click where the text goes", "Metnin gideceği yere tıklayın"),
        "h_highlight" => ("Drag over what matters", "Önemli yerin üzerine sürükleyin"),
        "h_pixelate" => ("Drag over what must not be seen", "Görünmemesi gereken yerin üzerine sürükleyin"),
        "h_step" => ("Click to place the next number", "Sıradaki numarayı koymak için tıklayın"),
        "h_crop" => ("Drag the part to keep", "Kalacak kısmı sürükleyin"),
        "h_ocr" => ("Drag a region to read only that", "Yalnızca orayı okumak için bir alan sürükleyin"),
        // Inks
        "ink_action" => ("Orange", "Turuncu"),
        "ink_agent" => ("Blue", "Mavi"),
        "ink_alert" => ("Red", "Kırmızı"),
        "ink_ink" => ("Ink", "Mürekkep"),
        // Actions
        "undo" => ("Undo", "Geri al"),
        "redo" => ("Redo", "Yinele"),
        "codes" => ("Find codes", "Kodları bul"),
        "copy" => ("Copy", "Kopyala"),
        "save" => ("Save", "Kaydet"),
        "pin" => ("Pin on screen", "Ekrana iğnele"),
        "ask" => ("Ask the agent", "Ajana sor"),
        "uncrop" => ("Undo the crop", "Kırpmayı geri al"),
        // Status
        "copied" => ("Copied", "Kopyalandı"),
        "saved" => ("Saved", "Kaydedildi"),
        "pinned" => ("Pinned", "İğnelendi"),
        "sent_agent" => ("Sent to the agent", "Ajana gönderildi"),
        "unsaved" => ("Not saved yet. Esc again closes", "Henüz kaydedilmedi. Tekrar Esc kapatır"),
        "no_tesseract" => ("Reading text needs tesseract", "Metin okumak için tesseract gerekli"),
        "no_zbar" => ("Finding codes needs zbar", "Kod bulmak için zbar gerekli"),
        "no_wl_copy" => ("Copying needs wl-clipboard", "Kopyalamak için wl-clipboard gerekli"),
        "failed" => ("That did not work", "Bu olmadı"),
        // The panel
        "p_text" => ("Text", "Metin"),
        "p_codes" => ("Codes", "Kodlar"),
        "reading" => ("Reading", "Okunuyor"),
        "no_text" => ("No text found", "Metin bulunamadı"),
        "no_codes" => ("No codes found", "Kod bulunamadı"),
        "copy_text" => ("Copy the text", "Metni kopyala"),
        "whole_shot" => ("Read the whole shot", "Tüm görüntüyü oku"),
        "open_link" => ("Open the link", "Bağlantıyı aç"),
        "open_confirm" => ("Open this link in the browser?", "Bu bağlantı tarayıcıda açılsın mı?"),
        "open" => ("Open", "Aç"),
        "cancel" => ("Cancel", "Vazgeç"),
        "close_panel" => ("Close", "Kapat"),
        // Text and asking
        "ph_text" => ("Type, then Enter", "Yazın, sonra Enter"),
        "ph_ask" => ("What should the agent look at?", "Ajan neye baksın?"),
        "ask_about" => ("Ask about this shot", "Bu görüntü hakkında sor"),
        "ask_default" => ("What is in this screenshot?", "Bu ekran görüntüsünde ne var?"),
        "cant_open" => ("Can't open this picture", "Bu resim açılamıyor"),
        // The launcher
        "title" => ("Screenshot", "Ekran görüntüsü"),
        "region" => ("Region", "Alan"),
        "window" => ("Window", "Pencere"),
        "screen" => ("Screen", "Ekran"),
        "record" => ("Record", "Kayıt"),
        "record_tip" => ("Record the screen", "Ekranı kaydet"),
        "open_file" => ("Open a picture", "Bir resim aç"),
        "delay" => ("Delay", "Gecikme"),
        "now" => ("Now", "Hemen"),
        // The recording control
        "pause" => ("Pause", "Duraklat"),
        "resume" => ("Resume", "Sürdür"),
        "stop" => ("Stop and save", "Durdur ve kaydet"),
        "rec_paused" => ("Paused", "Duraklatıldı"),
        "recording" => ("Recording", "Kaydediliyor"),
        // The pin
        "unpin" => ("Close the pin", "İğneyi kapat"),
        _ => (key, key),
    };
    match lang() {
        Lang::En => en,
        Lang::Tr => tr,
    }
}
