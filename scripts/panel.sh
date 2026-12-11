#!/usr/bin/env bash
# Safety net for retiring the Plasma top panel (Phase 8.0).
#
#   scripts/panel.sh backup    # save the panel layout
#   scripts/panel.sh hide      # backup, then remove the top panel(s)
#   scripts/panel.sh restore   # put back the latest saved layout
#   scripts/panel.sh list      # show saved backups
#
# Backups live in ~/.local/share/isle/panel-backup/<timestamp>/.
set -euo pipefail

CONFIG_DIR="${XDG_CONFIG_HOME:-$HOME/.config}"
BACKUP_ROOT="${XDG_DATA_HOME:-$HOME/.local/share}/isle/panel-backup"
FILES=(plasma-org.kde.plasma.desktop-appletsrc plasmashellrc)
SHELL_UNIT=plasma-plasmashell.service

qdbus_bin() {
    for q in qdbus6 qdbus-qt6 qdbus; do
        command -v "$q" >/dev/null 2>&1 && { echo "$q"; return; }
    done
    echo "qdbus6 not found" >&2
    exit 1
}

backup() {
    local dest
    dest="$BACKUP_ROOT/$(date +%Y%m%d-%H%M%S)"
    mkdir -p "$dest"
    for f in "${FILES[@]}"; do
        [[ -f "$CONFIG_DIR/$f" ]] && cp -p "$CONFIG_DIR/$f" "$dest/"
    done
    echo "$dest"
}

latest_backup() {
    ls -1d "$BACKUP_ROOT"/*/ 2>/dev/null | sort | tail -n 1
}

stop_shell() {
    if systemctl --user is-active --quiet "$SHELL_UNIT"; then
        systemctl --user stop "$SHELL_UNIT"
    else
        kquitapp6 plasmashell >/dev/null 2>&1 || true
    fi
    for _ in $(seq 50); do pgrep -x plasmashell >/dev/null || return 0; sleep 0.1; done
    echo "plasmashell did not stop" >&2
    exit 1
}

start_shell() {
    if systemctl --user cat "$SHELL_UNIT" >/dev/null 2>&1; then
        systemctl --user start "$SHELL_UNIT"
    else
        setsid -f plasmashell >/dev/null 2>&1 </dev/null
    fi
}

case "${1:-}" in
    backup)
        echo "Saved panel layout to $(backup)"
        ;;
    hide)
        dest="$(backup)"
        echo "Saved panel layout to $dest"
        "$(qdbus_bin)" org.kde.plasmashell /PlasmaShell org.kde.PlasmaShell.evaluateScript \
            'panels().forEach(function (p) { if (p.location == "top") p.remove(); });'
        echo "Top panel removed. Undo with: $0 restore"
        ;;
    restore)
        src="$(latest_backup)"
        if [[ -z "$src" ]]; then
            echo "No backup in $BACKUP_ROOT" >&2
            exit 1
        fi
        # plasmashell rewrites its layout on exit, so stop it before copying.
        stop_shell
        for f in "${FILES[@]}"; do
            [[ -f "$src/$f" ]] && cp -p "$src/$f" "$CONFIG_DIR/$f"
        done
        start_shell
        echo "Restored panel layout from $src"
        ;;
    list)
        ls -1 "$BACKUP_ROOT" 2>/dev/null || echo "No backups yet"
        ;;
    *)
        sed -n '2,9p' "$0"
        exit 2
        ;;
esac
