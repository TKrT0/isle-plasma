mod clipboard_wl;
mod icons;
mod renderer;
#[cfg(test)]
mod snapshot_tests;
mod surface;
mod wayland;
mod windows;

use isle_core::{Config, ResolvedTheme};
use tracing::info;
use tracing_subscriber::EnvFilter;

fn main() {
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
