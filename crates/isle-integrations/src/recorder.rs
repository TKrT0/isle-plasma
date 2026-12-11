use crate::events::{EventSink, SystemEvent};
use chrono::Local;
use isle_core::{RecorderAction, RecorderBackend, RecorderConfig, RecordingStatus};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tracing::{debug, info, warn};

#[derive(Debug, Clone)]
pub(crate) enum RecorderCmd {
    Action(RecorderAction),
    UpdateConfig(RecorderConfig),
}

#[derive(Clone)]
pub struct RecorderController {
    tx: UnboundedSender<RecorderCmd>,
}

impl RecorderController {
    pub(crate) fn new_channel() -> (Self, UnboundedReceiver<RecorderCmd>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (Self { tx }, rx)
    }

    pub fn send_action(&self, action: RecorderAction) {
        let _ = self.tx.send(RecorderCmd::Action(action));
    }

    pub fn update_config(&self, cfg: RecorderConfig) {
        let _ = self.tx.send(RecorderCmd::UpdateConfig(cfg));
    }
}

pub fn spawn_recorder_monitor(config: RecorderConfig, sink: EventSink) -> RecorderController {
    let (tx, rx) = mpsc::unbounded_channel();
    thread::Builder::new()
        .name("isle-recorder".to_string())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    warn!("failed to create tokio runtime for recorder: {e}");
                    return;
                }
            };
            rt.block_on(run_recorder_loop(config, sink, rx));
        })
        .expect("failed to spawn isle-recorder thread");

    RecorderController { tx }
}

struct LocalProcess {
    backend: String,
    label: String,
    child: Child,
    output_path: PathBuf,
    /// When footage started reaching the file. gpu-screen-recorder first waits for the
    /// screen-picker portal, so until then nothing is being recorded.
    started_at: Option<Instant>,
}

/// Marker gpu-screen-recorder writes on its first captured frame (`-write-first-frame-ts`).
fn first_frame_marker(path: &std::path::Path) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(".ts");
    PathBuf::from(p)
}

/// Recording has really begun: the first frame was captured (or footage is in the file).
fn has_footage(path: &std::path::Path) -> bool {
    first_frame_marker(path).exists() || std::fs::metadata(path).is_ok_and(|m| m.len() > 4096)
}

/// Announces how a local recording ended: saved, or cancelled (nothing recorded, e.g. the
/// screen picker was dismissed) with its empty file removed.
fn announce_end(sink: &EventSink, lp: &LocalProcess) {
    let recorded = has_footage(&lp.output_path);
    let _ = std::fs::remove_file(first_frame_marker(&lp.output_path));
    if recorded {
        let file = lp
            .output_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Video guardado")
            .to_string();
        sink(SystemEvent::InfoToast {
            title: "Grabación guardada".to_string(),
            failed: false,
            subtitle: file,
        });
    } else {
        let _ = std::fs::remove_file(&lp.output_path);
        sink(SystemEvent::InfoToast {
            title: "Grabación cancelada".to_string(),
            failed: true,
            subtitle: "No se grabó nada".to_string(),
        });
    }
}

fn find_bin(name: &str) -> Option<PathBuf> {
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let p = dir.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    for prefix in ["/usr/bin", "/usr/local/bin"] {
        let p = PathBuf::from(prefix).join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

pub(crate) async fn run_recorder_loop(
    mut cfg: RecorderConfig,
    sink: EventSink,
    mut rx: UnboundedReceiver<RecorderCmd>,
) {
    let gsr_bin = find_bin("gpu-screen-recorder");
    let spectacle_bin = find_bin("spectacle");
    let gsr_available = gsr_bin.is_some();

    let mut local_proc: Option<LocalProcess> = None;
    let mut obs_ws: Option<WsClient> = None;
    let mut obs_connected = false;
    let mut obs_recording = false;
    let mut obs_paused = false;
    let mut obs_streaming = false;
    let mut obs_replay_active = false;
    let mut obs_elapsed_base: u64 = 0;
    let mut obs_started_at: Option<Instant> = None;
    let mut obs_mic_inputs: HashSet<String> = HashSet::new();
    let mut req_counter: u64 = 1;
    let mut obs_backoff_secs: u64 = 3;
    let mut next_obs_attempt = Instant::now();

    let emit_status = |sink: &EventSink,
                       local_proc: &Option<LocalProcess>,
                       obs_connected: bool,
                       obs_recording: bool,
                       obs_paused: bool,
                       obs_streaming: bool,
                       obs_replay_active: bool,
                       obs_elapsed_base: u64,
                       obs_started_at: Option<Instant>| {
        let recording = if obs_connected && (obs_recording || obs_streaming) {
            let live_delta = if obs_paused {
                0
            } else {
                obs_started_at.map_or(0, |t| t.elapsed().as_secs())
            };
            Some(RecordingStatus {
                backend: "OBS".to_string(),
                label: if obs_recording {
                    "OBS".to_string()
                } else {
                    "OBS Live".to_string()
                },
                elapsed_secs: obs_elapsed_base + live_delta,
                paused: obs_paused,
                can_pause: obs_recording,
                replay_active: obs_replay_active,
            })
        } else {
            local_proc.as_ref().and_then(|lp| {
                Some(RecordingStatus {
                    backend: lp.backend.clone(),
                    label: lp.label.clone(),
                    elapsed_secs: lp.started_at?.elapsed().as_secs(),
                    paused: false,
                    can_pause: false,
                    replay_active: false,
                })
            })
        };
        sink(SystemEvent::RecorderUpdated {
            recording,
            obs_connected,
            gsr_available,
        });
    };

    emit_status(
        &sink,
        &local_proc,
        false,
        false,
        false,
        false,
        false,
        0,
        None,
    );

    loop {
        // Attempt passive OBS WebSocket connection with exponential backoff (3s -> 6s -> 12s -> 20s)
        // when OBS is closed, so idle wakeups stay near zero while still reconnecting quickly.
        let want_obs =
            cfg.enabled && matches!(cfg.backend, RecorderBackend::Auto | RecorderBackend::Obs);
        if want_obs && obs_ws.is_none() && Instant::now() >= next_obs_attempt {
            if let Ok(mut client) = connect_obs_ws(&cfg.obs_url, cfg.obs_password.as_deref()).await
            {
                info!(url = %cfg.obs_url, "connected to OBS WebSocket v5");
                obs_connected = true;
                obs_backoff_secs = 3;
                obs_mic_inputs.clear();
                // Ask OBS for current recording status, replay status, and audio input list
                for req_type in [
                    "GetRecordStatus",
                    "GetStreamStatus",
                    "GetReplayBufferStatus",
                    "GetInputList",
                ] {
                    req_counter += 1;
                    let _ = client
                        .send_json(&json!({
                            "op": 6,
                            "d": { "requestType": req_type, "requestId": format!("init-{req_counter}") }
                        }))
                        .await;
                }
                obs_ws = Some(client);
                emit_status(
                    &sink,
                    &local_proc,
                    obs_connected,
                    obs_recording,
                    obs_paused,
                    obs_streaming,
                    obs_replay_active,
                    obs_elapsed_base,
                    obs_started_at,
                );
            } else {
                next_obs_attempt = Instant::now() + Duration::from_secs(obs_backoff_secs);
                obs_backoff_secs = (obs_backoff_secs * 2).min(20);
            }
        }

        let need_recording_tick = local_proc.is_some()
            || (obs_connected && (obs_recording || obs_streaming) && !obs_paused);
        let waiting_for_footage = local_proc
            .as_ref()
            .is_some_and(|lp| lp.started_at.is_none());
        let timer_dur: Option<Duration> = if waiting_for_footage {
            Some(Duration::from_millis(100))
        } else if need_recording_tick {
            Some(Duration::from_secs(1))
        } else if want_obs && obs_ws.is_none() {
            Some(
                next_obs_attempt
                    .saturating_duration_since(Instant::now())
                    .max(Duration::from_millis(50)),
            )
        } else {
            None
        };

        tokio::select! {
            maybe_cmd = rx.recv() => {
                let Some(cmd) = maybe_cmd else { break; };
                match cmd {
                    RecorderCmd::UpdateConfig(next_cfg) => {
                        let url_changed = cfg.obs_url != next_cfg.obs_url || cfg.obs_password != next_cfg.obs_password;
                        cfg = next_cfg;
                        obs_backoff_secs = 3;
                        next_obs_attempt = Instant::now();
                        if url_changed || !cfg.enabled {
                            obs_ws = None;
                            obs_connected = false;
                            obs_recording = false;
                            obs_paused = false;
                            obs_streaming = false;
                            emit_status(&sink, &local_proc, false, false, false, false, false, 0, None);
                        }
                    }
                    RecorderCmd::Action(action) => {
                        if !cfg.enabled {
                            continue;
                        }
                        if obs_ws.is_none() && want_obs {
                            // Try one immediate OBS connection in case the user just opened OBS.
                            if let Ok(mut client) = connect_obs_ws(&cfg.obs_url, cfg.obs_password.as_deref()).await {
                                info!(url = %cfg.obs_url, "connected to OBS WebSocket v5");
                                obs_connected = true;
                                obs_backoff_secs = 3;
                                obs_mic_inputs.clear();
                                for req_type in ["GetRecordStatus", "GetStreamStatus", "GetReplayBufferStatus", "GetInputList"] {
                                    req_counter += 1;
                                    let _ = client
                                        .send_json(&json!({
                                            "op": 6,
                                            "d": { "requestType": req_type, "requestId": format!("init-{req_counter}") }
                                        }))
                                        .await;
                                }
                                obs_ws = Some(client);
                            }
                        }
                        if let Some(ws) = obs_ws.as_mut() {
                            let req_type = match action {
                                RecorderAction::ToggleStartStop => "ToggleRecord",
                                RecorderAction::TogglePause => "ToggleRecordPause",
                                RecorderAction::SaveReplay => "SaveReplayBuffer",
                            };
                            req_counter += 1;
                            if ws.send_json(&json!({
                                "op": 6,
                                "d": { "requestType": req_type, "requestId": format!("act-{req_counter}") }
                            })).await.is_err() {
                                obs_ws = None;
                                obs_connected = false;
                                obs_recording = false;
                                obs_backoff_secs = 3;
                                next_obs_attempt = Instant::now() + Duration::from_secs(3);
                                emit_status(&sink, &local_proc, false, false, false, false, false, 0, None);
                            }
                        } else {
                            handle_local_action(
                                action,
                                &cfg,
                                gsr_bin.as_ref(),
                                spectacle_bin.as_ref(),
                                &mut local_proc,
                                &sink,
                            )
                            .await;
                            emit_status(
                                &sink,
                                &local_proc,
                                obs_connected,
                                obs_recording,
                                obs_paused,
                                obs_streaming,
                                obs_replay_active,
                                obs_elapsed_base,
                                obs_started_at,
                            );
                        }
                    }
                }
            }

            ws_msg = async {
                if let Some(ws) = obs_ws.as_mut() {
                    ws.read_text().await
                } else {
                    std::future::pending::<Result<Option<String>, String>>().await
                }
            } => {
                match ws_msg {
                    Ok(Some(text)) => {
                        if let Ok(val) = serde_json::from_str::<Value>(&text) {
                            let op = val["op"].as_u64().unwrap_or(99);
                            match op {
                                // Op 5: Event
                                5 => {
                                    let ev_type = val["d"]["eventType"].as_str().unwrap_or("");
                                    let data = &val["d"]["eventData"];
                                    match ev_type {
                                        "RecordStateChanged" => {
                                            let active = data["outputActive"].as_bool().unwrap_or(false);
                                            let state_str = data["outputState"].as_str().unwrap_or("");
                                            if state_str.contains("PAUSED") {
                                                if let Some(t) = obs_started_at.take() {
                                                    obs_elapsed_base += t.elapsed().as_secs();
                                                }
                                                obs_recording = true;
                                                obs_paused = true;
                                            } else if state_str.contains("RESUMED") {
                                                obs_recording = true;
                                                obs_paused = false;
                                                obs_started_at = Some(Instant::now());
                                            } else if active || state_str.contains("STARTED") {
                                                if !obs_recording {
                                                    obs_elapsed_base = 0;
                                                    obs_started_at = Some(Instant::now());
                                                }
                                                obs_recording = true;
                                                obs_paused = false;
                                            } else if state_str.contains("STOPPED") || !active {
                                                let was_rec = obs_recording;
                                                obs_recording = false;
                                                obs_paused = false;
                                                obs_elapsed_base = 0;
                                                obs_started_at = None;
                                                if was_rec {
                                                    let path_hint = data["outputPath"]
                                                        .as_str()
                                                        .and_then(|p| std::path::Path::new(p).file_name())
                                                        .and_then(|n| n.to_str())
                                                        .unwrap_or("Video guardado");
                                                    sink(SystemEvent::InfoToast {
                                                        title: "Grabación OBS guardada".to_string(),
                                                        failed: false,
                                                        subtitle: path_hint.to_string(),
                                                    });
                                                }
                                            }
                                            emit_status(&sink, &local_proc, obs_connected, obs_recording, obs_paused, obs_streaming, obs_replay_active, obs_elapsed_base, obs_started_at);
                                        }
                                        "StreamStateChanged" => {
                                            let active = data["outputActive"].as_bool().unwrap_or(false);
                                            obs_streaming = active;
                                            if active && obs_started_at.is_none() {
                                                obs_elapsed_base = 0;
                                                obs_started_at = Some(Instant::now());
                                            } else if !active && !obs_recording {
                                                obs_elapsed_base = 0;
                                                obs_started_at = None;
                                            }
                                            emit_status(&sink, &local_proc, obs_connected, obs_recording, obs_paused, obs_streaming, obs_replay_active, obs_elapsed_base, obs_started_at);
                                        }
                                        "ReplayBufferStateChanged" => {
                                            obs_replay_active = data["outputActive"].as_bool().unwrap_or(false);
                                            emit_status(&sink, &local_proc, obs_connected, obs_recording, obs_paused, obs_streaming, obs_replay_active, obs_elapsed_base, obs_started_at);
                                        }
                                        "ReplayBufferSaved" => {
                                            sink(SystemEvent::InfoToast {
                                                title: "Replay guardado".to_string(),
                                                failed: false,
                                                subtitle: "OBS Replay Buffer".to_string(),
                                            });
                                        }
                                        "InputMuteStateChanged" => {
                                            let name = data["inputName"].as_str().unwrap_or("");
                                            let muted = data["inputMuted"].as_bool().unwrap_or(false);
                                            if obs_mic_inputs.contains(name) || looks_like_mic_input(name, "") {
                                                debug!(input = %name, muted, "OBS mic mute state changed");
                                                sink(SystemEvent::MicMute {
                                                    muted,
                                                    show_osd: true,
                                                });
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                                // Op 7: RequestResponse
                                7 => {
                                    let req_type = val["d"]["requestType"].as_str().unwrap_or("");
                                    let resp = &val["d"]["responseData"];
                                    match req_type {
                                        "GetRecordStatus" => {
                                            let active = resp["outputActive"].as_bool().unwrap_or(false);
                                            let paused = resp["outputPaused"].as_bool().unwrap_or(false);
                                            let dur_ms = resp["outputDuration"].as_u64().unwrap_or(0);
                                            obs_recording = active;
                                            obs_paused = paused;
                                            obs_elapsed_base = dur_ms / 1000;
                                            obs_started_at = if active && !paused { Some(Instant::now()) } else { None };
                                            emit_status(&sink, &local_proc, obs_connected, obs_recording, obs_paused, obs_streaming, obs_replay_active, obs_elapsed_base, obs_started_at);
                                        }
                                        "GetStreamStatus" => {
                                            obs_streaming = resp["outputActive"].as_bool().unwrap_or(false);
                                            emit_status(&sink, &local_proc, obs_connected, obs_recording, obs_paused, obs_streaming, obs_replay_active, obs_elapsed_base, obs_started_at);
                                        }
                                        "GetReplayBufferStatus" => {
                                            obs_replay_active = resp["outputActive"].as_bool().unwrap_or(false);
                                            emit_status(&sink, &local_proc, obs_connected, obs_recording, obs_paused, obs_streaming, obs_replay_active, obs_elapsed_base, obs_started_at);
                                        }
                                        "GetInputList" => {
                                            if let Some(inputs) = resp["inputs"].as_array() {
                                                let mut to_query = Vec::new();
                                                for inp in inputs {
                                                    let name = inp["inputName"].as_str().unwrap_or("");
                                                    let kind = inp["inputKind"].as_str().unwrap_or("");
                                                    if looks_like_mic_input(name, kind) {
                                                        obs_mic_inputs.insert(name.to_string());
                                                        to_query.push(name.to_string());
                                                    }
                                                }
                                                if let Some(ws) = obs_ws.as_mut() {
                                                    for mic_name in to_query {
                                                        req_counter += 1;
                                                        let _ = ws.send_json(&json!({
                                                            "op": 6,
                                                            "d": {
                                                                "requestType": "GetInputMute",
                                                                "requestId": format!("mic-{req_counter}"),
                                                                "requestData": { "inputName": mic_name }
                                                            }
                                                        })).await;
                                                    }
                                                }
                                            }
                                        }
                                        "GetInputMute" => {
                                            if let Some(muted) = resp["inputMuted"].as_bool() {
                                                sink(SystemEvent::MicMute {
                                                    muted,
                                                    show_osd: false,
                                                });
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    Ok(None) | Err(_) => {
                        debug!("OBS WebSocket disconnected");
                        obs_ws = None;
                        obs_connected = false;
                        obs_recording = false;
                        obs_paused = false;
                        obs_streaming = false;
                        obs_replay_active = false;
                        obs_elapsed_base = 0;
                        obs_started_at = None;
                        obs_backoff_secs = 3;
                        next_obs_attempt = Instant::now() + Duration::from_secs(3);
                        emit_status(&sink, &local_proc, false, false, false, false, false, 0, None);
                    }
                }
            }

            _ = async {
                if let Some(dur) = timer_dur {
                    tokio::time::sleep(dur).await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {
                // Check if a local recording child exited on its own
                if let Some(lp) = local_proc.as_mut() {
                    match lp.child.try_wait() {
                        Ok(Some(_)) => {
                            announce_end(&sink, lp);
                            local_proc = None;
                            emit_status(&sink, &local_proc, obs_connected, obs_recording, obs_paused, obs_streaming, obs_replay_active, obs_elapsed_base, obs_started_at);
                        }
                        Ok(None) => {
                            if lp.started_at.is_none() && has_footage(&lp.output_path) {
                                lp.started_at = Some(Instant::now());
                            }
                            // Tick live MM:SS elapsed counter on the pill
                            emit_status(&sink, &local_proc, obs_connected, obs_recording, obs_paused, obs_streaming, obs_replay_active, obs_elapsed_base, obs_started_at);
                        }
                        Err(_) => {}
                    }
                } else if obs_connected && (obs_recording || obs_streaming) && !obs_paused {
                    emit_status(&sink, &local_proc, obs_connected, obs_recording, obs_paused, obs_streaming, obs_replay_active, obs_elapsed_base, obs_started_at);
                }
            }
        }
    }
}

fn looks_like_mic_input(name: &str, kind: &str) -> bool {
    let lk = kind.to_ascii_lowercase();
    if lk.contains("input_capture") || lk.contains("mic") {
        return true;
    }
    let ln = name.to_ascii_lowercase();
    ln.contains("mic") || ln.contains("micrófono") || ln.contains("microfono") || ln.contains("aux")
}

fn resolve_output_dir(cfg: &RecorderConfig) -> PathBuf {
    if let Some(custom) = &cfg.output_dir {
        let expanded = if let Some(rest) = custom.strip_prefix("~/") {
            dirs::home_dir()
                .map(|h| h.join(rest))
                .unwrap_or_else(|| PathBuf::from(custom))
        } else {
            PathBuf::from(custom)
        };
        let _ = fs::create_dir_all(&expanded);
        return expanded;
    }
    let dir = dirs::video_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join("Videos")))
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("Isle");
    let _ = fs::create_dir_all(&dir);
    dir
}

async fn handle_local_action(
    action: RecorderAction,
    cfg: &RecorderConfig,
    gsr_bin: Option<&PathBuf>,
    spectacle_bin: Option<&PathBuf>,
    local_proc: &mut Option<LocalProcess>,
    sink: &EventSink,
) {
    match action {
        RecorderAction::ToggleStartStop => {
            if let Some(mut lp) = local_proc.take() {
                let pid = lp.child.id();
                // Send SIGINT so gpu-screen-recorder / spectacle finalizes the MP4 trailer cleanly.
                let _ = Command::new("kill")
                    .args(["-INT", &pid.to_string()])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
                let start = Instant::now();
                while start.elapsed() < Duration::from_secs(3) {
                    if let Ok(Some(_)) = lp.child.try_wait() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                let _ = lp.child.kill();
                let _ = lp.child.wait();
                announce_end(sink, &lp);
                return;
            }

            let out_dir = resolve_output_dir(cfg);
            let stamp = Local::now().format("%Y%m%d-%H%M%S");
            let out_path = out_dir.join(format!("isle-{stamp}.mp4"));

            let use_gsr = gsr_bin.is_some()
                && matches!(
                    cfg.backend,
                    RecorderBackend::Auto | RecorderBackend::GpuScreenRecorder
                );

            if use_gsr && let Some(bin) = gsr_bin {
                let mut cmd = Command::new(bin);
                cmd.args([
                    "-w",
                    "portal",
                    "-write-first-frame-ts",
                    "yes",
                    "-f",
                    &cfg.fps.clamp(24, 120).to_string(),
                    "-o",
                ])
                .arg(&out_path);
                if cfg.audio {
                    cmd.args(["-a", "default_output"]);
                }
                match cmd
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                {
                    Ok(child) => {
                        info!(path = %out_path.display(), "started gpu-screen-recorder");
                        *local_proc = Some(LocalProcess {
                            backend: "GSR".to_string(),
                            label: "Grabando".to_string(),
                            child,
                            output_path: out_path,
                            started_at: None,
                        });
                    }
                    Err(err) => {
                        warn!("failed to launch gpu-screen-recorder: {err}");
                        sink(SystemEvent::InfoToast {
                            title: "Error al grabar".to_string(),
                            failed: true,
                            subtitle: "No se pudo abrir gpu-screen-recorder".to_string(),
                        });
                    }
                }
            } else if let Some(bin) = spectacle_bin
                && cfg.backend != RecorderBackend::Obs
            {
                let webm_path = out_dir.join(format!("isle-{stamp}.webm"));
                match Command::new(bin)
                    .args(["-b", "-n", "--record", "r", "-o"])
                    .arg(&webm_path)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                {
                    Ok(child) => {
                        info!(path = %webm_path.display(), "started KDE Spectacle recording");
                        *local_proc = Some(LocalProcess {
                            backend: "Spectacle".to_string(),
                            label: "Grabando".to_string(),
                            child,
                            output_path: webm_path,
                            // Spectacle writes the file only at the end: count from launch.
                            started_at: Some(Instant::now()),
                        });
                    }
                    Err(err) => {
                        warn!("failed to launch spectacle: {err}");
                    }
                }
            } else {
                sink(SystemEvent::InfoToast {
                    title: "Sin grabador disponible".to_string(),
                    failed: true,
                    subtitle: "Abre OBS o instala gpu-screen-recorder".to_string(),
                });
            }
        }
        RecorderAction::SaveReplay => {
            if let Some(lp) = local_proc.as_ref()
                && lp.backend == "GSR"
            {
                let _ = Command::new("kill")
                    .args(["-USR1", &lp.child.id().to_string()])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
                sink(SystemEvent::InfoToast {
                    title: "Replay guardado".to_string(),
                    failed: false,
                    subtitle: "gpu-screen-recorder".to_string(),
                });
            }
        }
        RecorderAction::TogglePause => {}
    }
}

// ── Minimal RFC 6455 Local WebSocket Client for OBS WebSocket v5 ──

struct WsClient {
    stream: TcpStream,
    mask_seed: u32,
}

async fn connect_obs_ws(url: &str, password: Option<&str>) -> Result<WsClient, String> {
    let stripped = url
        .strip_prefix("ws://")
        .ok_or_else(|| "only local ws:// URLs supported".to_string())?;
    let (host_port, path) = match stripped.split_once('/') {
        Some((hp, p)) => (hp, format!("/{p}")),
        None => (stripped, "/".to_string()),
    };

    let stream = tokio::time::timeout(Duration::from_millis(800), TcpStream::connect(host_port))
        .await
        .map_err(|_| "connect timeout".to_string())?
        .map_err(|e| format!("tcp connect: {e}"))?;

    let mut ws = WsClient {
        stream,
        mask_seed: 0x51a7_c3b9,
    };

    let req = format!(
        "GET {path} HTTP/1.1\r\n\
         Host: {host_port}\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
         Sec-WebSocket-Version: 13\r\n\r\n"
    );
    ws.stream
        .write_all(req.as_bytes())
        .await
        .map_err(|e| format!("handshake write: {e}"))?;

    let mut hdr_buf = Vec::with_capacity(512);
    let mut byte = [0u8; 1];
    while hdr_buf.len() < 4096 {
        tokio::time::timeout(Duration::from_secs(2), ws.stream.read_exact(&mut byte))
            .await
            .map_err(|_| "handshake timeout".to_string())?
            .map_err(|e| format!("handshake read: {e}"))?;
        hdr_buf.push(byte[0]);
        if hdr_buf.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    let hdr_str = String::from_utf8_lossy(&hdr_buf);
    if !hdr_str.contains(" 101 ") {
        return Err(format!("non-101 response: {hdr_str}"));
    }

    // OBS WebSocket v5 Op 0: Hello
    let hello_raw = tokio::time::timeout(Duration::from_secs(2), ws.read_text())
        .await
        .map_err(|_| "hello timeout".to_string())??
        .ok_or_else(|| "closed before hello".to_string())?;
    let hello: Value = serde_json::from_str(&hello_raw).map_err(|e| format!("hello json: {e}"))?;
    if hello["op"].as_u64() != Some(0) {
        return Err("expected OBS Hello (op 0)".to_string());
    }

    let mut identify_d = json!({
        "rpcVersion": 1,
        // Outputs (1 << 6 = 64) | Inputs (1 << 3 = 8) = 72
        "eventSubscriptions": 72
    });
    if let (Some(challenge), Some(salt)) = (
        hello["d"]["authentication"]["challenge"].as_str(),
        hello["d"]["authentication"]["salt"].as_str(),
    ) {
        let pwd = password.unwrap_or("");
        let auth = compute_obs_v5_auth(pwd, salt, challenge);
        identify_d["authentication"] = Value::String(auth);
    }

    ws.send_json(&json!({ "op": 1, "d": identify_d })).await?;

    // Expect Op 2: Identified
    let id_raw = tokio::time::timeout(Duration::from_secs(2), ws.read_text())
        .await
        .map_err(|_| "identify timeout".to_string())??
        .ok_or_else(|| "closed before identified (check OBS WebSocket password)".to_string())?;
    let identified: Value =
        serde_json::from_str(&id_raw).map_err(|e| format!("identified json: {e}"))?;
    if identified["op"].as_u64() != Some(2) {
        return Err("OBS WebSocket Identify rejected".to_string());
    }

    Ok(ws)
}

impl WsClient {
    async fn send_json(&mut self, value: &Value) -> Result<(), String> {
        let payload = serde_json::to_vec(value).map_err(|e| format!("json encode: {e}"))?;
        self.send_frame(0x1, &payload).await
    }

    async fn send_frame(&mut self, opcode: u8, payload: &[u8]) -> Result<(), String> {
        self.mask_seed = self
            .mask_seed
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        let mask = self.mask_seed.to_be_bytes();

        let mut frame = Vec::with_capacity(payload.len() + 14);
        frame.push(0x80 | (opcode & 0x0f));
        let len = payload.len();
        if len < 126 {
            frame.push(0x80 | (len as u8));
        } else if len <= 65_535 {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(len as u64).to_be_bytes());
        }
        frame.extend_from_slice(&mask);
        for (i, &b) in payload.iter().enumerate() {
            frame.push(b ^ mask[i % 4]);
        }

        self.stream
            .write_all(&frame)
            .await
            .map_err(|e| format!("ws write: {e}"))
    }

    async fn read_text(&mut self) -> Result<Option<String>, String> {
        let mut assembled = Vec::new();
        loop {
            let mut h = [0u8; 2];
            if let Err(e) = self.stream.read_exact(&mut h).await {
                if e.kind() == std::io::ErrorKind::UnexpectedEof {
                    return Ok(None);
                }
                return Err(format!("ws read header: {e}"));
            }
            let fin = (h[0] & 0x80) != 0;
            let opcode = h[0] & 0x0f;
            let masked = (h[1] & 0x80) != 0;
            let mut len = (h[1] & 0x7f) as u64;
            if len == 126 {
                let mut ext = [0u8; 2];
                self.stream
                    .read_exact(&mut ext)
                    .await
                    .map_err(|e| format!("ws len16: {e}"))?;
                len = u16::from_be_bytes(ext) as u64;
            } else if len == 127 {
                let mut ext = [0u8; 8];
                self.stream
                    .read_exact(&mut ext)
                    .await
                    .map_err(|e| format!("ws len64: {e}"))?;
                len = u64::from_be_bytes(ext);
            }
            if len > 4 * 1024 * 1024 {
                return Err("ws frame too large".to_string());
            }

            let mut mask = [0u8; 4];
            if masked {
                self.stream
                    .read_exact(&mut mask)
                    .await
                    .map_err(|e| format!("ws mask: {e}"))?;
            }

            let mut payload = vec![0u8; len as usize];
            if len > 0 {
                self.stream
                    .read_exact(&mut payload)
                    .await
                    .map_err(|e| format!("ws payload: {e}"))?;
                if masked {
                    for (i, b) in payload.iter_mut().enumerate() {
                        *b ^= mask[i % 4];
                    }
                }
            }

            match opcode {
                0x8 => return Ok(None), // Close
                0x9 => {
                    // Ping -> reply with Pong
                    let _ = self.send_frame(0xA, &payload).await;
                }
                0xA => {} // Pong
                0x1 | 0x0 => {
                    assembled.extend_from_slice(&payload);
                    if fin {
                        let s =
                            String::from_utf8(assembled).map_err(|e| format!("ws utf8: {e}"))?;
                        return Ok(Some(s));
                    }
                }
                _ => {}
            }
        }
    }
}

/// Computes OBS WebSocket v5 authentication string:
/// `base64(sha256(base64(sha256(password + salt)) + challenge))`
pub fn compute_obs_v5_auth(password: &str, salt: &str, challenge: &str) -> String {
    let mut step1_in = Vec::with_capacity(password.len() + salt.len());
    step1_in.extend_from_slice(password.as_bytes());
    step1_in.extend_from_slice(salt.as_bytes());
    let secret = base64_encode(&sha256(&step1_in));

    let mut step2_in = Vec::with_capacity(secret.len() + challenge.len());
    step2_in.extend_from_slice(secret.as_bytes());
    step2_in.extend_from_slice(challenge.as_bytes());
    base64_encode(&sha256(&step2_in))
}

fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn obs_v5_auth_matches_spec_vector() {
        // Official obs-websocket v5 protocol specification example
        let auth = compute_obs_v5_auth(
            "supersecretpassword",
            "lM1GncleQOaCu9lT1yeUZhFYnqhsLLP1G5lAGo3ixaI=",
            "+IxH4CnCiqpX1rM9scsNynZzbOe4KhDeYcTNS3PDaeY=",
        );
        assert_eq!(auth, "1Ct943GAT+6YQUUX47Ia/ncufilbe6+oD6lY+5kaCu4=");
    }
}
