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
            let text = std::fs::read_to_string(crate::fsops::home().join(".config/os/settings.json")).ok()?;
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
        "title" => ("Cutter", "Cutter"),
        "open" => ("Open", "Aç"),
        "add" => ("Add clips", "Klip ekle"),
        "undo" => ("Undo", "Geri al"),
        "redo" => ("Redo", "Yinele"),
        "split" => ("Split at the playhead", "Oynatma kafasında böl"),
        "delete" => ("Delete the clip or the marked range", "Klibi ya da işaretli aralığı sil"),
        "mark_in" => ("Mark in", "Giriş işareti"),
        "mark_out" => ("Mark out", "Çıkış işareti"),
        "snap" => ("Snapping", "Yakalama"),
        "zoom_in" => ("Zoom in", "Yakınlaştır"),
        "zoom_out" => ("Zoom out", "Uzaklaştır"),
        "play" => ("Play", "Oynat"),
        "pause" => ("Pause", "Duraklat"),
        "prev_frame" => ("Previous frame", "Önceki kare"),
        "next_frame" => ("Next frame", "Sonraki kare"),
        "ask" => ("Ask the agent for edits", "Ajandan kurgu önerisi iste"),
        "export" => ("Export", "Dışa aktar"),
        "cancel" => ("Cancel", "Vazgeç"),
        "speed" => ("Speed", "Hız"),
        "frame" => ("Frame", "Kadraj"),
        "source" => ("Source", "Kaynak"),
        "rotate" => ("Rotate", "Döndür"),
        "fades" => ("Fades", "Geçişler"),
        "fade_in" => ("In", "Giriş"),
        "fade_out" => ("Out", "Çıkış"),
        "title_text" => ("Title", "Başlık"),
        "ph_title" => ("A title over the picture", "Görüntünün üstüne bir başlık"),
        "top" => ("Top", "Üst"),
        "center" => ("Center", "Orta"),
        "bottom" => ("Bottom", "Alt"),
        "title_start" => ("Start the title at the playhead", "Başlığı oynatma kafasından başlat"),
        "remove_title" => ("Remove the title", "Başlığı kaldır"),
        "sound" => ("Sound", "Ses"),
        "keep" => ("Keep the sound", "Sesi koru"),
        "mute" => ("Mute", "Sesi kapat"),
        "replace" => ("Replace the sound", "Sesi değiştir"),
        "share" => ("Share", "Paylaş"),
        "share_hint" => ("H.264 MP4, up to 1080p", "H.264 MP4, en çok 1080p"),
        "high" => ("High quality", "Yüksek kalite"),
        "high_hint" => ("H.264 MP4 at full size", "Tam boyutta H.264 MP4"),
        "gif" => ("GIF", "GIF"),
        "gif_hint" => ("480 px, 15 fps, no sound", "480 px, 15 fps, sessiz"),
        "audio" => ("Audio only", "Yalnız ses"),
        "audio_hint" => ("AAC in .m4a", ".m4a içinde AAC"),
        "lossless" => ("Lossless copy: only keyframe cuts", "Kayıpsız kopya: yalnız anahtar kare kesimleri"),
        "encoder" => ("Encoder", "Kodlayıcı"),
        "saves_to" => ("Saves to", "Kaydedilecek yer"),
        "exporting" => ("Exporting", "Dışa aktarılıyor"),
        "exported" => ("Saved", "Kaydedildi"),
        "export_failed" => ("Export failed", "Dışa aktarma başarısız"),
        "cancelled" => ("Export cancelled", "Dışa aktarma iptal edildi"),
        "fallback" => ("The GPU encoder failed; encoding on the CPU", "GPU kodlayıcı başarısız; işlemcide kodlanıyor"),
        "show_file" => ("Show in Files", "Dosyalarda göster"),
        "empty" => ("No clips yet", "Henüz klip yok"),
        "empty_hint" => ("Open a video or drop clips here", "Bir video açın ya da klipleri buraya bırakın"),
        "cant_open" => ("Can't open this file", "Bu dosya açılamıyor"),
        "not_video" => ("Not a video", "Video değil"),
        "no_ffmpeg" => ("ffmpeg is not installed", "ffmpeg kurulu değil"),
        "sent_agent" => ("Sent to the agent", "Ajana gönderildi"),
        "ph_ask" => ("What should the edit do?", "Kurgu ne yapsın?"),
        "ask_about" => ("Ask about", "Sor:"),
        "agent_edits" => ("Edits from the agent", "Ajanın kurgusu"),
        "no_audio_preview" => ("Sound preview unavailable: playing the picture only", "Ses önizlemesi yok: yalnız görüntü oynatılıyor"),
        "nothing_to_export" => ("Nothing to export", "Dışa aktarılacak bir şey yok"),
        "needs_video" => ("A clip has no picture", "Bir klibin görüntüsü yok"),
        "no_sound" => ("The cut has no sound", "Kurguda ses yok"),
        "split_here" => ("Nothing to split here", "Burada bölünecek bir şey yok"),
        "marks_cleared" => ("Marks cleared", "İşaretler temizlendi"),
        "edits_bad" => ("The agent's edit list is not valid", "Ajanın kurgu listesi geçerli değil"),
        _ => (key, key),
    };
    match lang() {
        Lang::En => en,
        Lang::Tr => tr,
    }
}
