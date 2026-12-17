mod agents;
mod clipboard_wl;
mod icons;
mod ipc;
mod renderer;
mod shell;
#[cfg(test)]
mod snapshot_tests;
mod surface;
mod tray_icons;
mod wayland;
mod windows;

use isle_core::{Config, ResolvedTheme};
use tracing::info;
use tracing_subscriber::EnvFilter;

fn main() {
    // `isle notify ...` is a one-shot client: send to the running isle and exit.
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("help" | "--help" | "-h") => {
            // Not `print!`, which panics when piped into `head`.
            let _ = std::io::Write::write_all(
                &mut std::io::stdout(),
                include_bytes!("../../../docs/GUIA.md"),
            );
            return;
        }
        Some("agent-hook") => {
            agents::run_hook(args.get(1).map_or("", String::as_str));
            return;
        }
        Some("hooks") => {
            if let Err(msg) = agents::run_hooks_command(&args[1..]) {
                eprintln!("{msg}");
                std::process::exit(1);
            }
            return;
        }
        Some("shell") => {
            if let Err(msg) = shell::run_shell_command(&args[1..]) {
                eprintln!("{msg}");
                std::process::exit(1);
            }
            return;
        }
        Some("shell-opened") => return shell::shell_opened(&args[1..]),
        Some("command-done") => return shell::command_done(&args[1..]),
        _ => {}
    }
    let request = match args.first().map(String::as_str) {
        Some("notify") => Some(ipc::parse_notify_args(&args[1..])),
        Some("open") => Some(ipc::parse_open_args(&args[1..])),
        Some("scan") => Some(Ok(ipc::NotifyRequest {
            open: Some("scan".into()),
            ..Default::default()
        })),
        Some("add") => Some(Ok(ipc::NotifyRequest {
            add: Some(args[1..].join(" ")),
            ..Default::default()
        })),
        // A typo must not start a second island.
        Some(other) => Some(Err(format!(
            "«{other}» no es un comando de isle; `isle help` los muestra todos"
        ))),
        None => None,
    };
    if let Some(request) = request {
        let code = match request.and_then(|req| ipc::send(&req)) {
            Ok(()) => 0,
            Err(msg) => {
                eprintln!("{msg}");
                1
            }
        };
        std::process::exit(code);
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let config = Config::load_or_create();
    let theme = ResolvedTheme::resolve(&config);

    info!(
        preset = ?theme.preset,
        blur = theme.blur_enabled,
        opacity = theme.opacity,
        edge_margin = theme.edge_margin,
        font = %theme.font_family,
        "starting isle"
    );

    if let Err(err) = wayland::run(config, theme) {
        eprintln!("isle error: {err}");
        std::process::exit(1);
    }
}
