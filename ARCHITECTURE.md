# Arquitectura Técnica — Isle Plasma (Rust Puro)

Este documento describe la arquitectura real implementada para **`isle-plasma`** (binario `isle`), una isla dinámica nativa en **Rust puro** para **KDE Plasma 6.8 (KWin Wayland)**.

---

## 1. Visión general por capas

```mermaid
flowchart TD
    subgraph System["Sistema KDE Plasma 6.8 / Linux"]
        KWIN["KWin Wayland\n(layer-shell, blur v1, fractional-scale, window-mgmt, data-control)"]
        DBUS["D-Bus Sesión/Sistema\n(osdService, Notifications, PowerDevil, UPower, Klipper)"]
        PW["PipeWire (libpulse)\n(Sink Volumen, Source Mic Mute, SourceOutputs)"]
        EXT["Procesos / Sockets\n(OBS WebSocket v5, gpu-screen-recorder, agy CLI)"]
    end

    subgraph App["Binario Rust único (isle)"]
        INT["isle-integrations\n(audio, power, clipboard, agy_usage, recorder, config_watch)"]
        CORE["isle-core\n(state, motion, geometry, theme, config, storage SQLite)"]
        APP["isle-app\n(wayland SCTK, clipboard_wl, renderer tiny-skia, icons)"]
    end

    DBUS <--> INT
    PW <--> INT
    EXT <--> INT
    INT <--> CORE
    CORE <--> APP
    APP <--> KWIN
```

### Estructura del Cargo Workspace
- **`crates/isle-core`**: Lógica pura independiente de Wayland y de la UI.
  - `state.rs`: Máquina de estados (`Idle` ↔ `Compact` ↔ `Transient` ↔ `Expanded`), prioridades, `HitTarget`s, tabs (`Notifications`, `Timer`, `Reminders`, `Shelf`, `Calendar`, `Usage`), `RecordingStatus`, `AgyUsageState`.
  - `motion.rs`: Resortes amortiguados calibrados 1:1 con `zickrian/isle` (`stiffness = 155, damping = 18` para geometría; `damping = 25` para opacidad).
  - `geometry.rs`: Lienzo lógico `640×264`, isla expandida `600×216` (`r=32`), alertas *Peek* `50px` (`r=25`), píldora compacta/idle `32px` (`r=16`), scanlines redondeadas para blur KWin e `input_rect`.
  - `theme.rs`: Resolución universal sincronizada con **Punchi Dock** (`~/.config/punchi-dock-quickshell.json`), paleta del wallpaper de Plasma (24 buckets HSL con caché `(path, mtime)`), `kdeglobals` y tokens *glass/specular rim*.
  - `config.rs`: `~/.config/isle/config.toml` con `[general]`, `[position]`, `[theme]`, `[modules]` y `[recorder]`.
  - `storage.rs`: Persistencia SQLite en `~/.local/share/isle/state.db` y parser `.ics` (`~/.local/share/isle/*.ics`).
- **`crates/isle-integrations`**: Adaptadores orientados a eventos (hilos dedicados + Tokio ligero).
  - `audio.rs`: PipeWire (`libpulse-binding`) con `Facility::Sink`, `Facility::Source` (mute de micro), `Facility::SourceOutput` y filtro real de `*.monitor` / *level meters*.
  - `power.rs`: D-Bus `BecomeMonitor` (`org.kde.osdService` + `org.freedesktop.Notifications::Notify`), `org.kde.ScreenBrightness` (PowerDevil) y `org.freedesktop.UPower`.
  - `clipboard.rs`: Semilla inicial desde `org.kde.klipper` (camelCase D-Bus).
  - `agy_usage.rs`: Consulta asíncrona bajo demanda a `agy --print /usage --output-format json --log-file /dev/null` con caché en `~/.cache/isle/agy-usage.json` (TTL 30 min).
  - `recorder.rs`: Cliente RFC 6455 + **OBS WebSocket v5** en Rust puro (sin deps externas, autenticación SHA-256) + controlador **`gpu-screen-recorder`** / fallback **`spectacle`**.
  - `config_watch.rs`: Hot-reload con `notify` filtrado estrictamente a escrituras reales + debounce de 250 ms.
- **`crates/isle-app`**: Cliente Wayland + renderizador 2D.
  - `wayland.rs`: Bucle `calloop`, `zwlr_layer_shell_v1`, `ext_background_effect_manager_v1`, `wp_fractional_scale_v1` + `wp_viewport`, `org_kde_plasma_window_management` y `ext_data_control_manager_v1`.
  - `clipboard_wl.rs`: Captura y re-emisión nativa Wayland para imágenes (`image/png`, `jpeg`, `webp`), archivos (`text/uri-list`) y texto, filtrando `x-kde-passwordManagerHint`.
  - `renderer.rs` + `icons.rs`: Renderizado 2D con `tiny-skia` + `cosmic-text`, *cross-fade* `smoothstep`, pulsos de respiración (`draw_breathing_dot`), copiado optimizado solo de la región activa de la pill y protección total contra hairlines.

---

## 2. Capa Wayland sobre KWin 6.8

1. **Anclaje y superposición de paneles:**
   - `Layer::Overlay` (o `Layer::Top`), anclaje configurable en `[position]`.
   - `ignore_panels = true` aplica `exclusive_zone = -1`, permitiendo subir la píldora hasta el borde físico (`offset_y = 3`) encima de paneles de Plasma.
   - `keyboard_interactivity`: arranca en `None`, pasa a `OnDemand` tras el primer `configure`; colapsa limpiamente con `Esc` o clic fuera (`wl_keyboard::leave`).
2. **Región de input y blur sincronizados:**
   - Lienzo transparente `640×264` con `wl_surface.set_input_region` ajustado al `PillRect` actual (clics pasantes fuera de la píldora).
   - Blur nativo KWin 6.8 vía `ext_background_effect_manager_v1` con `wl_region` redondeado por scanlines.
3. **Ritmo de renderizado eficiente:**
   - Resortes activos → `wl_surface.frame()` a frecuencia nativa del monitor.
   - Pulso ambiental activo (cargando / micro en uso / grabando) → timer suave a ~24 Hz con conversión BGRA limitada al bounding box de la píldora.
   - Reposo sin pulso → **0 FPS / 0 % CPU** (despierta solo una vez por minuto para el reloj).
4. **Expansión planificada (Fase 8):**
   - Segunda superficie `zwlr_layer_shell_v1` opcional (`[workspace_pill]`) dentro del **mismo binario `isle`** para Actividades nativas de KDE y Escritorios Virtuales, compartiendo `Renderer` y `ResolvedTheme`.

---

## 3. Persistencia y Autoarranque

- **Configuración:** `~/.config/isle/config.toml` (hot-reload en vivo).
- **Base de datos local:** `~/.local/share/isle/state.db` (SQLite: recordatorios y, en Fase 7, historial de notificaciones).
- **Caché:** `~/.cache/isle/agy-usage.json`.
- **Autoarranque KDE Plasma 6:** `~/.config/systemd/user/isle.service` (`WantedBy=plasma-workspace.target`, `After=graphical-session.target plasma-workspace.target`).
