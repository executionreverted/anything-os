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
        "title" => ("Models", "Modeller"),
        "tab_library" => ("Library", "Kitaplık"),
        "tab_installed" => ("Installed", "Yüklü"),
        "tab_running" => ("In memory", "Bellekte"),
        "tab_chat" => ("Chat", "Sohbet"),
        "tab_server" => ("Server", "Sunucu"),
        "refresh" => ("Refresh", "Yenile"),
        // Engine
        "engine" => ("Engine", "Motor"),
        "running" => ("Running", "Çalışıyor"),
        "stopped" => ("Stopped", "Durdu"),
        "not_installed" => ("Not installed", "Yüklü değil"),
        "no_service" => ("No service", "Hizmet yok"),
        "start" => ("Start the engine", "Motoru başlat"),
        "stop" => ("Stop the engine", "Motoru durdur"),
        "started" => ("Engine started", "Motor başladı"),
        "stopped_ok" => ("Engine stopped", "Motor durdu"),
        "api_down" => ("The API does not answer", "API yanıt vermiyor"),
        "gpu" => ("GPU", "GPU"),
        "cpu_only" => ("CPU only", "Yalnız işlemci"),
        "vram" => ("Vram", "Vram"),
        "ram" => ("Memory", "Bellek"),
        "integrated" => ("Integrated, shares memory", "Tümleşik, belleği paylaşır"),
        "no_driver" => ("Its driver is not loaded", "Sürücüsü yüklü değil"),
        "downloads" => ("Downloads", "İndirmeler"),
        "loaded_short" => ("In memory", "Bellekte"),
        "nothing_loaded" => ("Nothing in memory", "Bellekte bir şey yok"),
        // Install
        "install_title" => ("Ollama runs the models", "Modelleri Ollama çalıştırır"),
        "install_body" => (
            "It is not installed. The package for this machine is picked from its GPU; a terminal shows what pacman installs and asks before anything changes.",
            "Yüklü değil. Bu makinenin paketi GPU'suna göre seçildi; bir terminal pacman'ın ne kuracağını gösterir ve bir şey değişmeden önce sorar.",
        ),
        "install" => ("Install", "Yükle"),
        "install_ask" => ("Open a terminal to install", "Yüklemek için terminal açılsın mı:"),
        "install_term" => ("Install Ollama", "Ollama'yı yükle"),
        "recommended" => ("Recommended", "Önerilen"),
        "opened_terminal" => ("Opened in a terminal", "Terminalde açıldı"),
        "press_enter" => ("Press Enter to close", "Kapatmak için Enter'a bas"),
        "pkg_cuda" => ("NVIDIA, CUDA", "NVIDIA, CUDA"),
        "pkg_rocm" => ("AMD, ROCm", "AMD, ROCm"),
        "pkg_vulkan" => ("Vulkan, integrated GPUs", "Vulkan, tümleşik GPU'lar"),
        "pkg_cpu" => ("CPU only", "Yalnız işlemci"),
        // Library
        "src_ollama" => ("Ollama", "Ollama"),
        "src_hf" => ("Hugging Face", "Hugging Face"),
        "ph_search" => ("Search models", "Model ara"),
        "ph_search_hf" => ("Search GGUF repos", "GGUF depolarında ara"),
        "builtin" => ("Built-in list, ollama.com did not answer", "Yerleşik liste, ollama.com yanıt vermedi"),
        "searching" => ("Searching", "Aranıyor"),
        "no_results" => ("No models match", "Eşleşen model yok"),
        "pick_model" => ("Pick a model to see its sizes", "Boyutlarını görmek için bir model seç"),
        "loading" => ("Loading", "Yükleniyor"),
        "pull" => ("Download", "İndir"),
        "pulled" => ("Downloaded", "İndirildi"),
        "pulling" => ("Downloading", "İndiriliyor"),
        "cancel_pull" => ("Cancel the download", "İndirmeyi iptal et"),
        "cancelled" => ("Download cancelled", "İndirme iptal edildi"),
        "fit_gpu" => ("Fits on GPU", "GPU'ya sığar"),
        "fit_partial" => ("Partial offload", "Kısmen GPU'da"),
        "fit_cpu" => ("CPU only", "Yalnız işlemci"),
        "fit_big" => ("Too big", "Çok büyük"),
        "fit_note" => ("Estimate at 8K context: the file, its context cache and the runtime", "8K bağlamda tahmin: dosya, bağlam belleği ve çalışma payı"),
        "downloads_n" => ("downloads", "indirme"),
        "parts" => ("parts", "parça"),
        "no_quants" => ("No GGUF files in this repo", "Bu depoda GGUF dosyası yok"),
        "engine_needed" => ("Install and start Ollama to download", "İndirmek için Ollama'yı yükleyip başlat"),
        // Installed
        "col_name" => ("Name", "Ad"),
        "col_params" => ("Params", "Parametre"),
        "col_quant" => ("Quant", "Nicem"),
        "col_size" => ("Size", "Boyut"),
        "on_disk" => ("On disk", "Diskte"),
        "none_installed" => ("No models yet. Find one in the library.", "Henüz model yok. Kitaplıktan bir tane bul."),
        "load" => ("Load into memory", "Belleğe yükle"),
        "pin" => ("Keep in memory", "Bellekte tut"),
        "unpin" => ("Let it unload when idle", "Boştayken boşaltılsın"),
        "unload" => ("Unload", "Boşalt"),
        "settings" => ("Settings", "Ayarlar"),
        "use_agent" => ("Use as the agent's local fallback", "Ajanın yerel yedeği yap"),
        "agent_on" => ("The OS agent uses it", "OS ajanı kullanıyor"),
        "use_agent_main" => ("Make it the agent's model", "Ajanın modeli yap"),
        "agent_main_on" => ("The agent's conversation runs on it", "Ajanın sohbeti bunda çalışıyor"),
        "agent_added" => ("Added as the agent's local fallback", "Ajanın yerel yedeği olarak eklendi"),
        "agent_main_set" => ("The agent's conversation runs on it now", "Ajanın sohbeti artık bunda çalışıyor"),
        "agent_main_cleared" => ("The agent follows its provider list again", "Ajan yeniden sağlayıcı listesini izliyor"),
        "agent_reconnecting" => ("The agent reconnects", "Ajan yeniden bağlanıyor"),
        "delete" => ("Delete", "Sil"),
        "delete_ask" => ("Delete", "Silinsin mi:"),
        "deleted" => ("Deleted", "Silindi"),
        "loaded" => ("Loaded", "Yüklendi"),
        "unloaded" => ("Unloaded", "Boşaltıldı"),
        "pinned" => ("Kept in memory", "Bellekte tutuluyor"),
        "cancel" => ("Cancel", "Vazgeç"),
        // Settings
        "set_title" => ("Settings of", "Ayarları:"),
        "set_help" => (
            "Saved as a model of its own, os-<name> (an Ollama Modelfile variant): every app, the OS agent too, gets these settings by its name. The original stays as it is.",
            "Kendi adıyla bir model olarak kaydedilir, os-<ad> (Ollama Modelfile türevi): OS ajanı dahil her uygulama bu ayarları bu adla alır. Asıl model olduğu gibi kalır.",
        ),
        "ctx" => ("Context length", "Bağlam uzunluğu"),
        "ngl" => ("GPU layers", "GPU katmanı"),
        "temp" => ("Temperature", "Sıcaklık"),
        "top_p" => ("Top p", "Top p"),
        "repeat" => ("Repeat penalty", "Tekrar cezası"),
        "system" => ("System prompt", "Sistem istemi"),
        "default" => ("Default", "Varsayılan"),
        "save_variant" => ("Save", "Kaydet"),
        "saved_as" => ("Saved as", "Kaydedildi:"),
        "max_ctx" => ("Model maximum", "Model sınırı"),
        "bad_ctx" => ("Context length: 256 to 1048576", "Bağlam uzunluğu: 256 ile 1048576 arası"),
        "bad_gpu" => ("GPU layers: 0 to 999", "GPU katmanı: 0 ile 999 arası"),
        "bad_temp" => ("Temperature: 0 to 2", "Sıcaklık: 0 ile 2 arası"),
        "bad_top_p" => ("Top p: 0 to 1", "Top p: 0 ile 1 arası"),
        "bad_repeat" => ("Repeat penalty: 0.5 to 2", "Tekrar cezası: 0,5 ile 2 arası"),
        "bad_system" => ("The system prompt is too long", "Sistem istemi çok uzun"),
        "bad_number" => ("Not a number", "Sayı değil"),
        // Running
        "col_gpu" => ("On GPU", "GPU'da"),
        "col_ctx" => ("Context", "Bağlam"),
        "col_expires" => ("Unloads", "Boşalır"),
        "kept" => ("Kept", "Tutuluyor"),
        // Chat
        "ph_chat" => ("Ask the model", "Modele sor"),
        "send" => ("Send", "Gönder"),
        "stop_chat" => ("Stop", "Durdur"),
        "clear" => ("New chat", "Yeni sohbet"),
        "tps" => ("Tokens per second", "Saniyede jeton"),
        "pick_chat" => ("Download a model to chat with it", "Sohbet için bir model indir"),
        "chat_empty" => ("Try the model: an answer streams here with its speed.", "Modeli dene: yanıt hızıyla birlikte burada akar."),
        // Server
        "endpoint" => ("Endpoint", "Uç nokta"),
        "api" => ("Ollama API", "Ollama API"),
        "openai" => ("OpenAI compatible", "OpenAI uyumlu"),
        "bind" => ("Listens on", "Dinlediği yer"),
        "bind_local" => ("This machine", "Bu makine"),
        "bind_lan" => ("Local network", "Yerel ağ"),
        "lan_ask" => (
            "Open the API to the local network? Anyone on it can run and download models; there is no password.",
            "API yerel ağa açılsın mı? Ağdaki herkes model çalıştırıp indirebilir; parola yok.",
        ),
        "lan_warn" => ("Anyone on the network can use it", "Ağdaki herkes kullanabilir"),
        "open_lan" => ("Open", "Aç"),
        "applied" => ("Applied", "Uygulandı"),
        "origins" => ("Allowed origins", "İzinli kaynaklar"),
        "ph_origins" => ("http://app.local, app://obsidian.md", "http://app.local, app://obsidian.md"),
        "apply" => ("Apply", "Uygula"),
        "models_dir" => ("Models folder", "Model klasörü"),
        "snippets" => ("Use it from code", "Koddan kullan"),
        "copy" => ("Copy", "Kopyala"),
        "copied" => ("Copied", "Kopyalandı"),
        "requests" => ("Requests", "İstekler"),
        "no_requests" => ("No requests in the log yet", "Kayıtta henüz istek yok"),
        "llama" => ("llama.cpp server", "llama.cpp sunucusu"),
        "llama_note" => ("Advanced: one GGUF file on its own port, with your flags", "Gelişmiş: kendi bayraklarınla, kendi portunda tek bir GGUF dosyası"),
        "llama_missing" => ("llama.cpp is not installed", "llama.cpp yüklü değil"),
        "llama_file" => ("GGUF file", "GGUF dosyası"),
        "ph_llama_file" => ("/home/you/Models/model.gguf", "/home/sen/Models/model.gguf"),
        "port" => ("Port", "Port"),
        "llama_start" => ("Start llama-server", "llama-server'ı başlat"),
        "llama_stop" => ("Stop llama-server", "llama-server'ı durdur"),
        "llama_running" => ("Serving on", "Sunuyor:"),
        "llama_exited" => ("Stopped", "Durdu"),
        "llama_bad_file" => ("A full path to a .gguf file", ".gguf dosyasının tam yolu"),
        "llama_no_file" => ("That file does not exist", "Bu dosya yok"),
        "llama_bad_port" => ("A port from 1024, not 11434", "1024'ten büyük bir port, 11434 olmasın"),
        _ => (key, key),
    };
    match lang() {
        Lang::En => en,
        Lang::Tr => tr,
    }
}
