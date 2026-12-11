# Isle v2 — Plan Maestro de Evolución (KDE Plasma 6.8 Wayland)

Plan arquitectónico y por fases para llevar **`isle-plasma`** (`https://github.com/TKrT0/isle-plasma`) de Dynamic Island a un **ecosistema unificado de control, privacidad, grabación, monitoreo de Agy y gestión de espacios de trabajo** en KDE Plasma 6.8, manteniendo la estética 1:1 de `zickrian/isle` armonizada con **Punchi Dock** (`preset = "punchi"`).

> **Principio rector innegociable:** **Siempre va primero la optimización y el rendimiento sobre todas las cosas.** Ninguna funcionalidad de las Fases 7–8 puede romper el presupuesto de **0 wakeups / 0 % CPU en reposo**, introducir polling continuo ni disparar el consumo de RAM/hilos; toda integración nueva se alojará en el runtime unificado `isle-runtime`, condicionada a `config.modules` y reutilizando las cachés del `Renderer`.

> **Estado para retomar la próxima sesión:**
> - **Completado y desplegado en `isle.service`:** Fases 0–6 + **Fase 6.5 (Optimización profunda de rendimiento)** ✅ (19/19 pruebas en verde, 0 warnings, publicado en `https://github.com/TKrT0/isle-plasma`).
> - **Métricas verificadas tras Fase 6.5:** **0 wakeups / 0 % CPU en reposo** (también en `Expanded` ocioso), **~0,3 % CPU** con interacción, arranque **6,5× más ligero** (`0,7 %` vs `4,6 %` en los primeros 18 s), **5 hilos**, **~12,6 MB PSS** (`~3,4 MB` RAM privada), binario **~7,6 MB** (`lto = "thin"`, `strip`, `panic = "abort"`, `-C target-cpu=native`), SQLite **WAL**, `Nice=5`, `RUST_LOG=warn` y `config.toml` en `0600`.
> - **Ajustes del sistema aplicados:** OSD nativo de Plasma desactivado en `~/.config/plasmarc` (`[OSD] Enabled=false`), OBS WebSocket configurado y pill ajustada para mostrar OBS + micro + pulso rojo únicamente al grabar activamente.
> - **Pendiente (siguiente sesión):**
>   1. **Fase 7** — Notificaciones v2 (SQLite WAL, DND propio, *click-to-focus* y captura de apps silenciosas).
>   2. **Fase 8** — Pestaña `Control` + **Mini-Pill lateral** de Actividades y Escritorios KDE (al completarla se retirará el panel de barra de tareas de Plasma).
>   3. **Ajustes finos de animación** (curvas/pulsos) una vez cerradas Fases 7–8.

---

## 1. Decisiones de Arquitectura Cerradas

### A. Un solo binario Rust con 2 superficies coordinadas (Opción A)
En lugar de mezclar otro motor visual (Quickshell/Qt) con Rust, **`isle`** se mantiene como **un único binario y proceso** (`~/.local/bin/isle`, ~12,6 MB PSS, 5 hilos) que gestiona dos superficies `zwlr_layer_shell_v1` compartiendo el mismo `Renderer` (con cachés de cápsula, glifos e iconos y `FontSystem` ligero), `ResolvedTheme` (Punchi/Glass + borde especular), blur KWin (`ext_background_effect_manager_v1`) y `config.toml`:

1. **Pill Central (actual — `600×216`, `r=32`)**:
   - **Estado en vivo (cápsula compacta)**: reloj, indicador de micrófono activo/silenciado, indicador de grabación en curso (OBS o `gpu-screen-recorder`) con cronómetro y Stop rápido, Pomodoro activo y alertas *Peek* (volumen, brillo, batería/carga, mic mute/unmute, notificaciones y `DemandsAttention`).
   - **Panel expandido por pestañas**: `Notifications`, `Timer`, `Reminders`, `Shelf`, `Calendar`, **`Usage` (Agy)** y **`Control` (Panel de Control)**.
   - *Regla preservada*: **sin** acciones de scroll o clic para subir/bajar volumen o brillo en la cápsula compacta.

2. **Mini-Pill Lateral de Espacios de Trabajo (nueva superficie opcional, `[workspace_pill]` en `config.toml`)**:
   - Anclada arriba a la izquierda (o derecha, configurable, respetando `ignore_panels` y `offset_y = 3`).
   - Muestra de forma permanente la **Actividad nativa de KDE** + **puntos de Escritorios Virtuales** (`[Trabajo • ○ ● ○]`).
   - Clic/scroll cambia de escritorio virtual al instante; clic en el nombre de la Actividad despliega un selector rápido con física *spring*.

### B. Grabación de pantalla: ¿OBS o `gpu-screen-recorder`?
- **Todo vive en la pill central actual** (no se crea otra pill para grabación).
- **OBS Studio (ya instalado)**:
  - Integración nativa mediante **`obs-websocket` v5** (`ws://127.0.0.1:4455`), sin plugins externos.
  - Si OBS está abierto, la pill se sincroniza automáticamente (Recording / Streaming / Pause / Replay Buffer).
  - *Sobre el icono de OBS en la barra de tareas*: puedes desactivarlo dentro de OBS en **Ajustes → General → Bandeja del sistema** para que solo la pill de `isle` lleve el estado y los controles.
- **`gpu-screen-recorder` (grabador principal ligero sin abrir OBS)**:
  - Disponible directamente en repos oficiales de CachyOS (`cachyos-extra-v3/gpu-screen-recorder`).
  - Instalación:
    ```bash
    sudo pacman -S gpu-screen-recorder
    ```
  - Soporta aceleración por GPU (NVENC/VAAPI) sobre PipeWire/Portal con impacto mínimo en FPS y modo *Replay Buffer* (guardar los últimos N segundos). `isle` lo controla directamente por CLI/señales (`SIGINT` detener, `SIGUSR1` guardar replay).
  - Fallback automático a `spectacle` si `gpu-screen-recorder` no estuviera presente.

### C. Uso de Agy (Antigravity)
- Replica 1:1 la vista `Usage` de `zickrian/isle`:
  - Consulta mediante el comando oficial **`agy --print /usage`** (no consume cuota).
  - Ejecución estrictamente **bajo demanda** al abrir la pestaña `Usage` (caché mínimo de 30 minutos + botón manual de refrescar).
  - Tarjeta `Antigravity` con barras por pool de modelos (`Gemini`, `Claude & GPT`, etc.), porcentaje usado, `"resets in Xh Ym"` y alertas configurables al 80 % y 95 %.

### D. Notificaciones v2 y apps que no emiten notificaciones nativas
- **Historial persistente** en `~/.local/share/isle/state.db` (SQLite) + **No Molestar (DND)** + agrupación por app + clic en una notificación para **enfocar la ventana de la app** vía `org_kde_plasma_window_management`.
- **Captura de apps "silenciosas" (sin `org.freedesktop.Notifications`)**:
  1. Bandera **`DEMANDS_ATTENTION`** de KWin (`org_kde_plasma_window`, ya conectado): intercepta apps web/Electron, IDEs o terminales que marcan urgencia en su ventana y lanza alerta Peek + entrada clicable.
  2. Observador **`org.kde.StatusNotifierWatcher`**: detecta iconos de bandeja que pasan a estado `NeedsAttention`.
  3. **CLI local `isle notify "Título" "Mensaje"`** sobre socket Unix (`$XDG_RUNTIME_DIR/isle.sock`) para scripts, compilaciones y hooks de `agy`.

---

## 2. Fases de Implementación (v2)

### Fase 5 — Micrófono Inteligente + Uso de Agy (`Usage`) + Caché de Wallpaper ✅
- **Micrófono (PipeWire)**:
  - Escuchar cambios de `mute` en el `default_source` y disparar alerta *Peek* dedicada (`Mic silenciado` / `Mic activo`).
  - Filtrar `*.monitor` (capturas de altavoz) y *level meters* (`pavucontrol`, ajustes de Plasma) para que el indicador de privacidad solo se encienda con apps reales capturando voz.
  - Botón rápido de `Mute/Unmute` cuando el micro está activo (y listo para reutilizarse en Fase 8).
- **Pestaña `Usage` (Agy)**:
  - Nuevo proveedor `agy_usage` en `isle-integrations` ejecutando `agy --print /usage` en hilo asíncrono con caché en memoria + disco (`~/.cache/isle/agy-usage.json`, TTL 30 min).
  - Nuevo tab `ExpandedTab::Usage` (icono de velocímetro) con el layout 1:1 de `zickrian/isle` (`usage.webp`), botón refrescar y alertas opcionales al 80 % / 95 %.
- **Optimización de recarga de tema**:
  - Cachear `(wallpaper_path, mtime)` en `isle-core/src/theme.rs` para evitar re-decodificar la imagen del wallpaper cuando Plasma escribe metadatos en `plasma-org.kde.plasma.desktop-appletsrc`.

### Fase 6 — Grabación de Pantalla (OBS WebSocket + `gpu-screen-recorder`) ✅
- **Backend unificado `RecorderController` (`isle-integrations`)**:
  - Cliente ligero **`obs-websocket` v5** (auto-reconexión pasiva sin gastar CPU cuando OBS no corre; puerto/contraseña opcional en `[recorder]` de `config.toml`).
  - Integración con **`gpu-screen-recorder`** (lanzar grabación de pantalla/región, pausar/detener con `SIGINT`, modo *Replay Buffer* con `SIGUSR1`, fallback a `spectacle`).
- **UI en la Pill Central**:
  - Estado compacto **`Recording`**: punto rojo pulsante + cronómetro en vivo (`MM:SS`) + botón Stop/Pause directo.
  - Controles rápidos de grabación (Iniciar pantalla / Replay / Conectar OBS) integrados y enlazados al futuro Panel de Control.

### Fase 6.5 — Optimización Profunda de Rendimiento y Eficiencia ✅
- **Renderizado y fuentes (`isle-app/src/renderer.rs`):**
  - Caché de cápsula base (`CapsuleCache`), caché de glifos rasterizados (`text_cache`, 256 entradas), caché de los 20 iconos vectoriales (`icon_cache`), `FontSystem` ligero vía `fc-match`, eliminación de clones por frame (`UiHits`) y limpieza/blit/daño incremental por rectángulo sucio y slot SHM.
- **Bucle Wayland y KWin (`wayland.rs`, `state.rs`):**
  - `event_loop.dispatch(None)` + temporizador adaptativo exacto (sin 1 Hz en `Expanded` ocioso), filtro de `PointerMove` solo al cambiar el objetivo hover, cuantización a 4 px del `wl_region` de blur en morphs de resorte y debounce *trailing-edge* de 300 ms con comparación `Config`/`ResolvedTheme`.
- **Integraciones y sistema (`isle-integrations`, `storage.rs`, `Cargo.toml`, `packaging/`):**
  - `isle-audio` bloqueante (`mainloop.iterate(true)` + socket de wakeup, `0 wakeups/s`), D-Bus + grabadora unificados en un solo runtime Tokio single-thread (`isle-runtime`), backoff exponencial OBS (`3s → 20s`), portapapeles con tope global de `24 MiB` + pipes asíncronos con timeout de 2 s + Klipper `seed_only`, monitores condicionados a `config.modules`, SQLite WAL + `prepare_cached`, `config.toml` `0600`, `Nice=5`, `RUST_LOG=warn` y `[profile.release]` (`lto = "thin"`, `codegen-units = 1`, `strip`, `panic = "abort"`, `-C target-cpu=native`).

### Fase 7 — Notificaciones v2 y Captura de Apps Silenciosas
- **Persistencia y DND**:
  - Tabla `notifications` en SQLite (`~/.local/share/isle/state.db`) con retención configurable (ej. últimas 50 o 24h), botón **No Molestar (DND)** en el header de `Notifications` y descarte individual por tarjeta.
  - **Click-to-focus**: guardar el `app_id` / título y enfocar la ventana coincidente vía `org_kde_plasma_window::set_state(ACTIVE)`.
- **Fuentes adicionales para apps sin notificaciones nativas**:
  - Interceptar `PLASMA_STATE_DEMANDS_ATTENTION` en `isle-app/src/wayland.rs` (con debounce por ventana y lista de exclusión en `config.toml`).
  - Puente opcional `StatusNotifierWatcher` para badges `NeedsAttention`.
  - Servidor de socket Unix `$XDG_RUNTIME_DIR/isle.sock` + subcomando `isle notify --title "..." --body "..." [--app "..."]`.

### Fase 8 — Panel de Control (Pill Central) + Mini-Pill de Actividades y Escritorios KDE
- **Pestaña `Control` (Pill Central)**:
  - Grid estilo cristal `zickrian/isle` / Control Center dentro de `600×216`:
    - **Wi-Fi** (`org.freedesktop.NetworkManager` D-Bus: estado + SSID + toggle).
    - **Bluetooth** (`org.bluez` D-Bus: estado + dispositivos conectados + toggle).
    - **No Molestar (DND)** + **Luz Nocturna** (`org.kde.KWin.NightLight`).
    - **Perfil de Energía** (`org.freedesktop.UPower.PowerProfiles`: Ahorro / Balanceado / Rendimiento).
    - **Micrófono** (Mute/Unmute) + **Grabación rápida** (`gpu-screen-recorder` / OBS).
- **Mini-Pill Lateral (`[workspace_pill]` en `config.toml`)**:
  - Segunda `LayerSurface` en `isle-app/src/wayland.rs` (`anchor = "top-left"` por defecto, `ignore_panels = true`, `offset_y = 3`, blur KWin y `input_region` dinámico independientes).
  - **Actividades de KDE**: D-Bus `org.kde.ActivityManager` (`/ActivityManager/Activities`) para mostrar actividad actual y cambiar entre ellas en un mini-desplegable *spring*.
  - **Escritorios Virtuales**: Wayland `org_kde_plasma_virtual_desktop_management` (o `org.kde.KWin /VirtualDesktopManager`) para puntos interactivos, clic directo y scroll.

---

## 3. Verificación por Fase
Cada fase se entrega con (respetando siempre **rendimiento y optimización primero**):
1. Pruebas unitarias y de renderizado con escala fraccional (`cargo test`).
2. Compilación `--release` con 0 warnings.
3. Prueba en vivo sobre KWin Wayland + medición de wakeups/CPU/RAM en reposo y actividad (`0 wakeups` en reposo sin regresión), actualización de `~/.local/bin/isle` y reinicio limpio de `isle.service`.
