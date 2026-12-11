use crate::events::{EventSink, SystemEvent};
use chrono::Local;
use isle_core::{AgyUsageState, UsagePool, UsageWindow};
use serde_json::Value;
use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};
use tracing::{debug, warn};

const AUTO_REFRESH_SECS: i64 = 30 * 60; // 30 minutes (exact zickrian/isle cadence)
const ERROR_RETRY_SECS: i64 = 120;
const MANUAL_COOLDOWN_SECS: u64 = 8;
const AGY_TIMEOUT: Duration = Duration::from_secs(25);

#[derive(Clone)]
pub struct AgyUsageController {
    tx: Sender<bool>,
}

impl AgyUsageController {
    /// Requests a background quota check.
    /// When `force == false`, respects the 30-minute cache; when `force == true`, refreshes immediately.
    pub fn request_refresh(&self, force: bool) {
        let _ = self.tx.send(force);
    }
}

pub fn spawn_agy_usage_monitor(sink: EventSink) -> AgyUsageController {
    let (tx, rx) = mpsc::channel::<bool>();
    thread::Builder::new()
        .name("isle-agy-usage".to_string())
        .spawn(move || run_loop(sink, rx))
        .expect("failed to spawn isle-agy-usage thread");
    AgyUsageController { tx }
}

fn cache_path() -> Option<PathBuf> {
    dirs::cache_dir().map(|d| d.join("isle").join("agy-usage.json"))
}

fn load_cache() -> AgyUsageState {
    let Some(path) = cache_path() else {
        return AgyUsageState::default();
    };
    let Ok(raw) = fs::read_to_string(path) else {
        return AgyUsageState::default();
    };
    let mut state: AgyUsageState = serde_json::from_str(&raw).unwrap_or_default();
    state.loading = false;
    state
}

fn save_cache(state: &AgyUsageState) {
    let Some(path) = cache_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut to_save = state.clone();
    to_save.loading = false;
    if let Ok(json) = serde_json::to_string_pretty(&to_save) {
        let _ = fs::write(path, json);
    }
}

fn find_agy_binary() -> Option<PathBuf> {
    if let Some(home) = dirs::home_dir() {
        for rel in [".local/bin/agy", ".gemini/antigravity-cli/bin/agy"] {
            let candidate = home.join(rel);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join("agy");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn run_loop(sink: EventSink, rx: Receiver<bool>) {
    let mut current = load_cache();
    if !current.pools.is_empty() {
        sink(SystemEvent::AgyUsageUpdated(current.clone()));
    }

    let mut last_attempt: Option<Instant> = None;
    let mut last_failed = false;

    while let Ok(mut force) = rx.recv() {
        // Coalesce burst requests
        while let Ok(more) = rx.try_recv() {
            force |= more;
        }

        let now_epoch = Local::now().timestamp();
        let age_secs = (now_epoch - current.updated_epoch_secs).max(0);

        if force {
            if let Some(prev) = last_attempt
                && prev.elapsed() < Duration::from_secs(MANUAL_COOLDOWN_SECS)
            {
                let mut done = current.clone();
                done.loading = false;
                sink(SystemEvent::AgyUsageUpdated(done));
                continue;
            }
        } else {
            let wait_secs = if last_failed {
                ERROR_RETRY_SECS
            } else {
                AUTO_REFRESH_SECS
            };
            if !current.pools.is_empty() && age_secs < wait_secs {
                continue;
            }
            if last_failed
                && let Some(prev) = last_attempt
                && prev.elapsed() < Duration::from_secs(ERROR_RETRY_SECS as u64)
            {
                continue;
            }
        }

        let Some(agy_bin) = find_agy_binary() else {
            current.loading = false;
            current.note = Some("Instala Antigravity (agy) para ver tu cuota".to_string());
            sink(SystemEvent::AgyUsageUpdated(current.clone()));
            last_attempt = Some(Instant::now());
            last_failed = true;
            continue;
        };

        // Notify UI that a background refresh is underway (keep cached pools visible)
        let mut loading_state = current.clone();
        loading_state.loading = true;
        loading_state.note = None;
        sink(SystemEvent::AgyUsageUpdated(loading_state));

        last_attempt = Some(Instant::now());
        debug!(bin = %agy_bin.display(), "querying agy --print /usage");

        match fetch_agy_usage(&agy_bin) {
            Ok(pools) => {
                let now = Local::now();
                current = AgyUsageState {
                    pools,
                    updated_label: now.format("%H:%M").to_string(),
                    updated_epoch_secs: now.timestamp(),
                    loading: false,
                    note: None,
                };
                last_failed = false;
                save_cache(&current);
                debug!(
                    pools = current.pools.len(),
                    "updated Antigravity usage pools"
                );
                sink(SystemEvent::AgyUsageUpdated(current.clone()));
            }
            Err(err_msg) => {
                warn!("agy usage check failed: {err_msg}");
                last_failed = true;
                current.loading = false;
                current.note = Some(err_msg);
                sink(SystemEvent::AgyUsageUpdated(current.clone()));
            }
        }
    }
}

fn fetch_agy_usage(agy_bin: &PathBuf) -> Result<Vec<UsagePool>, String> {
    let mut child = Command::new(agy_bin)
        .args([
            "--print",
            "/usage",
            "--output-format",
            "json",
            "--log-file",
            "/dev/null",
        ])
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("No se pudo ejecutar agy ({e})"))?;

    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();

    let out_handle = thread::spawn(move || {
        let mut buf = String::new();
        if let Some(ref mut out) = stdout_pipe {
            let _ = out.read_to_string(&mut buf);
        }
        buf
    });
    let err_handle = thread::spawn(move || {
        let mut buf = String::new();
        if let Some(ref mut err) = stderr_pipe {
            let _ = err.read_to_string(&mut buf);
        }
        buf
    });

    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if start.elapsed() >= AGY_TIMEOUT {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("Antigravity tardó demasiado en responder".to_string());
                }
                thread::sleep(Duration::from_millis(60));
            }
            Err(e) => return Err(format!("Error esperando a agy: {e}")),
        }
    };

    let stdout = out_handle.join().unwrap_or_default();
    let stderr = err_handle.join().unwrap_or_default();

    if !status.success() {
        let low = stderr.to_ascii_lowercase();
        if low.contains("auth") || low.contains("login") || low.contains("sign in") {
            return Err("Inicia sesión en agy desde la terminal".to_string());
        }
        if low.contains("dial") || low.contains("network") || low.contains("lookup") {
            return Err("Sin conexión; intenta de nuevo en unos minutos".to_string());
        }
        return Err("Antigravity no respondió; intenta más tarde".to_string());
    }

    parse_agy_usage_json(&stdout)
}

/// Parses `agy --print /usage --output-format json` into clean UI pools matching `zickrian/isle`.
pub fn parse_agy_usage_json(raw: &str) -> Result<Vec<UsagePool>, String> {
    let val: Value = serde_json::from_str(raw.trim())
        .map_err(|_| "Respuesta JSON inválida de agy".to_string())?;
    let groups = val["command"]["data"]["groups"]
        .as_array()
        .ok_or_else(|| "Antigravity no devolvió límites de cuota".to_string())?;

    let mut pools: Vec<UsagePool> = Vec::new();
    for group in groups {
        let Some(buckets) = group["buckets"].as_array() else {
            continue;
        };
        let raw_name = group["name"].as_str().unwrap_or("Antigravity");
        let (id, display_name) = classify_pool(raw_name, buckets);

        let mut windows: Vec<UsageWindow> = buckets
            .iter()
            .filter_map(|bucket| {
                let remaining = bucket["remaining_fraction"].as_f64()?;
                if !(0.0..=1.0).contains(&remaining) {
                    return None;
                }
                let label = match bucket["window"].as_str().unwrap_or_default() {
                    "5h" => "Sesión (5 h)".to_string(),
                    "weekly" => "Semanal".to_string(),
                    "daily" => "Diario".to_string(),
                    other if !other.is_empty() => other.to_string(),
                    _ => "Límite".to_string(),
                };
                let reset_time_rfc3339 = bucket["reset_time"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .map(ToString::to_string);
                Some(UsageWindow {
                    label,
                    used_percent: ((1.0 - remaining) * 100.0).clamp(0.0, 100.0) as f32,
                    reset_time_rfc3339,
                })
            })
            .collect();

        if windows.is_empty() {
            continue;
        }
        // Always place the 5-hour session window above the weekly window (zickrian/isle layout).
        windows.sort_by_key(|w| !w.label.contains("5 h"));

        pools.push(UsagePool {
            id,
            name: display_name,
            plan: "Antigravity".to_string(),
            windows,
        });
    }

    if pools.is_empty() {
        return Err("No se encontraron pools de cuota en agy".to_string());
    }
    Ok(pools)
}

fn classify_pool(raw_name: &str, buckets: &[Value]) -> (String, String) {
    let lower = raw_name.to_ascii_lowercase();
    let starts = |prefix: &str| {
        buckets
            .iter()
            .filter_map(|b| b["id"].as_str())
            .any(|id| id.starts_with(prefix))
    };
    if lower.contains("argon") || starts("gemini-argon") {
        ("agy-argon".to_string(), "Argon".to_string())
    } else if lower.contains("claude") || lower.contains("gpt") || starts("3p-") {
        ("agy-claude-gpt".to_string(), "Claude & GPT".to_string())
    } else if lower.contains("gemini") || starts("gemini-") {
        ("agy-gemini".to_string(), "Gemini".to_string())
    } else {
        (
            format!("agy-{}", lower.replace(' ', "-")),
            raw_name.to_string(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_real_agy_usage_payload() {
        let sample = r#"{
            "status": "SUCCESS",
            "command": {
                "name": "usage",
                "data": {
                    "groups": [
                        {
                            "name": "Gemini Models",
                            "buckets": [
                                {"id": "gemini-weekly", "window": "weekly", "remaining_fraction": 0.234, "reset_time": "2026-12-14T22:50:20Z"},
                                {"id": "gemini-5h", "window": "5h", "remaining_fraction": 0.386, "reset_time": "2026-12-10T19:31:10Z"}
                            ]
                        },
                        {
                            "name": "Claude and GPT models",
                            "buckets": [
                                {"id": "3p-weekly", "window": "weekly", "remaining_fraction": 1.0},
                                {"id": "3p-5h", "window": "5h", "remaining_fraction": 1.0}
                            ]
                        }
                    ]
                }
            }
        }"#;

        let pools = parse_agy_usage_json(sample).expect("should parse agy usage");
        assert_eq!(pools.len(), 2);
        assert_eq!(pools[0].name, "Gemini");
        assert_eq!(pools[0].windows.len(), 2);
        assert_eq!(pools[0].windows[0].label, "Sesión (5 h)");
        assert!((pools[0].windows[0].used_percent - 61.4).abs() < 0.2);
        assert_eq!(pools[0].windows[1].label, "Semanal");
        assert!((pools[0].windows[1].used_percent - 76.6).abs() < 0.2);
        assert_eq!(pools[1].name, "Claude & GPT");
        assert_eq!(pools[1].windows[0].used_percent, 0.0);
    }
}
