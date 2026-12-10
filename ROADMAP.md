# Roadmap y Decisiones Cerradas

Plan de ejecución por fases para llevar **`isle`** desde el scaffolding hasta una isla dinámica nativa en KDE Plasma 6 (Wayland), armonizada con **Punchi Dock**.

---

## Decisiones cerradas

1. **Nombre y ubicación:** Proyecto y binario **`isle`**, Cargo workspace en `/mnt/Trabajos/Documentos/isle`.
2. **Stack UI (100% Rust puro):** **`smithay-client-toolkit` (SCTK) + `tiny-skia` + `cosmic-text`** (`wl_shm` + `wp_fractional_scale_v1` + `wp_viewport`), logrando mínimo consumo en reposo, control total de animaciones *spring*, `set_input_region` exacto y blur nativo de KWin.
3. **Protocolo de blur verificado en KWin 6.8:** **`ext_background_effect_manager_v1`** (anunciado nativamente por KWin 6.8), con región redondeada por scanlines (`wl_region`) sincronizada con el radio de la cápsula.
4. **Estética universal (combinada con Punchi Dock + editable):**
   - Preset por defecto `"punchi"`: lee `~/.config/punchi-dock-quickshell.json`, extrae la paleta del wallpaper de Plasma (mismo algoritmo HSL de 24 buckets de `WallpaperPalette`) y toma fallbacks/fuente de `~/.config/kdeglobals`.
   - Vidrio esmerilado sobrio (*frosted glass*): opacidad baja configurable (`0.15`–`0.22`), blur KWin, borde hairline `1px rgba(255,255,255,0.14)`, separadores `1px rgba(255,255,255,0.16)`, sombra flotante suave `rgba(0,0,0,0.24)` y curvas de movimiento `PunchiMotion` + física *spring*.
   - Totalmente editable en `~/.config/isle/config.toml` (presets `punchi`, `glass`, `obsidian`, `custom`, overrides de color, opacidad, radio, margen, fuente y modo en reposo `pill` / `autohide`).
5. **Integraciones KDE:**
   - **Notificaciones:** Modo Monitor (`org.freedesktop.DBus.Monitoring.BecomeMonitor`), convive con Plasma sin romper su bandeja/historial.
   - **Portapapeles:** Sincronizado con **Klipper** vía D-Bus (`org.kde.klipper`).
   - **Multimedia / Letras:** De momento se mantienen en **Punchi Dock**; la arquitectura modular deja los slots listos para evaluarlo más adelante.

---

## Fases de desarrollo

### Fase 0 — Scaffolding y Tema Universal ✅
- Cargo workspace (`crates/isle-core`, `crates/isle-integrations`, `crates/isle-app`).
- Configuración `~/.config/isle/config.toml` con hot-reload seguro (`notify` filtrado solo a escrituras + debounce) y resolución de tema universal (Punchi JSON + Plasma Wallpaper Palette + `kdeglobals` + overrides TOML).
- Máquina de estados (`Idle` ↔ `Compact` ↔ `Transient` ↔ `Expanded`), motor *spring* y logging `tracing`.
- Unidad `systemd --user` (`packaging/isle.service`), `packaging/install.sh` y `packaging/PKGBUILD`.

### Fase 1 — MVP Visual de la Isla (Wayland + KWin) ✅
- Ventana `zwlr_layer_shell_v1` con `[position]` configurable (`anchor`, `ignore_panels`, `offset_x`, `offset_y`), `Layer::Overlay`, colapso por `Esc` y clic fuera (`wl_keyboard::leave`).
- Región de input dinámica (`wl_surface.set_input_region`) con clics pasantes fuera de la píldora.
- Blur nativo KWin vía `ext_background_effect_manager_v1` con `wl_region` redondeado.
- Soporte HiDPI / escala fraccional (`wp_fractional_scale_v1` + `wp_viewport`).
- Renderizado 2D con `tiny-skia`, iconos vectoriales (`icons.rs`) y tipografía `cosmic-text`.

### Fase 2 — OSD de Sistema + Fullscreen ✅
- OSD de volumen y micrófono activo (PipeWire) + interceptación de `org.kde.osdService` vía `BecomeMonitor` para feedback al 100% y 0%.
- OSD de brillo (PowerDevil D-Bus) y avisos de energía/batería (UPower).
- Detección de pantalla completa (`org_kde_plasma_window_management`) para auto-ocultar en juegos y video.

### Fase 3 — Notificaciones y Portapapeles ✅
- Listener de notificaciones en **Modo Monitor** (`org.freedesktop.Notifications::Notify`) con banner transitorio y halo indicador de no leídas.
- *Clipboard Shelf* nativo vía Wayland `ext-data-control-v1` (soporta imágenes PNG/JPEG/WEBP, archivos `text/uri-list` y texto, ignorando contraseñas) + semilla inicial desde Klipper + botón Limpiar con confirmación en 2 clics.

### Fase 4 — Productividad y Pulido ✅
- Temporizador / Pomodoro integrado con anillo circular de progreso y vista compacta en píldora.
- Tareas rápidas interactivas con entrada inline y persistencia SQLite en `~/.local/share/isle/state.db`.
- Mini calendario navegable por mes (`‹`, `›`, `Hoy`) con soporte opcional de archivos `.ics` locales en `~/.local/share/isle/*.ics`.
- Script de instalación local (`packaging/install.sh`) y `packaging/PKGBUILD` para Arch/CachyOS.

### Fase 5 (Futura / Opcional) — Evaluación Multimedia e Historial de Notificaciones
- Evaluar migración opcional de controles MPRIS2 y letras sincronizadas (LRCLIB) desde Punchi Dock a `isle`.
- Plan dedicado (si se decide) para un centro/historial interactivo de notificaciones dentro de la pill.
