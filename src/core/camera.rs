//! core-camera: thread dedicada à câmera (process_events do Entangle + loop webcamize).
//! A GUI não toca no handle do gphoto2 (arq. 4.1).
//!
//! Fase 3c:
//! • Câmera sob demanda (estilo Entangle): a engine inicia em standby e só
//!   reivindica o USB quando o usuário dá Connect — ou autoconnect via hotplug.
//! • Webcam virtual SEMPRE disponível: sem câmera, alimenta o loopback com
//!   frame standby ("EOS-like") no fps alvo — viewers nunca veem device morto.
//! • Saída fake: a resolução da câmera nunca muda; a webcam virtual recebe o
//!   crop-fill do aspecto escolhido, re-tentando a cada frame e reiniciando o
//!   writer sozinha se o mismatch se arrastar (troca ao vivo sem restart).
//! • settings.conf persiste fps/zoom/pan/mirror/saída/autoconnect.

use crate::core::{config::*, settings, stream, transform::{self, Transform}, yuv};
use crossbeam_channel::{bounded, Receiver, Sender};
use gphoto2::{error::ErrorKind, list::CameraDescriptor, widget::Widget};

struct Context {
    gphoto: gphoto2::Context,
    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    canon: Option<std::rc::Rc<super::edsdk::Sdk>>,
}

enum Camera {
    Gphoto(gphoto2::Camera),
    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    Canon(super::edsdk::Session),
}

impl Camera {
    fn preview(&self, context: &Context) -> Result<Vec<u8>, String> {
        match self {
            Self::Gphoto(camera) => camera.capture_preview().wait()
                .and_then(|file| file.get_data(&context.gphoto).wait())
                .map(Vec::from)
                .map_err(|error| error.to_string()),
            #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
            Self::Canon(camera) => camera.preview(),
        }
    }
}
use std::{
    path::PathBuf,
    sync::{Arc, atomic::{AtomicBool, Ordering}},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// Comandos GUI/tray → engine
#[derive(Debug)]
#[allow(dead_code)]
pub enum EngineCmd {
    SetWebcam(bool),
    SetFps(u32),
    Reselect { model: String, port: String },
    /// conecta/desconecta a câmera (preview só roda conectada — Entangle)
    SetConnected(bool),
    /// requisita snapshot atual da árvore de configuração
    GetConfig,
    /// aplica um valor (string; parse por tipo) e re-empurra a tree
    SetConfig { name: String, value: String },
    /// dispara botão do painel de config (foco, etc.)
    PressButton { name: String },
    /// captura full-res + download para a sessão local
    Capture,
    /// liga/desliga espelhamento horizontal (preview + webcam)
    SetMirror(bool),
    /// zoom (1.0–4.0) / pan (-100..100) / tamanho de saída fake (None = nativo)
    SetZoom(f32),
    SetZoomPos { x: Option<i16>, y: Option<i16> },
    SetOutSize(Option<(u32, u32)>),
    SetWebcamSize(Option<(u32, u32)>),
    SetLiveView(bool),
    SetVideoDevice(u32),
    CreateNewVideoDevice,
    /// autoconectar quando a câmera aparecer no USB (hotplug, poll c/ backoff)
    SetAutostart(bool),
    /// Ativa/desativa busca ativa por câmeras USB (apenas enquanto a tela de config/seleção estiver aberta)
    SetScanning(bool),
    /// Força uma busca imediata por câmeras
    ScanCameras,
    /// Configura a fonte de captura de áudio para gravações ("default", nome do device ou "none")
    SetAudioSource(String),
    /// Configura o formato de saída do vídeo gravado ("mp4", "mkv", "webm", "mov", "avi")
    SetVideoFormat(String),
    /// Define quais controles da câmera devem ser exibidos no painel
    SetVisibleControls(Vec<String>),
    /// Define se a GUI quer receber frames de preview (quando oculta/minimizada, desativa para economizar CPU/memória)
    SetGuiPreviewActive(bool),
    PreviewTarget(PreviewTarget),
    /// Configura auto-suspensão do preview quando a janela perde foco ou é minimizada
    SetAutoSuspendPreview(bool),
    /// Configura idioma do aplicativo
    SetLanguage(String),
    /// Configura efeitos de fundo virtual (Google Meet style: desfoque/imagem)
    SetVirtualBackground(crate::core::segmentation::VirtualBackgroundConfig),
    /// Ativa/desativa aceleração por hardware (GPU)
    SetUseGpu(bool),
    /// Configura se o aplicativo deve continuar em segundo plano ao fechar a janela
    SetKeepInBackground(bool),
    /// Inicia gravação contínua do stream de vídeo (FR-17b)
    StartRecording,
    /// Finaliza a gravação de vídeo
    StopRecording,
    Quit,
}

/// Eventos engine → GUI
#[derive(Debug)]
pub enum EngineEv {
    /// novo frame (RGB8) + fps medido (janela 2s)
    Frame { w: u32, h: u32, rgb: Vec<u8>, measured_fps: f64 },
    /// estatísticas de stream quando a entrega de frames para a GUI está suspensa
    StreamStats { measured_fps: f64 },
    VideoSizes {
        source: Option<(u32, u32)>,
        active: Option<(u32, u32)>,
        next: (u32, u32),
    },
    CameraOpened { model: String },
    CameraConnectionFailed(String),
    CamerasList { cameras: Vec<(String, String)>, active: (String, String) },
    PreviewLost(String),
    WebcamStatus { on: bool, path: Option<String>, card: Option<String>, error: Option<String> },
    DevicesList { devices: Vec<stream::LoopbackDevInfo>, active: u32 },
    LiveViewStatus(bool),
    /// árvore de configuração atual (filhos da janela raiz)
    ConfigTree(Vec<CfgNode>),
    /// captura em progresso
    CaptureBusy,
    /// captura+download concluída (err = None se ok) com o arquivo da sessão
    CaptureDone { path: Option<String>, error: Option<String> },
    /// gravação de vídeo iniciada
    RecordingStarted { path: String },
    /// progresso da gravação
    RecordingProgress { elapsed_secs: u64, frames: u64 },
    /// gravação finalizada
    RecordingDone { path: Option<String>, duration_secs: u64, size_bytes: u64, error: Option<String> },
    /// estado persistido inicial (GUI sincroniza controles com settings.conf)
    AppState {
        fps: u32,
        webcam: bool,
        mirror: bool,
        zoom: f32,
        pan_x: i16,
        pan_y: i16,
        out: Option<(u32, u32)>,
        webcam_out: Option<(u32, u32)>,
        autoconnect: bool,
        video_device: u32,
        liveview: bool,
        audio_source: String,
        video_format: String,
        visible_controls: Vec<String>,
        language: String,
        auto_suspend_preview: bool,
        background_mode: String,
        blur_density: u32,
        background_image: String,
        use_gpu: bool,
        keep_in_background: bool,
    },
    /// câmera conectada/desconectada (preview anda/para; standby assume)
    Connected(bool),
    Fatal(String),
}

pub const DEFAULT_VIDEO_DEVICE: u32 = 9; // evita /dev/video0 de webcams físicas
const HOTPLUG_MIN: Duration = Duration::from_millis(1500);
const HOTPLUG_MAX: Duration = Duration::from_millis(30_000);
/// erros seguidos de preview antes de desconectar sozinho (USB morto/deep-sleep)
const CAM_ERR_LIMIT: u32 = 5;

struct StandbyCache {
    w: u32,
    h: u32,
    rgb: Vec<u8>,
    eff: (u32, u32),
    yuyv: Vec<u8>,
}

/// card label do device virtual: "Lenvix (Canon EOS 4000D)"
fn card_label(model: &str) -> String {
    format!("Lenvix ({model})")
}

#[derive(Clone, Debug, Default)]
pub struct PreviewTarget(Arc<std::sync::Mutex<Option<(u32, u32, Vec<u8>)>>>);

impl PreviewTarget {
    pub fn take(&self) -> Option<(u32, u32, Vec<u8>)> {
        self.0.lock().unwrap().take()
    }

    fn publish(&self, frame: (u32, u32, Vec<u8>)) {
        self.0.lock().unwrap().replace(frame);
    }
}

pub struct CameraEngine {
    pub cmd_tx: Sender<EngineCmd>,
    pub ev_rx: Receiver<EngineEv>,
    handle: Option<JoinHandle<()>>,
    stopping: Arc<AtomicBool>,
}

fn webcam_size(
    output: Option<(u32, u32)>,
    processing: Option<(u32, u32)>,
    last_native: Option<(u32, u32)>,
) -> (u32, u32) {
    let (w, h) = output.or(processing).or(last_native).unwrap_or((1920, 1080));
    (w & !1, h & !1)
}

impl CameraEngine {
    /// Spawna a thread da câmera. Erros de setup chegam como `EngineEv::Fatal`.
    pub fn spawn() -> Self {
        Self::spawn_inner(None, None)
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn spawn_with_authentication(result: Result<(), String>) -> Self {
        Self::spawn_inner(Some(result), None)
    }

    pub fn spawn_headless(device: u32, fps: u32) -> Self {
        Self::spawn_inner(None, Some((device, fps)))
    }

    fn spawn_inner(authentication: Option<Result<(), String>>, headless: Option<(u32, u32)>) -> Self {
        let stopping = Arc::new(AtomicBool::new(false));
        let worker_stopping = Arc::clone(&stopping);
        let (ev_tx, ev_rx) = bounded::<EngineEv>(8);
        let (cmd_tx, cmd_rx) = bounded::<EngineCmd>(16);

        let handle = thread::Builder::new()
            .name("core-camera".into())
            .spawn(move || {
                #[cfg(target_os = "linux")]
                if let Some(result) = authentication {
                    stream::set_authorization(result, worker_stopping);
                }
                #[cfg(not(target_os = "linux"))]
                let _ = (authentication, worker_stopping);
                if let Err(e) = run(&ev_tx, &cmd_rx, headless) {
                    crate::core::log::log("ERROR", &format!("FATAL: {e}"));
                    let _ = ev_tx.send_timeout(EngineEv::Fatal(e), Duration::from_secs(2));
                }
            })
            .expect("spawn core-camera");

        Self { cmd_tx, ev_rx, handle: Some(handle), stopping }
    }

    pub(crate) fn stop_authentication(&self) {
        self.stopping.store(true, Ordering::Release);
    }

    pub fn shutdown(&mut self) {
        self.stop_authentication();
        if let Some(h) = self.handle.take() {
            let _ = self.cmd_tx.send(EngineCmd::Quit);
            let _ = h.join();
        }
    }
}

impl Drop for CameraEngine {
    fn drop(&mut self) {
        self.shutdown();
    }
}

// ===============================================================================

fn send_devices_list(
    ev_tx: &Sender<EngineEv>,
    active: u32,
    conflicted: &std::collections::HashSet<u32>,
) {
    let mut devs = stream::list_loopback_devices_detailed();
    for dev in &mut devs {
        if conflicted.contains(&dev.nr) {
            dev.in_use = true;
        }
    }
    send(ev_tx, EngineEv::DevicesList { devices: devs, active });
}

/// Resolve as dimensões da webcam virtual (/dev/videoN).
/// Tenta aplicar o formato `want` (16:9, ex.: 1920×1080).
/// Se o kernel recusar ou clampar (ex.: OBS ou navegador segurando buffers na resolução antiga):
/// 1. Marca o dispositivo atual como em conflito/indisponível.
/// 2. Cria/encontra automaticamente uma nova saída desocupada (/dev/video10 etc.).
/// 3. Migra o stream para a nova saída com a resolução total desejada (1920×1080).
/// 4. Notifica a UI e os observadores.
fn resolve_out(
    writer: &mut Option<stream::LoopbackWriter>,
    video_device: &mut u32,
    conflicted: &mut std::collections::HashSet<u32>,
    want: (u32, u32),
    last_fmt_warn: &mut Option<(u32, u32)>,
    ev_tx: &Sender<EngineEv>,
    fixed_device: bool,
) -> (u32, u32) {
    let want = (want.0 & !1, want.1 & !1);
    let Some(wr) = writer.as_mut() else { return want };

    match wr.ensure_format(want.0, want.1) {
        Ok(()) => {
            if last_fmt_warn.take().is_some() {
                crate::core::log::log("INFO", &format!("saída webcam {}×{} aplicada com sucesso", want.0, want.1));
                send(ev_tx, EngineEv::WebcamStatus {
                    on: true,
                    path: Some(wr.path().into()),
                    card: Some(wr.card_name()),
                    error: None,
                });
            }
            want
        }
        Err(fmt_err) => {
            let old_nr = wr.device_nr();
            if last_fmt_warn.as_ref() == Some(&want) {
                let (w, h) = wr.dims();
                return if w > 0 && h > 0 { (w, h) } else { want };
            }
            if fixed_device {
                send(ev_tx, EngineEv::WebcamStatus {
                    on: true,
                    path: Some(wr.path().into()),
                    card: Some(wr.card_name()),
                    error: Some(format!("/dev/video{old_nr}: {fmt_err}")),
                });
                *last_fmt_warn = Some(want);
                let (w, h) = wr.dims();
                return if w > 0 && h > 0 { (w, h) } else { want };
            }

            let card_label = wr.card_name();
            conflicted.insert(old_nr);
            crate::core::log::log(
                "WARN",
                &format!(
                    "{fmt_err}. Resolução recusada no /dev/video{old_nr} — criando nova saída virtual...",
                ),
            );

            // Migra automaticamente criando/abrindo nova saída limpa
            match stream::create_or_find_free_loopback(conflicted, &card_label) {
                Ok(mut new_writer) => {
                    let new_nr = new_writer.device_nr();
                    // Aplica o formato desejado no novo dispositivo desimpedido
                    match new_writer.ensure_format(want.0, want.1) {
                        Ok(()) => {
                            *video_device = new_nr;
                            *writer = Some(new_writer);
                            crate::core::log::log(
                                "INFO",
                                &format!(
                                    "migração concluída com sucesso: /dev/video{old_nr} (ocupado) → /dev/video{new_nr} ({}×{})",
                                    want.0, want.1
                                ),
                            );
                            send_devices_list(ev_tx, *video_device, conflicted);
                            send(ev_tx, EngineEv::WebcamStatus {
                                on: true,
                                path: Some(format!("/dev/video{new_nr}")),
                                card: Some(format!("{card_label} (/dev/video{new_nr})")),
                                error: Some(format!(
                                    "/dev/video{old_nr} ocupado pelo OBS — migrado para /dev/video{new_nr} ({}×{})",
                                    want.0, want.1
                                )),
                            });
                            *last_fmt_warn = None;
                            return want;
                        }
                        Err(e2) => {
                            crate::core::log::log("ERROR", &format!("formato no novo /dev/video{new_nr}: {e2}"));
                            *video_device = new_nr;
                            *writer = Some(new_writer);
                            send_devices_list(ev_tx, *video_device, conflicted);
                        }
                    }
                }
                Err(create_err) => {
                    crate::core::log::log("ERROR", &format!("criar nova saída virtual: {create_err}"));
                }
            }

            // Fallback de emergência caso criação falhe
            let (dw, dh) = if let Some(w) = writer.as_ref() { w.dims() } else { (0, 0) };
            let eff = if dw > 0 && dh > 0 { (dw, dh) } else { want };
            if last_fmt_warn.as_ref() != Some(&want) {
                let msg = format!(
                    "webcam em {}×{} (/dev/video{old_nr} ocupado — feche o aplicativo que usa a saída ou selecione outra)",
                    eff.0, eff.1
                );
                send(ev_tx, EngineEv::WebcamStatus {
                    on: true,
                    path: writer.as_ref().map(|w| w.path().into()),
                    card: writer.as_ref().map(|w| w.card_name()),
                    error: Some(msg),
                });
                *last_fmt_warn = Some(want);
            }
            eff
        }
    }
}

/// Fecha e reabre o writer da webcam (sem pkexec: usa o card label atual).
fn restart_writer(
    writer: &mut Option<stream::LoopbackWriter>,
    ev_tx: &Sender<EngineEv>,
    preferred_n: u32,
    why: &str,
) {
    let Some(cur) = writer.take() else { return };
    let card = cur.card_name();
    drop(cur);
    std::thread::sleep(Duration::from_millis(60));
    crate::core::log::log("INFO", &format!("webcam reiniciada ({why})"));
    match stream::ensure_loopback(preferred_n, &card) {
        Ok(w) => {
            send(ev_tx, EngineEv::WebcamStatus {
                on: true,
                path: Some(w.path().into()),
                card: Some(w.card_name()),
                error: None,
            });
            *writer = Some(w);
        }
        Err(e) => {
            crate::core::log::log("ERROR", &format!("reiniciar webcam falhou: {e}"));
            send(ev_tx, EngineEv::WebcamStatus {
                on: false,
                path: None,
                card: None,
                error: Some(format!("webcam interrompida ao reiniciar: {e}")),
            });
        }
    }
}

/// Escreve o frame YUYV. Retorno true = writer morto (evento já enviado).
fn push_yuyv(
    writer: &mut stream::LoopbackWriter,
    ev_tx: &Sender<EngineEv>,
    fps: u32,
    yuyv: &[u8],
) -> bool {
    #[cfg(windows)]
    writer.set_fps(fps);
    #[cfg(not(windows))]
    let _ = fps;
    if let Err(e) = writer.write_frame(yuyv) {
        let e = format!("webcam interrompida: {e}");
        crate::core::log::log("ERROR", &e);
        send(ev_tx, EngineEv::WebcamStatus {
            on: false,
            path: None,
            card: None,
            error: Some(e),
        });
        return true;
    }
    false
}

/// Lista câmeras disponíveis via libgphoto2
fn scan_cameras(context: &Context) -> Result<Vec<(String, String)>, String> {
    let mut list = Vec::new();
    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    if let Some(sdk) = &context.canon {
        match sdk.list() {
            Ok(cameras) => list.extend(cameras),
            Err(error) => super::log::log("WARN", &error),
        }
    }
    let detected = context.gphoto
        .list_cameras()
        .wait();
    match detected {
        Ok(cameras) => list.extend(cameras.map(|d| (d.model, d.port))),
        Err(error) if list.is_empty() => return Err(format!("list_cameras: {error}")),
        Err(error) => super::log::log("WARN", &error.to_string()),
    }
    Ok(list)
}

/// Conecta à câmera indicada em `target` (ou 1.ª disponível se None).
fn connect_camera(
    context: &Context,
    ev_tx: &Sender<EngineEv>,
    target: Option<&(String, String)>,
) -> Result<Option<(Camera, String, String)>, String> {
    let list = scan_cameras(context)?;
    let chosen = if let Some(t) = target {
        list.iter().find(|(m, p)| m == &t.0 && p == &t.1).cloned()
    } else {
        list.first().cloned()
    };
    let Some((model, port)) = chosen.or_else(|| list.first().cloned()) else { return Ok(None) };
    let (camera, config) = open_desc(context, &model, &port)?;
    send(ev_tx, EngineEv::CamerasList {
        cameras: list,
        active: (model.clone(), port.clone()),
    });
    send(ev_tx, EngineEv::CameraOpened { model: model.clone() });
    send(ev_tx, EngineEv::Connected(true));
    send(ev_tx, EngineEv::LiveViewStatus(false));
    send_tree(config, ev_tx);
    Ok(Some((camera, model, port)))
}

fn open_desc(
    context: &Context,
    model: &str,
    port: &str,
) -> Result<(Camera, gphoto2::Result<Vec<CfgNode>>), String> {
    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    if port.starts_with("edsdk:") {
        let sdk = context.canon.as_ref().ok_or("EDSDK indisponível")?;
        let camera = sdk.open(model, port)?;
        let config = camera.config();
        super::log::log("INFO", &format!("EDSDK: {model} [{port}]"));
        return Ok((Camera::Canon(camera), Ok(config)));
    }
    let camera = context.gphoto
        .get_camera(&CameraDescriptor {
            model: model.to_string(),
            port: port.to_string(),
        })
        .wait()
        .map_err(|error| camera_connection_error(model, &error))?;
    let camera = Camera::Gphoto(camera);
    let config = read_tree(&camera);
    if let Err(error) = &config
        && matches!(error.kind(), ErrorKind::IoUsbClaim | ErrorKind::IoUsbFind | ErrorKind::IoLock)
    {
        return Err(camera_connection_error(model, error));
    }
    crate::core::log::log("INFO", &format!("câmera aberta: {model} [{port}]"));
    Ok((camera, config))
}

fn camera_connection_error(model: &str, error: &gphoto2::Error) -> String {
    if cfg!(windows) && error.kind() == ErrorKind::IoUsbClaim {
        return super::i18n::trf(
            "Could not access {model} over USB. Close other camera apps and verify that the camera uses a libusb-compatible driver such as WinUSB.",
            &[("model", model.to_owned())],
        );
    }
    format!("{model}: {error}")
}

// ===============================================================================

#[allow(clippy::too_many_lines)]
fn run(ev_tx: &Sender<EngineEv>, cmd_rx: &Receiver<EngineCmd>, headless: Option<(u32, u32)>) -> Result<(), String> {
    crate::core::log::log("INFO", "engine iniciada (standby — câmera sob demanda)");
    let context = Context {
        gphoto: gphoto2::Context::new().map_err(|e| format!("Context::new: {e}"))?,
        #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
        canon: super::edsdk::Sdk::discover().unwrap_or_else(|error| {
            super::log::log("WARN", &error);
            None
        }),
    };

    // estado persistido (settings.conf): aplica antes de qualquer conexão
    let mut saved = settings::load();
    if let Some((device, fps)) = headless {
        saved.webcam = true;
        saved.autoconnect = true;
        saved.video_device = device;
        saved.fps = fps.max(1);
    }
    let mut target_fps = saved.fps;
    let mut webcam_on = cfg!(any(windows, target_os = "linux")) && saved.webcam;
    let mut mirror = saved.mirror;
    let mut transf = Transform {
        zoom: saved.zoom,
        pan_x: saved.pan_x,
        pan_y: saved.pan_y,
        out: saved.out,
    };
    let mut last_native = saved.last_native;
    let mut webcam_out = saved.webcam_out;
    let mut active_size = webcam_size(webcam_out, transf.out, last_native);
    let mut last_sizes = None;
    let mut report_sizes = |source, active, next| {
        let sizes = (source, active, next);
        if last_sizes != Some(sizes) {
            send(ev_tx, EngineEv::VideoSizes { source, active, next });
            last_sizes = Some(sizes);
        }
    };
    let mut autoconnect = saved.autoconnect;
    let mut video_device = saved.video_device;
    let mut audio_source = saved.audio_source.clone();
    let mut video_format = saved.video_format.clone();
    let mut visible_controls = saved.visible_controls.clone();
    let mut liveview_on = false;

    let mut cam: Option<Camera> = None;
    let mut conn: Option<(String, String)> = None;
    let mut writer: Option<stream::LoopbackWriter> = None;
    let mut frame_times: Vec<Instant> = Vec::with_capacity(64);
    let mut last_fmt_warn: Option<(u32, u32)> = None; // debounce do aviso de troca
    let mut standby: Option<StandbyCache> = None;
    let mut scanning_active = headless.is_some();
    let mut last_hotplug = Instant::now();
    let mut hotplug_every = HOTPLUG_MIN;
    let mut cam_errs: u32 = 0;
    let mut selected_target: Option<(String, String)> = None;
    let mut last_detected_cameras: Option<Vec<(String, String)>> = None;
    let mut recorder: Option<crate::core::recorder::VideoRecorder> = None;
    let mut last_rec_progress = Instant::now();
    // live view foi ligado automaticamente pela gravação? (restaura ao parar)
    let mut lv_for_rec = false;

    // Inicializa a webcam virtual se estiver ligada por padrão
    if webcam_on {
        let output = if headless.is_some() {
            stream::open_requested_loopback(video_device, "Lenvix")
        } else {
            stream::ensure_loopback(video_device, "Lenvix")
        };
        match output {
            Ok(w) => {
                let card = w.card_name();
                crate::core::log::log(
                    "INFO",
                    &format!("webcam ligada por padrão: {} ({card})", w.path()),
                );
                send(ev_tx, EngineEv::WebcamStatus {
                    on: true,
                    path: Some(w.path().into()),
                    card: Some(card),
                    error: None,
                });
                writer = Some(w);
            }
            Err(e) => {
                if headless.is_some() {
                    return Err(e);
                }
                webcam_on = false;
                crate::core::log::log("WARN", &format!("webcam inicial não disponível: {e}"));
                send(ev_tx, EngineEv::WebcamStatus {
                    on: false,
                    path: None,
                    card: None,
                    error: Some(e),
                });
            }
        }
    }

    // sincroniza a GUI com o estado salvo ANTES de qualquer interação
    let mut language = saved.language.clone();
    let mut auto_suspend_preview = saved.auto_suspend_preview;
    let mut use_gpu = saved.use_gpu;
    let mut keep_in_background = saved.keep_in_background;
    let mut gui_preview_active = headless.is_none();
    let mut preview_target: Option<PreviewTarget> = None;
    let mut yuyv_buf: Vec<u8> = Vec::new();
    let mut fitted_rgb = Vec::new();

    let mut vb_config = crate::core::segmentation::VirtualBackgroundConfig {
        mode: {
            use std::str::FromStr;
            crate::core::segmentation::BackgroundMode::from_str(&saved.background_mode).unwrap_or_default()
        },
        blur_density: saved.blur_density,
        image_path: if saved.background_image.is_empty() {
            None
        } else {
            Some(saved.background_image.clone())
        },
    };
    let mut segmentation_engine = crate::core::segmentation::SegmentationEngine::new();

    send(ev_tx, EngineEv::AppState {
        fps: target_fps,
        webcam: webcam_on,
        mirror,
        zoom: transf.zoom,
        pan_x: transf.pan_x,
        pan_y: transf.pan_y,
        out: transf.out,
        webcam_out,
        autoconnect,
        video_device,
        liveview: liveview_on,
        audio_source: audio_source.clone(),
        video_format: video_format.clone(),
        visible_controls: visible_controls.clone(),
        language: language.clone(),
        auto_suspend_preview,
        background_mode: vb_config.mode.as_str().to_string(),
        blur_density: vb_config.blur_density,
        background_image: vb_config.image_path.clone().unwrap_or_default(),
        use_gpu,
        keep_in_background,
    });
    let mut conflicted_devices: std::collections::HashSet<u32> = std::collections::HashSet::new();
    send_devices_list(ev_tx, video_device, &conflicted_devices);
    send(ev_tx, EngineEv::Connected(false));
    send(ev_tx, EngineEv::LiveViewStatus(false));

    macro_rules! current_settings {
        () => {
            settings::Settings {
                fps: target_fps,
                webcam: webcam_on,
                mirror,
                zoom: transf.zoom,
                pan_x: transf.pan_x,
                pan_y: transf.pan_y,
                out: transf.out,
                webcam_out,
                last_native,
                autoconnect,
                video_device,
                audio_source: audio_source.clone(),
                video_format: video_format.clone(),
                visible_controls: visible_controls.clone(),
                language: language.clone(),
                auto_suspend_preview,
                background_mode: vb_config.mode.as_str().to_string(),
                blur_density: vb_config.blur_density,
                background_image: vb_config.image_path.clone().unwrap_or_default(),
                use_gpu,
                keep_in_background,
            }
        };
    }

    let mut last_save = Instant::now();
    let mut save_st = |force: bool, s: &settings::Settings| {
        if headless.is_none() && (force || last_save.elapsed() >= Duration::from_millis(300)) {
            settings::save(s);
            last_save = Instant::now();
        }
    };

    let mut pending_cmd = None;
    loop {
        #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
        if let Some(sdk) = &context.canon {
            sdk.poll();
        }
        // —— comandos (GUI/tray) ————————————————————————————————————————
        while let Some(cmd) = pending_cmd.take().or_else(|| cmd_rx.try_recv().ok()) {
            match cmd {
                EngineCmd::Quit => {
                    if headless.is_none() {
                        settings::save(&current_settings!());
                    }
                    if let Some(ref camera) = cam {
                        set_camera_viewfinder(camera, false);
                    }
                    crate::core::log::log("INFO", "engine encerrada");
                    drop(writer.take()); // fecha fd e (limpeza FR-22)
                    drop(cam.take()); // libera o USB para outros apps
                    return Ok(());
                }
                EngineCmd::SetFps(f) => {
                    target_fps = f.max(1);
                    save_st(true, &current_settings!());
                }
                EngineCmd::SetWebcam(on) => {
                    webcam_on = on;
                    save_st(true, &current_settings!());
                    last_fmt_warn = None;
                    match (&on, &mut writer) {
                        (true, None) => {
                            active_size = webcam_size(webcam_out, transf.out, last_native);
                            let label = conn
                                .as_ref()
                                .map(|(m, _)| card_label(m))
                                .unwrap_or_else(|| "Lenvix".into());
                            match stream::ensure_loopback(video_device, &label) {
                                Ok(w) => {
                                    let card = w.card_name();
                                    crate::core::log::log(
                                        "INFO",
                                        &format!(
                                            "webcam ligada: {} ({card}) — {}",
                                            w.path(),
                                            if cam.is_some() && liveview_on { "câmera ativa" } else { "standby" }
                                        ),
                                    );
                                    send(ev_tx, EngineEv::WebcamStatus {
                                        on: true,
                                        path: Some(w.path().into()),
                                        card: Some(card),
                                        error: None,
                                    });
                                    writer = Some(w);
                                }
                                Err(e) => {
                                    webcam_on = false;
                                    save_st(true, &current_settings!());
                                    crate::core::log::log("ERROR", &format!("ligar webcam falhou: {e}"));
                                    send(ev_tx, EngineEv::WebcamStatus {
                                        on: false,
                                        path: None,
                                        card: None,
                                        error: Some(e),
                                    });
                                }
                            }
                        }
                        (false, Some(_)) => {
                            writer = None;
                            crate::core::log::log("INFO", "webcam desligada (fd fechado)");
                            send(ev_tx, EngineEv::WebcamStatus {
                                on: false,
                                path: None,
                                card: None,
                                error: None,
                            });
                        }
                        _ => {}
                    }
                }
                EngineCmd::SetLiveView(on) => {
                    if let Some(ref c) = cam {
                        // durante a gravação o live view é obrigatório:
                        // desligar mataria o stream gravado (contador sem frames)
                        if !on && recorder.is_some() {
                            crate::core::log::log("WARN", "Live View não desliga durante a gravação — pare a gravação primeiro");
                            send(ev_tx, EngineEv::PreviewLost(super::i18n::tr("stop the recording before turning off Live View")));
                            send(ev_tx, EngineEv::LiveViewStatus(true));
                            continue;
                        }
                        #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
                        if let Camera::Canon(session) = c {
                            if let Err(error) = session.live(on) {
                                send(ev_tx, EngineEv::PreviewLost(error));
                                continue;
                            }
                            liveview_on = on;
                            standby = None;
                            send(ev_tx, EngineEv::LiveViewStatus(on));
                            continue;
                        }
                        liveview_on = on;
                        // Fecha fisicamente o obturador da câmera se desligado, ou abre se ligado
                        set_camera_viewfinder(c, on);
                        crate::core::log::log(
                            "INFO",
                            if on { "Live View iniciado (obturador aberto)" } else { "Live View pausado (obturador fechado)" }
                        );
                        send(ev_tx, EngineEv::LiveViewStatus(on));
                        if !on {
                            standby = None;
                        }
                    } else {
                        liveview_on = false;
                        send(ev_tx, EngineEv::LiveViewStatus(false));
                    }
                }
                EngineCmd::SetVideoDevice(dev_nr) => {
                    video_device = dev_nr;
                    save_st(true, &current_settings!());
                    crate::core::log::log("INFO", &format!("saída virtual alterada para /dev/video{dev_nr}"));
                    if writer.is_some() {
                        restart_writer(&mut writer, ev_tx, video_device, "troca de device virtual");
                    }
                    send_devices_list(ev_tx, video_device, &conflicted_devices);
                }
                EngineCmd::CreateNewVideoDevice => {
                    let card = writer.as_ref().map(|w| w.card_name()).unwrap_or_else(|| "Lenvix Camera".into());
                    match stream::create_or_find_free_loopback(&conflicted_devices, &card) {
                        Ok(new_wr) => {
                            let new_n = new_wr.device_nr();
                            video_device = new_n;
                            if writer.is_some() {
                                writer = Some(new_wr);
                            }
                            save_st(true, &current_settings!());
                            send_devices_list(ev_tx, video_device, &conflicted_devices);
                            send(ev_tx, EngineEv::WebcamStatus {
                                on: writer.is_some(),
                                path: writer.as_ref().map(|w| w.path().into()),
                                card: writer.as_ref().map(|w| w.card_name()),
                                error: None,
                            });
                            crate::core::log::log("INFO", &format!("nova saída /dev/video{new_n} criada e selecionada"));
                        }
                        Err(e) => {
                            crate::core::log::log("ERROR", &format!("criar nova saída falhou: {e}"));
                            send(ev_tx, EngineEv::WebcamStatus {
                                on: writer.is_some(),
                                path: writer.as_ref().map(|w| w.path().into()),
                                card: writer.as_ref().map(|w| w.card_name()),
                                error: Some(e),
                            });
                        }
                    }
                }
                EngineCmd::SetConnected(do_connect) => {
                    if do_connect && cam.is_none() {
                        match connect_camera(&context, ev_tx, selected_target.as_ref()) {
                            Ok(Some((c, model, port))) => {
                                cam = Some(c);
                                conn = Some((model.clone(), port.clone()));
                                selected_target = Some((model, port));
                                cam_errs = 0;
                                liveview_on = false;
                            }
                            Ok(None) => send(ev_tx, EngineEv::CameraConnectionFailed(
                                super::i18n::tr("no camera detected — plug in via USB and click Connect"),
                            )),
                            Err(e) => {
                                crate::core::log::log("WARN", &format!("conectar: {e}"));
                                send(ev_tx, EngineEv::CameraConnectionFailed(e));
                            }
                        }
                    } else if !do_connect && cam.is_some() {
                        let c = cam.take().unwrap();
                        set_camera_viewfinder(&c, false);
                        drop(c);
                        conn = None;
                        liveview_on = false;
                        send(ev_tx, EngineEv::LiveViewStatus(false));
                        hotplug_every = HOTPLUG_MIN;
                        // encerra gravação em andamento (sem câmera não há frames)
                        if let Some(rec) = recorder.take() {
                            let _ = rec.finish();
                            send(ev_tx, EngineEv::RecordingDone {
                                path: None,
                                duration_secs: 0,
                                size_bytes: 0,
                                error: Some(super::i18n::tr("recording aborted: camera disconnected")),
                            });
                        }
                        lv_for_rec = false;
                        crate::core::log::log("INFO", "câmera desconectada (USB liberado)");
                        send(ev_tx, EngineEv::Connected(false));
                    }
                }
                EngineCmd::Reselect { model, port } => {
                    selected_target = Some((model.clone(), port.clone()));
                    if let Some(c) = cam.take() {
                        set_camera_viewfinder(&c, false);
                        drop(c);
                        liveview_on = false;
                        send(ev_tx, EngineEv::LiveViewStatus(false));
                        match open_desc(&context, &model, &port) {
                            Ok((c, config)) => {
                                conn = Some((model.clone(), port));
                                cam = Some(c);
                                cam_errs = 0;
                                send(ev_tx, EngineEv::CameraOpened { model });
                                send(ev_tx, EngineEv::Connected(true));
                                send_tree(config, ev_tx);
                            }
                            Err(e) => {
                                conn = None;
                                crate::core::log::log("WARN", &format!("reselect {model}: {e}"));
                                send(ev_tx, EngineEv::Connected(false));
                                send(ev_tx, EngineEv::CameraConnectionFailed(e));
                            }
                        }
                    }
                }
                EngineCmd::GetConfig => {
                    if let Some(c) = cam.as_ref() {
                        push_tree(c, ev_tx);
                    } else {
                        crate::core::log::log("WARN", "config pedida sem câmera");
                        send(ev_tx, EngineEv::PreviewLost("câmera não conectada".into()));
                    }
                }
                EngineCmd::SetConfig { name, value } => {
                    let Some(c) = cam.as_ref() else {
                        send(ev_tx, EngineEv::CaptureDone {
                            path: None,
                            error: Some(super::i18n::tr("config: camera not connected")),
                        });
                        continue;
                    };
                    // Canon rejeita set_config logo após um preview ("I/O in
                    // progress"); retries crescentes até 4 (set_config NÃO
                    // dispara obturador — retry inofensivo)
                    let mut ok = false;
                    let mut last = String::new();
                    for attempt in 0..4 {
                        if attempt > 0 {
                            pause_busy_ms(600, attempt);
                        }
                        match apply_config(c, &name, &value) {
                            Ok(()) => {
                                ok = true;
                                last.clear();
                                break;
                            }
                            Err(e) => {
                                last = format!("config {name}: {e}");
                                crate::core::log::log("WARN", &last);
                                if !busy_like(&e) {
                                    break;
                                }
                            }
                        }
                    }
                    if ok {
                        crate::core::log::log("INFO", &format!("config {name}={value:?} aplicada"));
                        push_tree(c, ev_tx);
                    } else {
                        crate::core::log::log("ERROR", &format!("config {name}={value:?} falhou: {last}"));
                        send(ev_tx, EngineEv::CaptureDone { path: None, error: Some(last) });
                    }
                }
                EngineCmd::PressButton { name } => {
                    if let Some(c) = cam.as_ref() {
                        if let Err(e) = apply_config(c, &name, "__press__") {
                            send(ev_tx, EngineEv::CaptureDone {
                                path: None,
                                error: Some(format!("botão {name}: {e}")),
                            });
                        }
                    } else {
                        send(ev_tx, EngineEv::CaptureDone {
                            path: None,
                            error: Some(super::i18n::trf("button {name}: camera not connected", &[("name", name.clone())])),
                        });
                    }
                }
                EngineCmd::Capture => {
                    if let Some(c) = cam.as_ref() {
                        capture_photo(c, ev_tx);
                    } else {
                        send(ev_tx, EngineEv::CaptureDone {
                            path: None,
                            error: Some(super::i18n::tr("capture: camera not connected")),
                        });
                    }
                }
                EngineCmd::SetMirror(v) => {
                    mirror = v;
                    save_st(true, &current_settings!());
                }
                EngineCmd::SetZoom(z) => {
                    transf.zoom = z;
                    save_st(false, &current_settings!());
                }
                EngineCmd::SetZoomPos { x, y } => {
                    if let Some(x) = x {
                        transf.pan_x = x;
                    }
                    if let Some(y) = y {
                        transf.pan_y = y;
                    }
                    save_st(false, &current_settings!());
                }
                EngineCmd::SetOutSize(out) => {
                    transf.out = out;
                    standby = None;
                    save_st(true, &current_settings!());
                }
                EngineCmd::SetWebcamSize(size) => {
                    webcam_out = size;
                    save_st(true, &current_settings!());
                }
                EngineCmd::SetAutostart(v) => {
                    autoconnect = v;
                    save_st(true, &current_settings!());
                    crate::core::log::log("INFO", &format!("auto-conectar USB: {v}"));
                }
                EngineCmd::SetScanning(v) => {
                    scanning_active = v;
                    if scanning_active {
                        last_hotplug = Instant::now() - hotplug_every;
                    }
                }
                EngineCmd::ScanCameras => {
                    last_hotplug = Instant::now();
                    match scan_cameras(&context) {
                        Ok(list) => {
                            last_detected_cameras = Some(list.clone());
                            let active = selected_target
                                .clone()
                                .filter(|t| list.iter().any(|(m, p)| m == &t.0 && p == &t.1))
                                .or_else(|| list.first().cloned())
                                .unwrap_or_default();
                            selected_target = if active.0.is_empty() { None } else { Some(active.clone()) };
                            send(ev_tx, EngineEv::CamerasList {
                                cameras: list,
                                active,
                            });
                        }
                        Err(e) => {
                            crate::core::log::log("DEBUG", &format!("scan_cameras: {e}"));
                        }
                    }
                }
                EngineCmd::SetAudioSource(src) => {
                    audio_source = src;
                    save_st(true, &current_settings!());
                    crate::core::log::log("INFO", &format!("fonte de áudio alterada para: {audio_source}"));
                }
                EngineCmd::SetVideoFormat(fmt) => {
                    video_format = fmt;
                    save_st(true, &current_settings!());
                    crate::core::log::log("INFO", &format!("formato de vídeo gravado alterado para: {video_format}"));
                }
                EngineCmd::SetVisibleControls(list) => {
                    visible_controls = list;
                    save_st(true, &current_settings!());
                    crate::core::log::log("INFO", &format!("controles visíveis atualizados: {} item(s)", visible_controls.len()));
                }
                EngineCmd::PreviewTarget(target) => preview_target = Some(target),
                EngineCmd::SetGuiPreviewActive(active) => {
                    if !active && let Some(target) = &preview_target {
                        target.take();
                    }
                    gui_preview_active = active;
                    crate::core::log::log("INFO", &format!("gui preview ativo: {active}"));
                }
                EngineCmd::SetAutoSuspendPreview(active) => {
                    auto_suspend_preview = active;
                    save_st(true, &current_settings!());
                    crate::core::log::log("INFO", &format!("auto suspend preview alterado para: {active}"));
                }
                EngineCmd::SetLanguage(lang) => {
                    language = lang;
                    save_st(true, &current_settings!());
                    crate::core::log::log("INFO", &format!("idioma alterado para: {language}"));
                }
                EngineCmd::SetVirtualBackground(cfg) => {
                    vb_config = cfg;
                    save_st(true, &current_settings!());
                    crate::core::log::log(
                        "INFO",
                        &format!(
                            "efeito de fundo virtual alterado para: {:?} (densidade: {})",
                            vb_config.mode, vb_config.blur_density
                        ),
                    );
                }
                EngineCmd::SetUseGpu(b) => {
                    use_gpu = b;
                    save_st(true, &current_settings!());
                    crate::core::log::log("INFO", &format!("aceleração por GPU alterada para: {use_gpu}"));
                }
                EngineCmd::SetKeepInBackground(b) => {
                    keep_in_background = b;
                    save_st(true, &current_settings!());
                    crate::core::log::log("INFO", &format!("manter em segundo plano alterado para: {keep_in_background}"));
                }
                EngineCmd::StartRecording => {
                    if recorder.is_some() {
                        continue;
                    }
                    // o stream gravado vem do preview da câmera: sem câmera não
                    // há frames — recusa com erro claro
                    if cam.is_none() {
                        crate::core::log::log("WARN", "gravação recusada: câmera não conectada");
                        send(ev_tx, EngineEv::RecordingDone {
                            path: None,
                            duration_secs: 0,
                            size_bytes: 0,
                            error: Some(super::i18n::tr("connect a camera to record video")),
                        });
                        continue;
                    }
                    // live view desligado = pipeline parado (nada é gravado):
                    // liga sozinho ao iniciar a gravação e restaura ao parar
                    if !liveview_on {
                        #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
                        if let Some(Camera::Canon(session)) = &cam
                            && let Err(error) = session.live(true)
                        {
                            send(ev_tx, EngineEv::RecordingDone {
                                path: None, duration_secs: 0, size_bytes: 0, error: Some(error),
                            });
                            continue;
                        }
                        lv_for_rec = true;
                        liveview_on = true;
                        standby = None;
                        crate::core::log::log("INFO", "Live View ligado automaticamente (gravação)");
                        send(ev_tx, EngineEv::LiveViewStatus(true));
                    }
                    let session = session_dir();
                    let (rw, rh) = transf.out.unwrap_or((1920, 1080));
                    match crate::core::recorder::VideoRecorder::start(&session, rw, rh, &audio_source, &video_format, use_gpu) {
                        Ok(rec) => {
                            let path_s = rec.path().to_string_lossy().into_owned();
                            crate::core::log::log("INFO", &format!("gravação iniciada: {path_s}"));
                            crate::core::notify::notify(
                                &super::i18n::trf("Lenvix — Recording Started", &[]),
                                &super::i18n::trf("Saving as: {name}", &[("name", rec.path().file_name().unwrap_or_default().to_string_lossy().into_owned())]),
                                Some("media-record"),
                            );
                            send(ev_tx, EngineEv::RecordingStarted { path: path_s });
                            recorder = Some(rec);
                        }
                        Err(e) => {
                            if lv_for_rec {
                                lv_for_rec = false;
                                liveview_on = false;
                                if let Some(camera) = &cam {
                                    set_camera_viewfinder(camera, false);
                                }
                                send(ev_tx, EngineEv::LiveViewStatus(false));
                            }
                            crate::core::log::log("ERROR", &format!("start_recording: {e}"));
                            send(ev_tx, EngineEv::RecordingDone {
                                path: None,
                                duration_secs: 0,
                                size_bytes: 0,
                                error: Some(e),
                            });
                        }
                    }
                }
                EngineCmd::StopRecording => {
                    if let Some(rec) = recorder.take() {
                        match rec.finish() {
                            Ok((path, duration, size)) => {
                                let path_s = path.to_string_lossy().into_owned();
                                let dur_secs = duration.as_secs();
                                let mb = size as f64 / 1_000_000.0;
                                crate::core::log::log(
                                    "INFO",
                                    &format!("gravação concluída: {path_s} ({dur_secs}s, {mb:.1}MB)"),
                                );
                                crate::core::notify::notify(
                                    &super::i18n::tr("Lenvix — Recording Finished"),
                                    &super::i18n::trf(
                                        "Saved: {name} ({mb} MB)",
                                        &[
                                            ("name", path.file_name().unwrap_or_default().to_string_lossy().into_owned()),
                                            ("mb", format!("{mb:.1}")),
                                        ],
                                    ),
                                    Some("video-x-generic"),
                                );
                                send(ev_tx, EngineEv::RecordingDone {
                                    path: Some(path_s),
                                    duration_secs: dur_secs,
                                    size_bytes: size,
                                    error: None,
                                });
                            }
                            Err(e) => {
                                crate::core::log::log("ERROR", &format!("stop_recording: {e}"));
                                send(ev_tx, EngineEv::RecordingDone {
                                    path: None,
                                    duration_secs: 0,
                                    size_bytes: 0,
                                    error: Some(e),
                                });
                            }
                        }
                    }
                    // devolve o live view ao estado que o usuário tinha antes
                    if lv_for_rec {
                        lv_for_rec = false;
                        liveview_on = false;
                        if let Some(ref c) = cam {
                            set_camera_viewfinder(c, false);
                        }
                        standby = None;
                        crate::core::log::log("INFO", "Live View desligado (voltando ao estado anterior à gravação)");
                        send(ev_tx, EngineEv::LiveViewStatus(false));
                    }
                }
            }
        }

        // —— standby: sem câmera OU com câmera conectada mas Live View desligado ————
        if cam.is_none() || !liveview_on {
            if cam.is_none() && scanning_active && last_hotplug.elapsed() >= hotplug_every {
                last_hotplug = Instant::now();
                match scan_cameras(&context) {
                    Ok(list) => {
                        let changed = last_detected_cameras.as_ref() != Some(&list);
                        if changed {
                            last_detected_cameras = Some(list.clone());
                            let active = selected_target
                                .clone()
                                .filter(|t| list.iter().any(|(m, p)| m == &t.0 && p == &t.1))
                                .or_else(|| list.first().cloned())
                                .unwrap_or_default();
                            selected_target = if active.0.is_empty() { None } else { Some(active.clone()) };
                            send(ev_tx, EngineEv::CamerasList {
                                cameras: list.clone(),
                                active,
                            });
                        }
                        if autoconnect && !list.is_empty() {
                            match connect_camera(&context, ev_tx, selected_target.as_ref()) {
                                Ok(Some((c, model, port))) => {
                                    hotplug_every = HOTPLUG_MIN;
                                    cam = Some(c);
                                    conn = Some((model, port));
                                    cam_errs = 0;
                                    liveview_on = headless.is_some();
                                    if liveview_on {
                                        set_camera_viewfinder(cam.as_ref().unwrap(), true);
                                        send(ev_tx, EngineEv::LiveViewStatus(true));
                                    }
                                    continue;
                                }
                                Ok(None) => {}
                                Err(e) => {
                                    crate::core::log::log("DEBUG", &format!("autoconnect: {e}"));
                                    if changed {
                                        send(ev_tx, EngineEv::CameraConnectionFailed(e));
                                    }
                                }
                            }
                        }
                    }
                    Err(e) => {
                        crate::core::log::log("DEBUG", &format!("scan_cameras: {e}"));
                    }
                }
            }

            let t0 = Instant::now();
            let want = webcam_size(None, transf.out, last_native);
            let eff = if writer.is_some() {
                resolve_out(
                    &mut writer,
                    &mut video_device,
                    &mut conflicted_devices,
                    active_size,
                    &mut last_fmt_warn,
                    ev_tx,
                    headless.is_some(),
                )
            } else {
                want
            };

            // gere/cache o frame standby (YUYV e RGB)
            if standby.as_ref().is_none_or(|c| (c.w, c.h) != want || c.eff != eff) {
                let rgb = yuv::pattern_rgb(want.0, want.1);
                let yuyv = if eff == want {
                    yuv::rgb_to_yuyv(&rgb, want.0, want.1)
                } else {
                    transform::fit_into(&rgb, want, eff, &mut fitted_rgb);
                    yuv::rgb_to_yuyv(&fitted_rgb, eff.0, eff.1)
                };
                standby = Some(StandbyCache {
                    w: want.0,
                    h: want.1,
                    rgb,
                    eff,
                    yuyv,
                });
            }

            report_sizes(None, writer.as_ref().map(|wr| wr.dims()), webcam_size(webcam_out, transf.out, last_native));
            let cache = standby.as_ref().unwrap();

            // 1. Alimenta o loopback (se webcam ligada)
            let dead = if let Some(wr) = writer.as_mut() {
                push_yuyv(wr, ev_tx, target_fps, &cache.yuyv)
            } else {
                false
            };

            // 2. Alimenta a GUI apenas se o preview estiver ativo
            if gui_preview_active && ev_tx.is_empty() {
                let _ = ev_tx.try_send(EngineEv::Frame {
                    w: cache.w,
                    h: cache.h,
                    rgb: cache.rgb.clone(),
                    measured_fps: f64::from(target_fps),
                });
            }

            if dead {
                webcam_on = false;
                writer = None;
                standby = None;
            }

            if !gui_preview_active && writer.is_none() {
                pending_cmd = cmd_rx.recv_timeout(Duration::from_millis(150)).ok();
                continue;
            }

            // 3. Rate limiting monotônico (FR-06)
            let min = Duration::from_secs_f64(1.0 / f64::from(target_fps));
            if t0.elapsed() < min {
                std::thread::sleep(min.saturating_sub(t0.elapsed()));
            }
            continue;
        }

        // —— câmera conectada: pipeline de preview —————————————————————
        // Se o preview da GUI estiver suspenso E nem a webcam virtual nem a gravação estiverem ativas,
        // suspende a captura de preview da câmera: poupa bateria, calor e 100% de CPU.
        let stream_needed = writer.is_some() || recorder.is_some();
        if !gui_preview_active && !stream_needed {
            pending_cmd = cmd_rx.recv_timeout(Duration::from_millis(150)).ok();
            continue;
        }

        let c = cam.as_ref().expect("cam presente aqui");
        let t0 = Instant::now();
        let jpeg = match c.preview(&context) {
            Ok(d) => d,
            Err(e) => {
                cam_errs += 1;
                crate::core::log::log(
                    "WARN",
                    &format!("capture_preview ({cam_errs}/{CAM_ERR_LIMIT}): {e}"),
                );
                send(ev_tx, EngineEv::PreviewLost(format!("capture_preview: {e}")));
                if cam_errs >= CAM_ERR_LIMIT {
                    // USB morto/deep-sleep: desconecta sozinho e volta ao standby
                    drop(cam.take());
                    conn = None;
                    last_fmt_warn = None;
                    hotplug_every = (hotplug_every * 2).min(HOTPLUG_MAX);
                    last_hotplug = Instant::now();
                    crate::core::log::log(
                        "WARN",
                        &format!("câmera desligada sozinha ({cam_errs} erros seguidos)"),
                    );
                    liveview_on = false;
                    // encerra gravação em andamento (USB morreu)
                    if let Some(rec) = recorder.take() {
                        let _ = rec.finish();
                        send(ev_tx, EngineEv::RecordingDone {
                            path: None,
                            duration_secs: 0,
                            size_bytes: 0,
                            error: Some(super::i18n::tr("recording aborted: camera disconnected (USB)")),
                        });
                    }
                    lv_for_rec = false;
                    send(ev_tx, EngineEv::LiveViewStatus(false));
                    send(ev_tx, EngineEv::Connected(false));
                } else {
                    std::thread::sleep(Duration::from_secs(1));
                }
                continue;
            }
        };
        cam_errs = 0;

        // 3. decode MJPEG → RGB (zune-jpeg, puro Rust)
        match decode_rgb(&jpeg) {
            Some((w0, h0, mut rgb)) => {
                if let Some(size) = settings::native_size(w0, h0)
                    && last_native != Some(size)
                {
                    last_native = Some(size);
                    save_st(true, &current_settings!());
                }
                if mirror {
                    yuv::flip_rgb_h(&mut rgb, w0, h0);
                }
                let mut preview_sent = false;
                if gui_preview_active
                    && let Some(target) = &preview_target
                    && vb_config.mode == crate::core::segmentation::BackgroundMode::Off
                    && let Some(frame) = transform::preview_crop(&rgb, w0, h0, &transf)
                {
                    target.publish(frame);
                    preview_sent = true;
                    if !stream_needed {
                        report_sizes(Some((w0, h0)), None, webcam_size(webcam_out, transf.out, last_native));
                        let period = Duration::from_secs_f64(1.0 / target_fps as f64);
                        std::thread::sleep(period.saturating_sub(t0.elapsed()));
                        continue;
                    }
                }
                // zoom/pan/saída fake: crop-fill no aspecto da saída (GUI e master respeitam transf)
                let (w, h, mut rgb) = if transf.native() {
                    (w0, h0, rgb)
                } else {
                    transform::apply(&rgb, w0, h0, &transf)
                };

                // Aplica efeitos de fundo virtual (Google Meet style: desfoque/imagem personalizada)
                segmentation_engine.process_frame(w, h, &mut rgb, &vb_config);


                // Gravação contínua de vídeo (FR-17b)
                if let Some(rec) = recorder.as_mut() {
                    let rec_rgb = if (w, h) == (rec.width(), rec.height()) {
                        std::borrow::Cow::Borrowed(&rgb[..])
                    } else {
                        let (_, _, scaled) = transform::apply(
                            &rgb,
                            w,
                            h,
                            &Transform { zoom: 1.0, pan_x: 0, pan_y: 0, out: Some((rec.width(), rec.height())) },
                        );
                        std::borrow::Cow::Owned(scaled)
                    };
                    if let Err(e) = rec.push_frame(&rec_rgb) {
                        crate::core::log::log("WARN", &format!("gravador push_frame: {e}"));
                    } else if last_rec_progress.elapsed() >= Duration::from_secs(1) {
                        last_rec_progress = Instant::now();
                        send(
                            ev_tx,
                            EngineEv::RecordingProgress {
                                elapsed_secs: rec.elapsed().as_secs(),
                                frames: rec.frames_written(),
                            },
                        );
                    }
                }

                // 4. webcam: RGB → YUYV, write no loopback (FR-20)
                if writer.is_some() {
                    let eff = resolve_out(
                        &mut writer,
                        &mut video_device,
                        &mut conflicted_devices,
                        active_size,
                        &mut last_fmt_warn,
                        ev_tx,
                        headless.is_some(),
                    );
                    if let Some(wr) = writer.as_mut() {
                        if eff == (w, h) {
                            yuv::rgb_to_yuyv_into(&rgb, w, h, &mut yuyv_buf);
                        } else {
                            transform::fit_into(&rgb, (w, h), eff, &mut fitted_rgb);
                            yuv::rgb_to_yuyv_into(&fitted_rgb, eff.0, eff.1, &mut yuyv_buf);
                        }
                        if push_yuyv(wr, ev_tx, target_fps, &yuyv_buf) {
                            webcam_on = false;
                            writer = None;
                        }
                    }
                }

                report_sizes(
                    Some((w0, h0)),
                    writer.as_ref().map(|wr| wr.dims()),
                    webcam_size(webcam_out, transf.out, last_native),
                );

                // 5. fps real (janela móvel de 2s)
                let now = Instant::now();
                frame_times.push(now);
                frame_times.retain(|t| now.duration_since(*t).as_secs_f64() <= 2.0);
                let measured_fps = match frame_times.len() {
                    0 | 1 => 0.0,
                    n => {
                        let span = frame_times
                            .first()
                            .map(|t| now.duration_since(*t).as_secs_f64())
                            .unwrap_or(1.0)
                            .max(0.001);
                        (n as f64 - 1.0) / span
                    }
                };

                // 6. frame → GUI (apenas se gui_preview_active; poupa alocações pesadas quando oculta)
                if gui_preview_active {
                    if let Some(target) = &preview_target {
                        if !preview_sent {
                            target.publish((w, h, rgb));
                        }
                    } else if ev_tx.is_empty() && matches!(
                        ev_tx.try_send(EngineEv::Frame { w, h, rgb, measured_fps }),
                        Err(crossbeam_channel::TrySendError::Disconnected(_))
                    )
                    {
                        if let Some(ref c) = cam {
                            set_camera_viewfinder(c, false);
                        }
                        settings::save(&current_settings!());
                        return Ok(()); // GUI saiu; fim
                    }
                } else if stream_needed && ev_tx.is_empty() {
                    let _ = ev_tx.try_send(EngineEv::StreamStats { measured_fps });
                }
            }
            None => {
                // falha de decode: fallback fiel webcamize (FR-24) — JPEG cru no loopback
                send(ev_tx, EngineEv::PreviewLost("decode MJPEG falhou".into()));
                if let Some(writer) = writer.as_mut() {
                    let _ = writer.write_frame(&jpeg);
                }
            }
        }

        // 7. rate-limit monotônico (FPS é teto, não garantia — §6.5)
        let elapsed = t0.elapsed();
        let min_period = Duration::from_secs_f64(1.0 / target_fps as f64);
        if elapsed < min_period {
            std::thread::sleep(min_period - elapsed);
        }
    }
}

// helpers ---------------------------------------------------------------

fn busy_like(e: &str) -> bool {
    e.contains("I/O in progress") || e.contains("Device busy") || e.contains("Camera busy")
}

fn pause_busy_ms(base: u64, attempt: u32) {
    std::thread::sleep(Duration::from_millis(base * attempt as u64));
}

/// Lê a árvore de config atual e empurra para a GUI
fn push_tree(cam: &Camera, ev_tx: &Sender<EngineEv>) {
    send_tree(read_tree(cam), ev_tx);
}

fn read_tree(cam: &Camera) -> gphoto2::Result<Vec<CfgNode>> {
    let cam = match cam {
        Camera::Gphoto(camera) => camera,
        #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
        Camera::Canon(camera) => return Ok(camera.config()),
    };
    cam.config().wait().map(|root| root.children_iter().map(|w| snapshot_node(&w, "")).collect())
}

fn send_tree(config: gphoto2::Result<Vec<CfgNode>>, ev_tx: &Sender<EngineEv>) {
    match config {
        Ok(nodes) => {
            crate::core::log::log("DEBUG", &format!("tree re-enviada ({} na raiz)", nodes.len()));
            send(ev_tx, EngineEv::ConfigTree(nodes));
        }
        Err(e) => {
            crate::core::log::log("ERROR", &format!("get_config: {e}"));
            send(ev_tx, EngineEv::PreviewLost(format!("get_config: {e}")))
        }
    }
}

/// Copia um widget (e filhos recursivamente) para o snapshot serializável
fn snapshot_node(w: &Widget, path: &str) -> CfgNode {
    let name = w.name();
    let full = if path.is_empty() { name.clone() } else { format!("{path}/{name}") };
    let label = w.label();
    let ro = w.readonly();
    let info = w.info();

    let kind: CfgKind;
    let mut children: Vec<CfgNode> = Vec::new();
    let value = match w {
        Widget::Group(g) => {
            kind = CfgKind::Section;
            children = g.children_iter().map(|c| snapshot_node(&c, &full)).collect();
            None
        }
        Widget::Text(t) => {
            kind = CfgKind::Text;
            Some(CfgValue::Text(t.value()))
        }
        Widget::Range(r) => {
            kind = CfgKind::Range;
            let (rng, step) = r.range_and_step();
            Some(CfgValue::Range {
                value: r.value(),
                min: *rng.start(),
                max: *rng.end(),
                step,
            })
        }
        Widget::Toggle(t) => {
            kind = CfgKind::Toggle;
            Some(CfgValue::Toggle(t.toggled().unwrap_or(false)))
        }
        Widget::Radio(r) => {
            kind = CfgKind::Radio;
            Some(CfgValue::Radio {
                options: r.choices_iter().collect(),
                current: r.choice(),
            })
        }
        Widget::Button(_) => {
            kind = CfgKind::Button;
            None
        }
        Widget::Date(d) => {
            kind = CfgKind::Date;
            Some(CfgValue::Date(d.timestamp() as i64))
        }
    };

    CfgNode { name: full, label, kind, readonly: ro, info, value, children }
}

/// Aplica valor (string → tipo) ao widget `name` e envia à câmera.
/// `__press__` = clicar Button (foco etc.)
fn apply_config(cam: &Camera, name: &str, value: &str) -> Result<(), String> {
    let cam = match cam {
        Camera::Gphoto(camera) => camera,
        #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
        Camera::Canon(camera) => return camera.apply(name, value),
    };
    let root = cam.config().wait().map_err(|e| format!("get_config: {e}"))?;
    let w = find_widget(&root, name)
        .ok_or_else(|| format!("widget {name:?} não encontrado na tree"))?;
    match &w {
        Widget::Button(b) => b.press(cam).map_err(|e| format!("press: {e}")),
        _ => {
            let applied = match &w {
                Widget::Text(t) => t.set_value(value).map_err(|e| e.to_string()),
                Widget::Range(r) => {
                    let v: f32 = value.parse().map_err(|_| "valor numérico inválido")?;
                    r.set_value(v);
                    Ok(())
                }
                Widget::Toggle(t) => {
                    let v = matches!(value, "1") || value.eq_ignore_ascii_case("true");
                    t.set_toggled(v);
                    Ok(())
                }
                Widget::Radio(r) => {
                    r.set_choice(value).map_err(|e| format!("escolha {value:?}: {e}"))
                }
                _ => Ok(()),
            };
            // gp_camera_set_single_config
            applied.and_then(|()| cam.set_config(&w).wait().map_err(|e| format!("set_config: {e}")))
        }
    }
}

/// Busca path `/`-joined na tree (get_child_by_name por segmento —
/// gp_camera_get_single_config só resolve widgets da raiz)
fn find_widget(root: &gphoto2::widget::GroupWidget, path: &str) -> Option<Widget> {
    let mut parts = path.split('/');
    let seg = parts.next()?;
    let rest: Vec<&str> = parts.collect();
    let w = root.get_child_by_name(seg).ok()?;
    if rest.is_empty() {
        return Some(w);
    }
    match w {
        Widget::Group(g) => find_widget(&g, &rest.join("/")),
        _ => None,
    }
}

/// Busca recursiva de um widget por nome em qualquer nível da árvore
fn find_widget_recursive(w: Widget, target_name: &str) -> Option<Widget> {
    if w.name().eq_ignore_ascii_case(target_name) {
        return Some(w);
    }
    if let Widget::Group(g) = w {
        for child in g.children_iter() {
            if let Some(found) = find_widget_recursive(child, target_name) {
                return Some(found);
            }
        }
    }
    None
}

/// Ajusta o visor/obturador da câmera física via PTP (Canon EOS, Nikon, Sony).
/// Quando `on == false`, desativa o viewfinder, descendo o espelho e fechando o obturador.
/// Quando `on == true`, abre o visor para transmissão de preview.
fn set_camera_viewfinder(cam: &Camera, on: bool) {
    let cam = match cam {
        Camera::Gphoto(camera) => camera,
        #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
        Camera::Canon(camera) => {
            if let Err(error) = camera.live(on) {
                super::log::log("WARN", &error);
            }
            return;
        }
    };
    let Ok(root) = cam.config().wait() else { return; };
    let targets = ["actions/viewfinder", "viewfinder", "eosviewfinder", "settings/viewfinder"];
    for target in targets {
        let maybe_w = find_widget(&root, target).or_else(|| {
            for child in root.children_iter() {
                if let Some(w) = find_widget_recursive(child, target) {
                    return Some(w);
                }
            }
            None
        });

        if let Some(w) = maybe_w {
            let res = match &w {
                Widget::Toggle(t) => {
                    t.set_toggled(on);
                    cam.set_config(&w).wait()
                }
                Widget::Radio(r) => {
                    let choice = if on { "1" } else { "0" };
                    let _ = r.set_choice(choice);
                    cam.set_config(&w).wait()
                }
                Widget::Range(rg) => {
                    rg.set_value(if on { 1.0 } else { 0.0 });
                    cam.set_config(&w).wait()
                }
                _ => Ok(()),
            };
            if res.is_ok() {
                crate::core::log::log(
                    "INFO",
                    &format!(
                        "viewfinder ({target}) ajustado para {on} — obturador {}",
                        if on { "aberto" } else { "fechado" }
                    ),
                );
                return;
            }
        }
    }
}

/// Captura full-res + download para a sessão local (Fase 3).
/// Canon USB: capture_image rejeita se o preview está "no ar" ("I/O in progress")
/// → pausa única antes de 1 tentativa (retry dispara fotos duplicadas!).
fn capture_photo(cam: &Camera, ev_tx: &Sender<EngineEv>) {
    let cam = match cam {
        Camera::Gphoto(camera) => camera,
        #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
        Camera::Canon(camera) => {
            send(ev_tx, EngineEv::CaptureBusy);
            let event = match camera.capture(&session_dir()) {
                Ok(path) => EngineEv::CaptureDone {
                    path: Some(path.to_string_lossy().into_owned()), error: None,
                },
                Err(error) => EngineEv::CaptureDone { path: None, error: Some(error) },
            };
            send(ev_tx, event);
            return;
        }
    };
    crate::core::log::log("INFO", "captura iniciada");
    send(ev_tx, EngineEv::CaptureBusy);
    std::thread::sleep(Duration::from_millis(900));
    send(ev_tx, EngineEv::CaptureBusy);

    let fp = match cam.capture_image().wait() {
        Ok(fp) => fp,
        Err(e) => {
            crate::core::log::log("ERROR", &format!("capture_image: {e}"));
            send(ev_tx, EngineEv::CaptureDone {
                path: None,
                error: Some(format!("capture: {e}")),
            });
            return;
        }
    };
    let (folder, name) = (fp.folder().into_owned(), fp.name().into_owned());
    let session = session_dir();
    if let Err(e) = std::fs::create_dir_all(&session) {
        send(ev_tx, EngineEv::CaptureDone {
            path: None,
            error: Some(format!("mkdir {session:?}: {e}")),
        });
        return;
    }
    let dest = session.join(&name);
    let dest_s = dest.to_string_lossy().into_owned();
    send(ev_tx, EngineEv::CaptureBusy);
    if let Err(e) = cam.fs().download_to(&folder, &name, &dest).wait() {
        crate::core::log::log("ERROR", &format!("download {folder}/{name}: {e}"));
        send(ev_tx, EngineEv::CaptureDone {
            path: None,
            error: Some(format!("download {folder}/{name}: {e}")),
        });
        return;
    }
    let size = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
    if size < 1024 {
        send(ev_tx, EngineEv::CaptureDone {
            path: None,
            error: Some(format!("arquivo suspeito ({size} bytes): {dest_s}")),
        });
        return;
    }
    crate::core::log::log("INFO", &format!("captura ok: {dest_s}"));
    crate::core::notify::notify(
        &super::i18n::tr("Lenvix — Photo Captured"),
        &super::i18n::trf(
            "Saved as: {name}",
            &[("name", dest.file_name().unwrap_or_default().to_string_lossy().into_owned())],
        ),
        Some("camera-photo-symbolic"),
    );
    send(ev_tx, EngineEv::CaptureDone { path: Some(dest_s), error: None });
}

/// Pasta da sessão local (downloads de captura): ~/Imagens/Lenvix
#[cfg(not(windows))]
pub fn session_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    let pics = std::process::Command::new("xdg-user-dir")
        .arg("PICTURES")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{home}/Imagens"));
    std::path::PathBuf::from(pics).join("Lenvix")
}

#[cfg(windows)]
pub fn session_dir() -> PathBuf {
    gtk4::glib::user_special_dir(gtk4::glib::UserDirectory::Pictures)
        .unwrap_or_else(super::settings::dir)
        .join("Lenvix")
}

fn send(ev_tx: &Sender<EngineEv>, ev: EngineEv) {
    let _ = ev_tx.send_timeout(ev, Duration::from_secs(2));
}

/// Decodifica JPEG (MJPEG) → RGB. Retorna (w, h, bytes)
fn decode_rgb(jpeg: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut decoder = zune_jpeg::JpegDecoder::new(std::io::Cursor::new(jpeg));
    if decoder.decode_headers().is_err() {
        return None;
    }
    let info = decoder.info()?;
    let (w, h) = (info.width as u32, info.height as u32);
    match decoder.decode() {
        Ok(rgb) => Some((w, h, rgb)),
        Err(_) => None,
    }
}

#[test]
fn webcam_size_before_camera_connects() {
    let native = Some((1056, 704));
    let processing = Some((1280, 720));
    assert_eq!(webcam_size(None, None, None), (1920, 1080));
    assert_eq!(webcam_size(None, None, native), (1056, 704));
    assert_eq!(webcam_size(None, processing, native), (1280, 720));
    assert_eq!(webcam_size(Some((720, 1280)), processing, native), (720, 1280));
}
