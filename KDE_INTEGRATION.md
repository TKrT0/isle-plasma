# Integraciones con KDE Plasma 6.8 y Linux (Rust)

Resumen técnico actualizado de cómo **`isle-plasma`** se integra con **KDE Plasma 6.8 (KWin Wayland)** desde Rust puro, priorizando siempre **optimización y rendimiento sobre todas las cosas** (cero polling en reposo, suscripciones condicionadas a `config.modules` y runtime unificado).

---

## 1. Protocolos Wayland activos en KWin 6.8

- **`zwlr_layer_shell_v1` (v5):** Superficie flotante en `Layer::Overlay` con `exclusive_zone = -1` (`ignore_panels = true`) y `wl_surface.set_input_region` dinámico.
- **`ext_background_effect_manager_v1` (v1):** Blur nativo moderno de KWin 6.8 sincronizado con la geometría redondeada de la píldora (cuantizado a pasos de 4 px durante animaciones de resorte y exacto a 1 px al asentarse).
- **`wp_fractional_scale_v1` + `wp_viewport`:** Escalado HiDPI fraccional nítido sin borrosidad, acompañado de `wl_surface.damage_buffer` incremental por rectángulo sucio.
- **`org_kde_plasma_window_management` (v21):** Auto-ocultado en pantalla completa (`PLASMA_STATE_FULLSCREEN`). En Fase 7 añadirá captura de `DEMANDS_ATTENTION` y *click-to-focus* (`set_state(ACTIVE)`).
- **`ext_data_control_manager_v1` (v1):** Portapapeles Wayland nativo (solo si `modules.clipboard = true`) con tope global de `24 MiB` en RAM (`12 MiB`/imagen), lectura/escritura asíncrona sobre Tokio con timeout de 2 s (cero hilos extra) y filtro `x-kde-passwordManagerHint`. Cuando está activo, Klipper opera en modo `seed_only` (una sola lectura al arranque, sin tráfico D-Bus por cada copia).

---

## 2. OSD del Sistema (PipeWire, PowerDevil, UPower y `osdService`)

- **Audio y Micrófono (`libpulse-binding` sobre PipeWire):**
  - Bucle estrictamente bloqueante (`mainloop.iterate(true)`) con socket Unix de wakeup (**0 wakeups/s en reposo**) y agrupación de ráfagas de suscripción.
  - Escucha `Facility::Sink` (volumen y silencio), `Facility::Source` (silencio real del micrófono por defecto) y `Facility::SourceOutput` (apps capturando voz).
  - Filtra fuentes `*.monitor` (audio de escritorio / visualizadores) y *level meters*.
  - Suprime OBS en reposo para que el indicador `OBS + micro + pulso rojo` solo aparezca al grabar activamente.
- **Feedback garantizado al 0 % y 100 % (`org.kde.osdService`):**
  - Conexión D-Bus en modo **`BecomeMonitor`** (solo agrega reglas para `osdService` / `Notifications` si el módulo correspondiente está habilitado en `config.toml`) interceptando `volumeChanged`, `brightnessChanged`, `screenBrightnessChanged` (`issi(iiii)` en Plasma 6.8), `microphoneVolumeChanged` y `microphoneMuteChanged`.
  - Permite ocultar el OSD visual duplicado de Plasma (`kwriteconfig6 --file plasmarc --group OSD --key Enabled false`) sin perder los eventos en `isle`.
- **Brillo y Batería:**
  - Brillo vía `org.kde.ScreenBrightness` (PowerDevil, solo si `modules.osd = true`) y energía vía `org.freedesktop.UPower` (`DisplayDevice`), con alerta *Peek* de carga y orbe verde respirando en reposo mientras está enchufado.

---

## 3. Notificaciones (`org.freedesktop.Notifications`)

- **Implementado (Modo Monitor):** `BecomeMonitor` sobre `org.freedesktop.Notifications::Notify`, conviviendo sin conflictos con Plasma. Si no hay servidor de notificaciones (sin panel de Plasma), isle sirve uno propio (`notify_server.rs`, capacidades `body`, `body-markup`, `actions`) que cede el nombre si Plasma lo reclama. Mientras isle es el servidor, él reporta las notificaciones (con id y acciones) y envía `ActionInvoked`/`NotificationClosed`; los botones de la app desaparecen cuando la app sale del bus. Los botones de archivo (`x-kde-urls`: Copiar/Abrir/Carpeta) funcionan también con Plasma como servidor.
- **Planificado en Fase 7:**
  - Historial persistente en SQLite (`~/.local/share/isle/state.db`), botón DND propio y clic para enfocar ventana.
  - Captura de apps silenciosas vía `DEMANDS_ATTENTION` (KWin), `org.kde.StatusNotifierWatcher` y subcomando CLI `isle notify` sobre `$XDG_RUNTIME_DIR/isle.sock`.

---

## 4. Grabación de Pantalla (OBS WebSocket v5 + `gpu-screen-recorder`)

- **OBS Studio (`ws://127.0.0.1:4455`):**
  - Cliente RFC 6455 + OBS WebSocket v5 implementado en Rust puro (autenticación SHA-256 + Base64) corriendo dentro del runtime unificado `isle-runtime` (sin hilo extra).
  - Reconexión pasiva con backoff exponencial (`3s → 6s → 12s → 20s`) e intento inmediato al pulsar grabar; el timer de 1 s solo corre durante grabación/stream activo.
  - Suscrito a eventos `Outputs` (grabación, pausa, streaming, Replay Buffer) e `Inputs` (`InputMuteStateChanged` para detectar silencio interno del micro en OBS).
- **`gpu-screen-recorder` (CachyOS `cachyos-extra-v3/gpu-screen-recorder`):**
  - Lanzador directo sobre el portal Wayland (`-w portal`) con cierre limpio por `SIGINT` y Replay Buffer por `SIGUSR1`.
  - Fallback automático a `spectacle` si `gpu-screen-recorder` no está instalado.

---

## 5. Uso de Antigravity (`agy`)

- Ejecuta el comando oficial `agy --print /usage --output-format json --log-file /dev/null` (0 tokens consumidos), detectando `~/.local/bin/agy` incluso desde `systemd --user`.
- Caché en `~/.cache/isle/agy-usage.json` con refresco bajo demanda (mínimo cada 30 min + botón manual).

---

## 6. Integraciones Planificadas (Fase 8)

- **Panel de Control en la pill central:**
  - Wi-Fi (`org.freedesktop.NetworkManager`), Bluetooth (`org.bluez`), Luz Nocturna (`org.kde.KWin.NightLight`), Perfil de Energía (`org.freedesktop.UPower.PowerProfiles`), DND, Mic Mute y Grabación.
- **Mini-Pill Lateral de Espacios de Trabajo:**
  - Actividades nativas de KDE vía `org.kde.ActivityManager` (`/ActivityManager/Activities`).
  - Escritorios Virtuales vía `org_kde_plasma_virtual_desktop_management` / `org.kde.KWin /VirtualDesktopManager`.
- **Multimedia (MPRIS2 + LRCLIB):** Se mantiene de momento en **Punchi Dock**.
