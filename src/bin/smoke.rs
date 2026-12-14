//! Smoke test headless: engine de câmera sem GUI (valida o pipeline FR-01/FR-05).
//!
//! Uso: `smoke`        — 12s de preview e conta frames/fps
//!      `smoke webcam` — liga a webcam virtual, 8s, e valida com v4l2-ctl

use lenvix::core::camera::{CameraEngine, EngineCmd, EngineEv};
use std::{cell::RefCell, rc::Rc, time::{Duration, Instant}};

fn main() {
    lenvix::core::i18n::init(Some(&lenvix::core::settings::load().language));
    let arg = std::env::args().nth(1).unwrap_or_default();
    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    if matches!(arg.as_str(), "edsdk" | "edsdk-photo") {
        if let Err(error) = probe_edsdk(arg == "edsdk-photo") {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }
    let webcam_mode = arg == "webcam";
    #[cfg(not(any(windows, target_os = "linux")))]
    if webcam_mode {
        eprintln!("{}", lenvix::core::stream::unavailable());
        std::process::exit(1);
    }
    let config_mode = arg == "config";
    let engine = Rc::new(RefCell::new(CameraEngine::spawn()));
    if matches!(arg.as_str(), "connect" | "live") {
        let result = probe_connection(&engine.borrow()).and_then(|model| {
            if arg == "live" {
                probe_live(&engine.borrow())?;
            }
            Ok(model)
        });
        engine.borrow_mut().shutdown();
        match result {
            Ok(model) => println!("Conexão USB confirmada: {model}"),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
        return;
    }
    let ev_rx = engine.borrow().ev_rx.clone();

    let t0 = Instant::now();
    let secs = if webcam_mode {
        60
    } else if config_mode {
        30
    } else {
        12
    };
    let mut frames = 0usize;
    let mut last_fps = 0.0;
    let mut dims = (0u32, 0u32);
    let mut tree_pushed = false;

    if webcam_mode {
        engine.borrow().cmd_tx.send(EngineCmd::SetWebcam(true)).expect("cmd fail");
    }
    if config_mode {
        engine.borrow().cmd_tx.send(EngineCmd::GetConfig).ok();
        engine.borrow().cmd_tx.send(EngineCmd::Capture).ok();
    }

    loop {
        if t0.elapsed() >= Duration::from_secs(secs) {
            break;
        }
        for ev in ev_rx.try_iter() {
            match ev {
                EngineEv::AppState { .. } => {}
                EngineEv::Connected(on) => println!("conectado: {on}"),
                EngineEv::CamerasList { cameras, active } => {
                    println!("câmeras: {cameras:?} ativa: {active:?}");
                }
                EngineEv::CameraOpened { model } => println!("aberta: {model}"),
                EngineEv::CameraConnectionFailed(error) => eprintln!("connect: {error}"),
                EngineEv::Frame { w, h, measured_fps, .. } => {
                    frames += 1;
                    last_fps = measured_fps;
                    dims = (w, h);
                }
                EngineEv::PreviewLost(e) => eprintln!("preview lost: {e}"),
                EngineEv::WebcamStatus { on, path, card, error } => {
                    println!("webcam: {on} {path:?} card={card:?} {error:?}")
                }
                EngineEv::ConfigTree(nodes) => {
                    let flat = count_nodes(&nodes);
                    println!("config tree: {flat} widgets ({} na raiz)", nodes.len());
                    if config_mode && !tree_pushed {
                        tree_pushed = true;
                        // teste no-op de SetConfig: re-aplica o valor corrente de um Radio
                        let radio = first_radio(&nodes);
                        if let Some((name, current)) = radio.clone() {
                            println!("teste set (no-op): {name}={current}");
                            engine
                                .borrow()
                                .cmd_tx
                                .send(EngineCmd::SetConfig { name, value: current })
                                .ok();
                        }
                        // botão (foco) — melhor esforço
                        if let Some(name) = first_button(&nodes) {
                            println!("teste press: {name}");
                            engine.borrow().cmd_tx.send(EngineCmd::PressButton { name }).ok();
                        }
                    }
                }
                EngineEv::CaptureBusy => println!("captura: busy"),
                EngineEv::CaptureDone { path, error } => {
                    println!("captura: {path:?} {error:?}");
                    break;
                }
                EngineEv::Fatal(e) => {
                    eprintln!("FATAL: {e}");
                    std::process::exit(1);
                }
                EngineEv::DevicesList { .. }
                | EngineEv::LiveViewStatus(_)
                | EngineEv::VideoSizes { .. }
                | EngineEv::StreamStats { .. }
                | EngineEv::RecordingStarted { .. }
                | EngineEv::RecordingProgress { .. }
                | EngineEv::RecordingDone { .. } => {}
            }
        }
    }

    if webcam_mode {
        #[cfg(target_os = "linux")]
        println!("--- v4l2-ctl /dev/video9 ---");
        #[cfg(target_os = "linux")]
        let _ = std::process::Command::new("v4l2-ctl")
            .arg("-d/dev/video9")
            .arg("--all")
            .status();
        // desliga a webcam (fecha fd) e sai
        engine.borrow().cmd_tx.send(EngineCmd::SetWebcam(false)).ok();
        std::thread::sleep(Duration::from_secs(2));
    }

    println!("smoke: {frames} frames em {secs}s → {last_fps:.1} fps ({}×{})", dims.0, dims.1);
    engine.borrow_mut().shutdown();
}

#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
fn probe_edsdk(photo: bool) -> Result<(), String> {
    let sdk = lenvix::core::edsdk::Sdk::discover()?.ok_or("EDSDK indisponível")?;
    let devices = sdk.list()?;
    println!("EDSDK: {devices:?}");
    let [(model, port)] = devices.as_slice() else {
        return Err("Conecte uma única câmera Canon.".into());
    };
    let camera = sdk.open(model, port)?;
    if photo {
        let path = camera.capture(&lenvix::core::camera::session_dir())?;
        let size = std::fs::metadata(&path).map_err(|e| e.to_string())?.len();
        println!("{} ({size} bytes)", path.display());
        return Ok(());
    }
    println!("Controles: {:?}", camera.config().iter().map(|n| &n.name).collect::<Vec<_>>());
    for cycle in 1..=3 {
        camera.live(true)?;
        let mut dims = (0, 0);
        for _ in 0..10 {
            let jpeg = camera.preview()?;
            let frame = image::load_from_memory(&jpeg).map_err(|e| e.to_string())?;
            dims = (frame.width(), frame.height());
        }
        camera.live(false)?;
        println!("Ciclo {cycle}: 10 JPEGs decodificados, {dims:?}");
        std::thread::sleep(Duration::from_millis(700));
    }
    Ok(())
}

fn probe_live(engine: &CameraEngine) -> Result<(), String> {
    engine.cmd_tx.send(EngineCmd::SetLiveView(true)).map_err(|e| e.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut active = false;
    let mut frames = 0;
    while Instant::now() < deadline {
        match engine.ev_rx.recv_deadline(deadline).map_err(|e| e.to_string())? {
            EngineEv::LiveViewStatus(true) => active = true,
            EngineEv::Frame { w, h, rgba, .. } if active && rgba.len() == (w * h * 4) as usize => {
                frames += 1;
                if frames == 30 {
                    println!("Live View: {frames} quadros RGBA, {w}×{h}");
                    engine.cmd_tx.send(EngineCmd::SetLiveView(false)).map_err(|e| e.to_string())?;
                }
            }
            EngineEv::LiveViewStatus(false) if frames >= 30 => return Ok(()),
            EngineEv::PreviewLost(error) | EngineEv::Fatal(error) => return Err(error),
            _ => {}
        }
    }
    Err("Tempo esgotado aguardando o Live View".into())
}

fn probe_connection(engine: &CameraEngine) -> Result<String, String> {
    engine.cmd_tx.send(EngineCmd::SetConnected(true)).map_err(|error| error.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match engine.ev_rx.recv_deadline(deadline) {
            Ok(EngineEv::CameraOpened { model }) => return Ok(model),
            Ok(EngineEv::CameraConnectionFailed(error) | EngineEv::Fatal(error)) => return Err(error),
            Ok(_) => {}
            Err(error) => return Err(error.to_string()),
        }
    }
}

fn count_nodes(nodes: &[lenvix::core::config::CfgNode]) -> usize {
    nodes.iter().map(|n| 1 + count_nodes(&n.children)).sum()
}

fn first_radio(nodes: &[lenvix::core::config::CfgNode]) -> Option<(String, String)> {
    for n in nodes {
        if !n.readonly
            && let Some(current) = n.value.as_ref().and_then(|v| match v {
                lenvix::core::config::CfgValue::Radio { current, .. } => Some(current.clone()),
                _ => None,
            })
        {
            let prio = n.name.contains("reviewtime");
            if prio || n.kind == lenvix::core::config::CfgKind::Radio {
                return Some((n.name.clone(), current.clone()));
            }
        }
        if let Some(c) = first_radio(&n.children) {
            return Some(c);
        }
    }
    None
}

fn first_button(nodes: &[lenvix::core::config::CfgNode]) -> Option<String> {
    for n in nodes {
        if n.name.contains("autofocusdrive") {
            return Some(n.name.clone());
        }
        if let Some(c) = first_button(&n.children) {
            return Some(c);
        }
    }
    None
}
