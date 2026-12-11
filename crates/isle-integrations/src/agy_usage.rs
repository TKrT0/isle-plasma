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
/// Claude and ChatGPT are asked at most this often (on opening the page or a refresh).
const CLOUD_EVERY: Duration = Duration::from_secs(5 * 60);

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
    let mut cloud_asked: Option<Instant> = None;

    while let Ok(mut force) = rx.recv() {
        // Coalesce burst requests
        while let Ok(more) = rx.try_recv() {
            force |= more;
        }

        if force
            && let Some(prev) = last_attempt
            && prev.elapsed() < Duration::from_secs(MANUAL_COOLDOWN_SECS)
        {
            let mut done = current.clone();
            done.loading = false;
            sink(SystemEvent::AgyUsageUpdated(done));
            continue;
        }

        let now_epoch = Local::now().timestamp();
        let age_secs = (now_epoch - current.updated_epoch_secs).max(0);
        let has_agy = current.pools.iter().any(|p| p.id.starts_with("agy-"));
        let wait_secs = if last_failed {
            ERROR_RETRY_SECS
        } else {
            AUTO_REFRESH_SECS
        };
        let agy_due = force
            || ((!has_agy || age_secs >= wait_secs)
                && !(last_failed
                    && last_attempt.is_some_and(|prev| {
                        prev.elapsed() < Duration::from_secs(ERROR_RETRY_SECS as u64)
                    })));
        let cloud_due = force || cloud_asked.is_none_or(|at| at.elapsed() >= CLOUD_EVERY);
        if !agy_due && !cloud_due {
            continue;
        }

        // Notify UI that a background refresh is underway (keep cached pools visible)
        let mut loading_state = current.clone();
        loading_state.loading = true;
        loading_state.note = None;
        sink(SystemEvent::AgyUsageUpdated(loading_state));
        last_attempt = Some(Instant::now());
        let mut notes: Vec<String> = Vec::new();

        if cloud_due {
            cloud_asked = Some(Instant::now());
            for (id, read) in [
                (
                    "claude",
                    read_claude as fn() -> Result<Option<UsagePool>, String>,
                ),
                ("codex", read_codex),
            ] {
                match read() {
                    Ok(Some(pool)) => replace_pools(&mut current.pools, id, vec![pool]),
                    // Not signed in: no card at all.
                    Ok(None) => replace_pools(&mut current.pools, id, Vec::new()),
                    // Failed: the last numbers stand, with a note.
                    Err(note) => notes.push(note),
                }
            }
        }

        if agy_due {
            match find_agy_binary() {
                // Without agy its cards are simply absent; Claude/Codex may still show.
                None => replace_pools(&mut current.pools, "agy-", Vec::new()),
                Some(agy_bin) => {
                    debug!(bin = %agy_bin.display(), "querying agy --print /usage");
                    match fetch_agy_usage(&agy_bin) {
                        Ok(pools) => {
                            replace_pools(&mut current.pools, "agy-", pools);
                            current.updated_epoch_secs = Local::now().timestamp();
                            last_failed = false;
                        }
                        Err(err_msg) => {
                            warn!("agy usage check failed: {err_msg}");
                            last_failed = true;
                            notes.push(err_msg);
                        }
                    }
                }
            }
        }

        current.loading = false;
        current.note = notes.into_iter().next();
        if current.pools.is_empty() && current.note.is_none() {
            current.note =
                Some("Inicia sesión en Claude Code, Codex o Antigravity para ver tu uso".into());
        }
        current.updated_label = Local::now().format("%H:%M").to_string();
        save_cache(&current);
        sink(SystemEvent::AgyUsageUpdated(current.clone()));
    }
}

/// Puts `fresh` in place of the pools whose id starts with `prefix`, keeping the page's order:
/// Claude, Codex, then Antigravity's.
fn replace_pools(pools: &mut Vec<UsagePool>, prefix: &str, fresh: Vec<UsagePool>) {
    pools.retain(|p| !p.id.starts_with(prefix));
    pools.extend(fresh);
    let rank = |p: &UsagePool| match p.id.as_str() {
        "claude" => 0,
        "codex" => 1,
        _ => 2,
    };
    pools.sort_by_key(rank);
}

/// Claude's limits with Claude Code's sign-in (read, never refreshed: that is Claude Code's to
/// do). `Ok(None)` when Claude Code isn't signed in.
fn read_claude() -> Result<Option<UsagePool>, String> {
    let dir = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|h| h.join(".claude")));
    let Some(text) = dir.and_then(|d| fs::read_to_string(d.join(".credentials.json")).ok()) else {
        return Ok(None);
    };
    let sign_in: Value = serde_json::from_str(&text).map_err(|_| "Sesión de Claude ilegible")?;
    let oauth = &sign_in["claudeAiOauth"];
    let Some(token) = oauth["accessToken"].as_str() else {
        return Ok(None);
    };
    if oauth["expiresAt"]
        .as_i64()
        .is_some_and(|ms| ms <= Local::now().timestamp_millis())
    {
        return Err("Abre Claude Code para renovar su sesión".into());
    }
    let response = http_json(
        "https://api.anthropic.com/api/oauth/usage",
        &[
            format!("Authorization: Bearer {token}"),
            "anthropic-beta: oauth-2025-04-20".into(),
        ],
    )
    .map_err(|e| e.note("Claude"))?;
    Ok(Some(UsagePool {
        id: "claude".into(),
        name: "Claude".into(),
        plan: title_case(oauth["subscriptionType"].as_str().unwrap_or("Claude")),
        windows: claude_windows(&response),
    }))
}

/// The limits Claude reports for this plan, in its order (same page Claude Code's `/usage` reads).
fn claude_windows(response: &Value) -> Vec<UsageWindow> {
    if let Some(limits) = response["limits"].as_array() {
        return limits
            .iter()
            .filter_map(|limit| {
                let label = match limit["group"].as_str().or(limit["kind"].as_str())? {
                    "session" => "Sesión (5 h)".to_owned(),
                    "weekly" | "weekly_all" | "weekly_scoped" => "Semanal".to_owned(),
                    other => title_case(other),
                };
                let model = limit["scope"]["model"]["display_name"]
                    .as_str()
                    .filter(|m| !m.is_empty());
                Some(UsageWindow {
                    label: model.map_or(label.clone(), |m| format!("{label} · {m}")),
                    used_percent: limit["percent"].as_f64()?.clamp(0.0, 100.0) as f32,
                    reset_time_rfc3339: limit["resets_at"].as_str().map(ToString::to_string),
                })
            })
            .collect();
    }
    // The older shape: one object per window.
    [
        ("five_hour", "Sesión (5 h)"),
        ("seven_day", "Semanal"),
        ("seven_day_opus", "Semanal · Opus"),
    ]
    .iter()
    .filter_map(|(key, label)| {
        let window = response.get(*key).filter(|w| !w.is_null())?;
        Some(UsageWindow {
            label: (*label).into(),
            used_percent: window["utilization"].as_f64()?.clamp(0.0, 100.0) as f32,
            reset_time_rfc3339: window["resets_at"].as_str().map(ToString::to_string),
        })
    })
    .collect()
}

/// ChatGPT's limits with Codex's sign-in, as Codex's `/status` reads them. `Ok(None)` without Codex.
fn read_codex() -> Result<Option<UsagePool>, String> {
    let home = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|h| h.join(".codex")));
    let Some(text) = home.and_then(|d| fs::read_to_string(d.join("auth.json")).ok()) else {
        return Ok(None);
    };
    let sign_in: Value = serde_json::from_str(&text).map_err(|_| "Sesión de Codex ilegible")?;
    let Some(token) = sign_in["tokens"]["access_token"].as_str() else {
        return Ok(None);
    };
    let mut headers = vec![format!("Authorization: Bearer {token}")];
    if let Some(account) = sign_in["tokens"]["account_id"].as_str() {
        headers.push(format!("ChatGPT-Account-Id: {account}"));
    }
    let response = http_json("https://chatgpt.com/backend-api/wham/usage", &headers)
        .map_err(|e| e.note("ChatGPT"))?;
    Ok(Some(codex_pool(&response)))
}

fn codex_pool(response: &Value) -> UsagePool {
    let limits = &response["rate_limit"];
    let windows = ["primary_window", "secondary_window"]
        .iter()
        .filter_map(|key| {
            let window = limits.get(*key).filter(|w| !w.is_null())?;
            Some(UsageWindow {
                label: window_label(window["limit_window_seconds"].as_i64().unwrap_or(0) / 60),
                used_percent: window["used_percent"].as_f64()?.clamp(0.0, 100.0) as f32,
                reset_time_rfc3339: window["reset_at"]
                    .as_i64()
                    .and_then(|s| chrono::DateTime::from_timestamp(s, 0))
                    .map(|t| t.to_rfc3339()),
            })
        })
        .collect();
    UsagePool {
        id: "codex".into(),
        name: "ChatGPT".into(),
        plan: title_case(response["plan_type"].as_str().unwrap_or("Codex")),
        windows,
    }
}

/// A window of `minutes` as the page says it.
fn window_label(minutes: i64) -> String {
    match minutes {
        300 => "Sesión (5 h)".to_owned(),
        10080 => "Semanal".to_owned(),
        m if m > 0 && m % 1440 == 0 => format!("{} días", m / 1440),
        m if m > 0 => format!("{} h", (m + 30) / 60),
        _ => "Límite".to_owned(),
    }
}

fn title_case(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

enum HttpError {
    SignIn,
    Offline,
    Busy,
}

impl HttpError {
    fn note(self, who: &str) -> String {
        match self {
            HttpError::SignIn => format!("Vuelve a iniciar sesión en {who}"),
            HttpError::Offline => "Sin conexión; mostrando los últimos datos".into(),
            HttpError::Busy => format!("{who} no respondió; mostrando los últimos datos"),
        }
    }
}

/// GET `url` as JSON with `curl` (already on every desktop; no HTTP stack in isle). The headers
/// go through curl's stdin config, never its arguments, so the token isn't visible in `ps`.
fn http_json(url: &str, headers: &[String]) -> Result<Value, HttpError> {
    use std::io::Write;
    let mut config = format!("url = \"{url}\"\nheader = \"User-Agent: isle\"\n");
    for h in headers {
        config.push_str(&format!("header = \"{h}\"\n"));
    }
    let mut child = Command::new("curl")
        .args(["-sS", "--max-time", "10", "-w", "\n%{http_code}", "-K", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| HttpError::Offline)?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(config.as_bytes());
    }
    let out = child.wait_with_output().map_err(|_| HttpError::Offline)?;
    let text = String::from_utf8_lossy(&out.stdout);
    let (body, code) = text.rsplit_once('\n').unwrap_or(("", &text));
    match code.trim().parse::<u16>().unwrap_or(0) {
        0 => Err(HttpError::Offline),
        401 | 403 => Err(HttpError::SignIn),
        200..=299 => serde_json::from_str(body).map_err(|_| HttpError::Busy),
        _ => Err(HttpError::Busy),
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

    #[test]
    fn reads_claude_and_chatgpt_limits() {
        let team = serde_json::json!({"limits": [
            {"group": "session", "percent": 21, "resets_at": "2026-10-21T16:10:00+00:00"},
            {"group": "weekly", "percent": 0, "scope": {"model": {"display_name": "Opus"}}}]});
        let w = claude_windows(&team);
        assert_eq!(
            (w[0].label.as_str(), w[0].used_percent),
            ("Sesión (5 h)", 21.0)
        );
        assert_eq!(w[1].label, "Semanal · Opus");
        let older = serde_json::json!({"five_hour": {"utilization": 4.0}, "seven_day": {"utilization": 31.5},
            "seven_day_opus": null});
        assert_eq!(claude_windows(&older).len(), 2);

        let codex = codex_pool(&serde_json::json!({"plan_type": "plus", "rate_limit": {
            "primary_window": {"used_percent": 50.0, "limit_window_seconds": 18000, "reset_at": 1793084579},
            "secondary_window": {"used_percent": 20.0, "limit_window_seconds": 604800}}}));
        assert_eq!(codex.plan, "Plus");
        assert_eq!(codex.windows[0].label, "Sesión (5 h)");
        assert_eq!(codex.windows[1].label, "Semanal");
        assert!(codex.windows[0].reset_time_rfc3339.is_some());
    }

    #[test]
    fn pools_keep_claude_codex_agy_order() {
        let pool = |id: &str| UsagePool {
            id: id.into(),
            name: id.into(),
            plan: String::new(),
            windows: vec![],
        };
        let mut pools = vec![pool("agy-gemini")];
        replace_pools(&mut pools, "codex", vec![pool("codex")]);
        replace_pools(&mut pools, "claude", vec![pool("claude")]);
        let ids: Vec<_> = pools.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["claude", "codex", "agy-gemini"]);
        replace_pools(&mut pools, "codex", vec![]);
        assert_eq!(pools.len(), 2);
    }
}
