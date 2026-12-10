# Integraciones con KDE Plasma 6 y Linux (Rust)

Detalle técnico de cómo cada módulo se conecta al escritorio **KDE Plasma 6.8 (Wayland)** desde Rust sin dependencias externas innecesarias.

---

## 1. Reproductor Multimedia y Letras (MPRIS2 + LRCLIB)

- **Protocolo:** D-Bus de sesión — interfaz estándar `org.mpris.MediaPlayer2.Player` (crate `zbus`).
- **Capacidades:**
  - Descubrimiento automático de reproductores activos (`Spotify`, navegadores, `mpv`, `Elisa`, `Strawberry`, etc.) escuchando `NameOwnerChanged`.
  - Lectura de metadatos (`xesam:title`, `xesam:artist`, `xesam:album`, `mpris:artUrl`, `mpris:length`), estado (`Playing`/`Paused`) y posición.
  - Controles: `PlayPause`, `Next`, `Previous`, `Seek` / `SetPosition`.
- **Letras sincronizadas (opcional):**
  - Consulta asíncrona a API pública como **LRCLIB** (archivos `.lrc` con timestamps), con caché local en `~/.cache/isle/lyrics/` para evitar peticiones repetidas.
  - Sincronización mediante reloj monotónico local corregido con `Position` y señal `Seeked` de MPRIS2.

---

## 2. Notificaciones (`org.freedesktop.Notifications`)

> **Punto importante en KDE Plasma:** `plasmashell` reclama por defecto el nombre de bus `org.freedesktop.Notifications`. Dos procesos no pueden poseer ese nombre simultáneamente.

Existen dos estrategias limpias (a decidir antes de implementar el módulo):

| Estrategia | Cómo funciona | Ventaja | Inconveniente |
| :--- | :--- | :--- | :--- |
| **A. Modo Monitor (No invasivo)** | Escuchar tráfico D-Bus con `org.freedesktop.DBus.Monitoring.BecomeMonitor` filtrando `interface='org.freedesktop.Notifications',member='Notify'`. | No rompe el historial ni la bandeja nativa de Plasma; funciona junto con KDE. | Si no se silencian los popups de Plasma, aparecen duplicados (isla + popup KDE). |
| **B. Modo Reemplazo (Control total)** | Desactivar el servicio de notificaciones de Plasma y registrar `org.freedesktop.Notifications` desde la isla. | Acciones interactivas reales (botones, responder, cerrar), cero duplicados. | La isla asume toda la responsabilidad de mostrar/guardar notificaciones. |

---

## 3. Portapapeles (*Clipboard Shelf*)

Dos vías compatibles con KWin Wayland:
1. **Wayland nativo (Recomendado):** Protocolo `ext-data-control-v1` (o `zwlr_data_control_v1`, ambos soportados por compositores modernos / KWin) desde Rust para capturar texto e imágenes sin depender de Plasma.
2. **D-Bus de Klipper (Alternativa KDE):** Consultar/manipular el historial existente de KDE vía `org.kde.klipper` (`/klipper`, `getClipboardHistoryItem`, `setClipboardContents`). Ventaja: sincronizado automáticamente con el portapapeles de Plasma.

---

## 4. OSD de Sistema (Volumen, Micrófono, Brillo, Batería)

- **Audio / Micrófono:** Integración con **PipeWire** (`pipewire-rs` o listener de nodos por defecto) para mostrar cambios de volumen, estado *mute* e indicador activo cuando una app usa el micrófono.
- **Brillo:** D-Bus de **PowerDevil** (`org.kde.Solid.PowerManagement` / `org.kde.ScreenBrightness`) para leer y ajustar brillo en laptops y monitores DDC/CI soportados por Plasma 6.
- **Batería / Energía:** D-Bus de **UPower** (`org.freedesktop.UPower`) para avisos de conexión de cargador o batería baja.

---

## 5. Integración con KWin (Blur y Pantalla Completa)

- **Blur (*Liquid Glass*):**
  - Solicitar desenfoque al compositor KWin vía `ext_background_effect_manager_v1` (preferido en Wayland actual) con fallback a `org_kde_kwin_blur_manager` (`wayland-protocols-plasma`).
- **Comportamiento en pantalla completa (juegos / video):**
  - Detectar si la ventana activa está en fullscreen (vía protocolo de gestión de ventanas de Plasma `org_kde_plasma_window_management` o regla configurable) para ocultar la isla automáticamente o pasarla a modo ultra-discreto y no estorbar en juegos/videos.

---

## 6. Módulos de Productividad (Core puro)

No requieren integración especial con KDE; viven completamente en `isle-core`:
- **Pomodoro / Temporizador:** Reloj monotónico, alertas sonoras/visuales y vista compacta en la píldora.
- **Tareas rápidas:** Lista ligera persistida en SQLite/JSON.
- **Mini Calendario:** Vista mensual + lectura opcional de archivos `.ics` locales.
- **Extras futuros (opcionales):** *Screen time* (requiere `org_kde_plasma_window_management` para rastrear app activa) y módulo de asistente IA / comandos rápidos.
