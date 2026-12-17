# Arquitectura Técnica — Isle Plasma (Rust Puro)

Este documento describe la arquitectura real implementada para **`isle-plasma`** (binario `isle`), una isla dinámica nativa en **Rust puro** para **KDE Plasma 6.8 (KWin Wayland)**.

> **Regla de ingeniería #1:** **La optimización y el rendimiento van siempre primero sobre todas las cosas.** Ninguna función, animación o integración puede introducir polling en reposo, fugas de hilos/memoria ni redibujados innecesarios; todo debe diseñarse orientado a eventos, cacheado y con presupuesto estricto de recursos.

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
  - `state.rs`: Máquina de estados (`Idle` ↔ `Compact` ↔ `Transient` ↔ `Expanded`), prioridades, `HitTarget`s + `hover_cards`, detección de cambios de hover (`hover_signature`), cálculo de despertar exacto (`next_maintenance_delay`), tabs (`Notifications`, `Timer`, `Reminders`, `Shelf`, `Calendar`, `Usage`), `RecordingStatus`, `AgyUsageState`.
  - `motion.rs`: Resortes amortiguados calibrados 1:1 con `zickrian/isle` (`stiffness = 155, damping = 18` para geometría; `damping = 25` para opacidad).
  - `geometry.rs`: Lienzo lógico `640×264`, isla expandida `600×216` (`r=32`), alertas *Peek* `50px` (`r=25`), píldora compacta/idle `32px` (`r=16`), scanlines redondeadas para blur KWin e `input_rect`.
  - `theme.rs`: Resolución universal sincronizada con **Punchi Dock** (`~/.config/punchi-dock-quickshell.json`), paleta del wallpaper de Plasma (24 buckets HSL con caché `(path, mtime)`), `kdeglobals`, `PartialEq` para omitir recargas sin cambios y tokens *glass/specular rim*.
  - `config.rs`: `~/.config/isle/config.toml` (permisos `0600` al crear) con `[general]`, `[position]`, `[theme]`, `[modules]` y `[recorder]` (`PartialEq`).
  - `storage.rs`: Persistencia SQLite en modo **WAL** (`synchronous = NORMAL`, `temp_store = MEMORY`, `prepare_cached`) en `~/.local/share/isle/state.db` y parser `.ics` (`~/.local/share/isle/*.ics`).
- **`crates/isle-integrations`**: Adaptadores 100 % orientados a eventos (5 hilos totales en el proceso, `tokio` `current_thread` sin `rt-multi-thread`).
  - `audio.rs`: PipeWire (`libpulse-binding`) con `mainloop.iterate(true)` bloqueante (0 wakeups/s en reposo), socket Unix de wakeup para comandos, agrupación de ráfagas de suscripción, `Facility::Sink`, `Facility::Source` (mute de micro), `Facility::SourceOutput` y filtro de `*.monitor` / *level meters*.
  - `power.rs`: Runtime unificado **`isle-runtime`** (`tokio::runtime::Builder::new_current_thread`) que aloja D-Bus `BecomeMonitor` (`org.kde.osdService` + `org.freedesktop.Notifications::Notify`, condicionados por `config.modules`), `org.kde.ScreenBrightness` (PowerDevil), `org.freedesktop.UPower`, Klipper, `recorder` y el ejecutor **`AsyncPipeIo`** para pipes de portapapeles.
  - `clipboard.rs`: `org.kde.klipper` en modo `seed_only` (una sola lectura inicial, sin suscripción D-Bus continua) cuando `ext_data_control_v1` está disponible.
  - `agy_usage.rs`: Consulta asíncrona bajo demanda a `agy --print /usage --output-format json --log-file /dev/null` con caché en `~/.cache/isle/agy-usage.json` (TTL 30 min); solo se arranca si `modules.usage = true`.
  - `recorder.rs`: Cliente RFC 6455 + **OBS WebSocket v5** en Rust puro (autenticación SHA-256) con backoff exponencial (`3s → 6s → 12s → 20s`) cuando OBS no corre y timer de 1 s activo **solo** durante grabación/stream + controlador **`gpu-screen-recorder`** / fallback **`spectacle`**.
  - `config_watch.rs`: Hot-reload con `notify` filtrado a escrituras reales + debounce *trailing-edge* de 300 ms en el bucle principal y comparación `Config`/`ResolvedTheme`.
- **`crates/isle-app`**: Cliente Wayland + renderizador 2D optimizado.
  - `wayland.rs`: Bucle `calloop` con `event_loop.dispatch(None)` y temporizador adaptativo exacto, `zwlr_layer_shell_v1`, `ext_background_effect_manager_v1` (blur cuantizado a pasos de 4 px en morph y exacto al asentarse), `wp_fractional_scale_v1` + `wp_viewport`, `org_kde_plasma_window_management` y `ext_data_control_manager_v1` (condicionado a `modules.clipboard`).
  - `surface.rs`: `IslandSurface`, una superficie `layer-shell` con su pool SHM, `wp_viewport` + escala fraccional, región de blur y de input, interactividad de teclado y ritmo de frames; creada desde `SurfaceGlobals` compartidos (la mini-pill de la Fase 8 será una segunda instancia).
  - `clipboard_wl.rs`: Captura y re-emisión nativa Wayland para imágenes (`12 MiB` máx./item), archivos y texto con **tope global de `24 MiB` en RAM**, I/O asíncrono sobre `AsyncPipeIo` con timeout de 2 s (cero hilos por copia/pegado) y filtro `x-kde-passwordManagerHint`.
  - `renderer/` + `icons.rs`: `mod.rs` (Renderer, cachés y entrada del frame), `compact.rs`, `expanded.rs`, `pages/` (una por pestaña), `text.rs`, `paint.rs` y `format.rs`. Renderizado 2D con `tiny-skia` + `cosmic-text` (`FontSystem` ligero vía `fc-match`), caché de cápsula base (`CapsuleCache`), caché de glifos rasterizados (`text_cache`, 256 entradas), caché de iconos (Phosphor, SVG en `assets/icons`) (`icon_cache`), cero clonaciones de `theme`/listas por frame (`UiHits`), limpieza y copia RGBA→BGRA por rectángulo sucio y por slot SHM, y `wl_surface.damage_buffer` mínimo exacto.

---

## 2. Capa Wayland sobre KWin 6.8

1. **Anclaje y superposición de paneles:**
   - `Layer::Overlay` (o `Layer::Top`), anclaje configurable en `[position]`.
   - `ignore_panels = true` aplica `exclusive_zone = -1`, permitiendo subir la píldora hasta el borde físico (`offset_y = 3`) encima de paneles de Plasma.
   - `keyboard_interactivity`: arranca en `None`, pasa a `OnDemand` tras el primer `configure`; colapsa limpiamente con `Esc` o clic fuera (`wl_keyboard::leave`).
2. **Región de input, blur y daño sincronizados:**
   - Lienzo transparente `640×264` con `wl_surface.set_input_region` ajustado al `PillRect` actual (clics pasantes fuera de la píldora).
   - Blur nativo KWin 6.8 vía `ext_background_effect_manager_v1` con `wl_region` redondeado por scanlines (cuantizado a pasos de 4 px durante morphs de resorte y exacto a 1 px al asentarse).
   - `wl_surface.damage_buffer` acotado estrictamente a la unión `(prev_dirty, cur_dirty)` de cada frame.
3. **Ritmo de renderizado y presupuesto de recursos (verificados en vivo):**
   - Resortes activos → `wl_surface.frame()` a frecuencia nativa del monitor, reutilizando cachés de cápsula/texto/iconos.
   - Pulso ambiental (cargando / micro en uso / grabando) → timer exacto a ~20 Hz (50 ms) solo mientras respira: 8 s tras aparecer la causa, al pasar el ratón o durante una grabación; después el orbe se funde a un brillo quieto (`PULSE_SETTLE` / `pulse_amp` en `state.rs`).
   - Reposo (tanto `Idle` como `Expanded` sin Pomodoro/grabación) → **0 FPS / 0 wakeups / 0 % CPU** (`event_loop.dispatch(None)`, despierta solo al cambio de minuto).
   - Huella: ver [métricas](./README.md#rendimiento) (`scripts/bench.sh`). Perfil release: `opt-level = 3`, `lto = "thin"`, `codegen-units = 1`, `strip = "symbols"`, `panic = "abort"` (+ `-C target-cpu=native` en `install.sh`).
4. **Expansión planificada (Fase 8):**
   - Segunda superficie `zwlr_layer_shell_v1` opcional (`[workspace_pill]`) dentro del **mismo binario `isle`** para Actividades nativas de KDE y Escritorios Virtuales, compartiendo `Renderer` (y sus cachés) y `ResolvedTheme`.

---

## 3. Persistencia, Seguridad y Autoarranque

- **Configuración:** `~/.config/isle/config.toml` (permisos `0600` para proteger `obs_password`, hot-reload con debounce *trailing-edge* de 300 ms).
- **Base de datos local:** `~/.local/share/isle/state.db` (SQLite modo **WAL**: recordatorios y, en Fase 7, historial de notificaciones).
- **Caché:** `~/.cache/isle/agy-usage.json`.
- **Autoarranque KDE Plasma 6:** `~/.config/systemd/user/isle.service` (`WantedBy=plasma-workspace.target`, `After=graphical-session.target plasma-workspace.target`, `Nice=5`, `RUST_LOG=warn`).
