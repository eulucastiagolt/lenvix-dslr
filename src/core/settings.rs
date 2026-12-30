//! Persistência do estado do aplicativo em `~/.config/lenvix/settings.conf`
//! (Fase 3c). Uma linha por chave `chave=valor`; arquivo ausente = defaults.
//! Escrita atômica (tmp + rename) e silenciosa (settings nunca derrubam o app).

use std::path::PathBuf;

pub const VIDEO_SIZES: &[(u32, u32)] = &[
    (1280, 720), (1920, 1080), (960, 540), (720, 1280),
    (1080, 1920), (1080, 1080), (1440, 1080), (1080, 1440),
];

#[derive(Debug, Clone)]
pub struct Settings {
    pub fps: u32,
    pub webcam: bool,
    pub mirror: bool,
    pub zoom: f32,
    pub pan_x: i16,
    pub pan_y: i16,
    pub out: Option<(u32, u32)>,
    pub last_native: Option<(u32, u32)>,
    pub webcam_out: Option<(u32, u32)>,
    pub autoconnect: bool,
    pub video_device: u32,
    pub audio_source: String,
    pub video_format: String,
    pub visible_controls: Vec<String>,
    /// Idioma da UI ("") = segue o ambiente (LC_ALL/LANG). Ex.: "pt_BR".
    pub language: String,
    /// Suspender processamento do preview ao minimizar ou perder foco para poupar CPU/RAM.
    pub auto_suspend_preview: bool,
    /// Efeito de fundo virtual: "off", "blur", "image".
    pub background_mode: String,
    /// Densidade de desfoque (1 a 100).
    pub blur_density: u32,
    /// Caminho da imagem de fundo personalizada.
    pub background_image: String,
    /// Usar aceleração por hardware (GPU) sempre que disponível.
    pub use_gpu: bool,
    /// Manter aplicativo em segundo plano na bandeja ao fechar a janela.
    pub keep_in_background: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            fps: 30,
            last_native: None,
            webcam_out: None,
            webcam: cfg!(target_os = "linux"),
            mirror: false,
            zoom: 1.0,
            pan_x: 0,
            pan_y: 0,
            out: Some((1920, 1080)), // 16:9 por padrão!
            autoconnect: false,
            video_device: 9,
            audio_source: if cfg!(windows) { "none" } else { "default" }.into(),
            video_format: "mp4".into(),
            visible_controls: default_visible_controls(),
            language: String::new(),
            auto_suspend_preview: true,
            background_mode: "off".into(),
            blur_density: 40,
            background_image: String::new(),
            use_gpu: true,
            keep_in_background: cfg!(any(windows, target_os = "linux")),
        }
    }
}

pub fn default_visible_controls() -> Vec<String> {
    vec![
        "iso".into(),
        "shutterspeed".into(),
        "aperture".into(),
        "whitebalance".into(),
        "focusmode".into(),
        "exposurecompensation".into(),
        "imageformat".into(),
    ]
}

/// Pasta de config do app: $XDG_CONFIG_HOME/lenvix (fallback ~/.config/lenvix,
/// /tmp quando HOME indisponível). Usada também pelo log de disco.
#[cfg(not(windows))]
pub fn dir() -> PathBuf {
    let base = std::env::var("XDG_CONFIG_HOME")
        .or_else(|_| std::env::var("HOME").map(|h| format!("{h}/.config")))
        .unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(base).join("lenvix")
}

#[cfg(windows)]
pub fn dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(gtk4::glib::user_config_dir)
        .join("lenvix")
}

pub fn path() -> PathBuf {
    dir().join("settings.conf")
}

pub fn load() -> Settings {
    load_from(path())
}

fn load_from(file: PathBuf) -> Settings {
    let mut s = Settings::default();
    let Ok(txt) = std::fs::read_to_string(file) else {
        return s;
    };
    let mut ow: Option<u32> = None;
    let mut oh: Option<u32> = None;
    for line in txt.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let v = v.trim();
        match k.trim() {
            "fps" => {
                if let Ok(f) = v.parse::<u32>() {
                    s.fps = f.clamp(1, 60);
                }
            }
            "webcam" => {
                if let Ok(b) = v.parse::<bool>() {
                    s.webcam = b;
                }
            }
            "mirror" => {
                if let Ok(b) = v.parse::<bool>() {
                    s.mirror = b;
                }
            }
            "zoom" => {
                if let Ok(z) = v.parse::<f32>() {
                    s.zoom = z.clamp(1.0, 4.0);
                }
            }
            "pan_x" => {
                if let Ok(p) = v.parse::<i16>() {
                    s.pan_x = p.clamp(-100, 100);
                }
            }
            "pan_y" => {
                if let Ok(p) = v.parse::<i16>() {
                    s.pan_y = p.clamp(-100, 100);
                }
            }
            "last_native" => {
                s.last_native = v.split_once('x').and_then(|(w, h)| {
                    native_size(w.parse().ok()?, h.parse().ok()?)
                });
            }
            "webcam_out" => {
                s.webcam_out = v.split_once('x').and_then(|(w, h)| {
                    let size = (w.parse::<u32>().ok()?, h.parse::<u32>().ok()?);
                    VIDEO_SIZES.contains(&size).then_some(size)
                });
            }
            "out_w" => ow = v.parse::<u32>().ok().map(|w| w & !1),
            "out_h" => oh = v.parse::<u32>().ok().map(|h| h & !1),
            "autoconnect" => {
                if let Ok(b) = v.parse::<bool>() {
                    s.autoconnect = b;
                }
            }
            "video_device" => {
                if let Ok(n) = v.parse::<u32>() {
                    s.video_device = n;
                }
            }
            "audio_source" => {
                s.audio_source = v.to_string();
            }
            "video_format" => {
                let fmt = v.to_ascii_lowercase();
                if matches!(fmt.as_str(), "mp4" | "mkv" | "webm" | "mov" | "avi") {
                    s.video_format = fmt;
                }
            }
            "visible_controls" => {
                let list: Vec<String> = v
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                if !list.is_empty() {
                    s.visible_controls = list;
                }
            }
            "language" => {
                s.language = v.to_string();
            }
            "auto_suspend_preview" => {
                if let Ok(b) = v.parse::<bool>() {
                    s.auto_suspend_preview = b;
                }
            }
            "background_mode" => {
                let m = v.to_ascii_lowercase();
                if matches!(m.as_str(), "off" | "blur" | "image") {
                    s.background_mode = m;
                }
            }
            "blur_density" => {
                if let Ok(d) = v.parse::<u32>() {
                    s.blur_density = d.clamp(1, 100);
                }
            }
            "background_image" => {
                s.background_image = v.to_string();
            }
            "use_gpu" => {
                if let Ok(b) = v.parse::<bool>() {
                    s.use_gpu = b;
                }
            }
            "keep_in_background" if !cfg!(windows) => {
                if let Ok(b) = v.parse::<bool>() {
                    s.keep_in_background = b;
                }
            }
            "windows_keep_in_background" if cfg!(windows) => {
                if let Ok(b) = v.parse::<bool>() {
                    s.keep_in_background = b;
                }
            }
            _ => {}
        }
    }
    s.out = match ow.zip(oh) {
        Some((0, 0)) => None,
        Some((w, h)) if w >= 64 && h >= 64 => Some((w, h)),
        _ => s.out,
    };
    s
}

pub fn native_size(w: u32, h: u32) -> Option<(u32, u32)> {
    ((64..=8192).contains(&w) && (64..=8192).contains(&h)).then_some((w & !1, h & !1))
}

pub fn save(s: &Settings) {
    save_to(s, dir());
}

fn save_to(s: &Settings, dir: PathBuf) {
    if let Err(e) = std::fs::create_dir_all(&dir) {
        crate::core::log::log("WARN", &format!("settings: mkdir {dir:?}: {e}"));
        return;
    }
    let txt = format!(
        "# lenvix — configurações do app (gerado automaticamente)\n\
         fps={}\nwebcam={}\nmirror={}\nzoom={:.3}\npan_x={}\npan_y={}\n\
         out_w={}\nout_h={}\nwebcam_out={}\nlast_native={}\nautoconnect={}\nvideo_device={}\n\
         audio_source={}\nvideo_format={}\nvisible_controls={}\nlanguage={}\nauto_suspend_preview={}\n\
         background_mode={}\nblur_density={}\nbackground_image={}\nuse_gpu={}\n{}={}\n",
        s.fps,
        s.webcam,
        s.mirror,
        s.zoom,
        s.pan_x,
        s.pan_y,
        s.out.map_or(0, |(w, _)| w),
        s.out.map_or(0, |(_, h)| h),
        s.webcam_out.map_or_else(|| "auto".to_owned(), |(w, h)| format!("{w}x{h}")),
        s.last_native.map_or_else(String::new, |(w, h)| format!("{w}x{h}")),
        s.autoconnect,
        s.video_device,
        s.audio_source,
        s.video_format,
        s.visible_controls.join(","),
        s.language,
        s.auto_suspend_preview,
        s.background_mode,
        s.blur_density,
        s.background_image,
        s.use_gpu,
        if cfg!(windows) { "windows_keep_in_background" } else { "keep_in_background" },
        s.keep_in_background,
    );
    let tmp = dir.join("settings.conf.tmp");
    if let Err(e) = std::fs::write(&tmp, txt) {
        crate::core::log::log("WARN", &format!("settings: write {tmp:?}: {e}"));
        return;
    }
    if let Err(e) = std::fs::rename(&tmp, dir.join("settings.conf")) {
        crate::core::log::log("WARN", &format!("settings: rename: {e}"));
    }
}

#[test]
fn restores_native_size_without_camera() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.conf");
    let mut s = Settings {
        out: None,
        last_native: Some((1056, 704)),
        ..Settings::default()
    };
    for output in [None, Some((720, 1280))] {
        s.webcam_out = output;
        save_to(&s, dir.path().to_owned());
        let restored = load_from(file.clone());
        assert_eq!(restored.out, None);
        assert_eq!(restored.webcam_out, output);
        assert_eq!(restored.last_native, Some((1056, 704)));
    }
}
