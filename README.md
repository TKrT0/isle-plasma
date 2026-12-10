# Isle Plasma (`isle-plasma`)

Isla dinámica tipo *notch* / píldora flotante nativa para **KDE Plasma 6 (Wayland)** escrita en **Rust puro**, inspirada visualmente en [`zickrian/isle`](https://github.com/zickrian/isle) (proyecto original para GNOME / Windows) y armonizada con [**Punchi Dock**](https://github.com/TKrT0/punchi-dock-quickshell-custom).

> **Estado:** Fases 0–6 implementadas y verificadas en KDE Plasma 6.8 (KWin Wayland). Autoarranque vía `systemd --user` y consumo en reposo ~14 MB PSS.

---

## Créditos e Inspiración

El lenguaje visual (*frosted glass* con borde especular, dimensiones `600×216` / `r=32`, resortes `stiffness=155 / damping=18`, tabs de cabecera, alertas *Peek* y vista de uso de IA) está inspirado en el excelente proyecto [`zickrian/isle`](https://github.com/zickrian/isle) (licencia GPL-3.0-or-later). **`isle-plasma`** es una implementación independiente en Rust puro construida específicamente para **KWin Wayland y KDE Plasma 6**, manteniendo este nombre de repositorio propio para evitar cualquier conflicto con el proyecto original.

---

## Características implementadas

- **Nativo KWin Wayland (100% Rust puro):**
  - `smithay-client-toolkit` (SCTK) + `tiny-skia` + `cosmic-text`.
  - `zwlr_layer_shell_v1` con posicionamiento libre (`ignore_panels = true`, `offset_x`, `offset_y`), `wl_surface.set_input_region` dinámico por frame y auto-ocultado en pantalla completa (`org_kde_plasma_window_management`).
  - Blur nativo de KWin 6.8 vía `ext_background_effect_manager_v1` + escala fraccional HiDPI (`wp_fractional_scale_v1` + `wp_viewport`).
- **Estética universal sincronizada con Punchi Dock + hot-reload:**
  - Lee `~/.config/punchi-dock-quickshell.json`, extrae la paleta del wallpaper de Plasma (24 buckets HSL con caché por archivo/mtime) y respeta `~/.config/kdeglobals`.
  - Presets `punchi`, `glass`, `obsidian` y `custom` editables en vivo en `~/.config/isle/config.toml`.
- **OSD del sistema y animaciones suaves:**
  - Volumen, brillo (PowerDevil), batería/carga (UPower) y micrófono (PipeWire + filtro de `*.monitor`).
  - Interceptación de `org.kde.osdService` mediante D-Bus `BecomeMonitor` para mostrar feedback incluso al **0 % y 100 %**.
  - Orbes con animación de respiración suave (*breathing pulse*) para carga conectada, micrófono activo y grabación en curso.
- **Grabación de pantalla unificada (OBS + `gpu-screen-recorder`):**
  - Cliente nativo **OBS WebSocket v5** (sin dependencias externas, autenticación SHA-256): detecta grabación, pausa, transmisión, Replay Buffer y silencio de micrófono dentro de OBS.
  - Lanzador integrado para **`gpu-screen-recorder`** (y fallback `spectacle`) cuando OBS no está abierto.
  - Cápsula compacta *Recording* con pulso rojo, icono de micrófono (activo/silenciado), cronómetro `MM:SS` y botones directos de **Pausa** y **Stop**.
- **Productividad e IA:**
  - **Usage (Antigravity / `agy`)**: consulta `agy --print /usage` bajo demanda (0 consumo de cuota, caché de 30 min) con barras de sesión 5h y semanal por pool (`Gemini`, `Claude & GPT`).
  - **Shelf (Portapapeles)**: captura nativa Wayland (`ext-data-control-v1`) para imágenes PNG/JPEG/WEBP, archivos y texto, ignorando gestores de contraseñas + semilla inicial desde Klipper.
  - **Timer (Pomodoro)** con anillo circular y steppers `Work`/`Break`.
  - **Reminders** con entrada inline y persistencia SQLite (`~/.local/share/isle/state.db`).
  - **Calendar** navegable con soporte opcional de archivos `.ics` locales (`~/.local/share/isle/*.ics`).
  - **Notifications** en Modo Monitor (`org.freedesktop.Notifications::Notify`).

---

## Instalación rápida (Arch / CachyOS / KDE Plasma 6)

```bash
git clone https://github.com/TKrT0/isle-plasma.git
cd isle-plasma
./packaging/install.sh
systemctl --user enable --now isle.service
```

Opcional (recomendado para grabación rápida sin abrir OBS):
```bash
sudo pacman -S gpu-screen-recorder
```

Opcional (ocultar el OSD duplicado de Plasma manteniendo los eventos hacia `isle`):
```bash
kwriteconfig6 --file plasmarc --group OSD --key Enabled false
```

---

## Documentación del proyecto

| Documento | Contenido |
| :--- | :--- |
| [`ARCHITECTURE.md`](./ARCHITECTURE.md) | Arquitectura 100% Rust, capas Wayland/UI, sistema visual y estructura del workspace. |
| [`KDE_INTEGRATION.md`](./KDE_INTEGRATION.md) | Integración con KDE Plasma 6 (PipeWire, PowerDevil, `BecomeMonitor`, Klipper, blur KWin). |
| [`ROADMAP.md`](./ROADMAP.md) | Fases 0–4 completadas y decisiones base. |
| [`PLAN_V2.md`](./PLAN_V2.md) | Plan maestro v2 (Fases 5–8: Mic/Agy, Grabación, Notificaciones v2, Panel de Control y Mini-Pill de Actividades/Escritorios). |

## Licencia

Distribuido bajo licencia **GPL-3.0-or-later**.
