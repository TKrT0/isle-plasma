# Acciones en notificaciones — diseño

## Intención

Al llegar una notificación (p. ej. "captura guardada"), pasar el cursor sobre el aviso de la
isla debe mantenerlo abierto y mostrar sus opciones (Copiar, Abrir, Carpeta, y los botones
propios de la app). Las mismas opciones deben estar en las tarjetas del historial. General
para cualquier notificación, no específico de Spectacle.

## Estado actual (lo que hay que cambiar)

- `notify_server.rs` sirve `org.freedesktop.Notifications` cuando nadie lo tiene, pero solo
  devuelve ids y anuncia `["body", "body-markup"]`: sin `"actions"`, las apps KDE no mandan
  botones (Spectacle mandó `actions = []`).
- Los eventos salen del monitor (`power.rs`, `BecomeMonitor`), que no conoce el id que el
  servidor devolvió ni puede emitir `ActionInvoked` (solo el dueño del nombre puede: las apps
  filtran por `sender='org.freedesktop.Notifications'`).
- `TransientEvent::Notification { app, summary, body }` caduca a los `NOTIFICATION_PEEK` aunque
  el cursor esté encima (`tick`, `state.rs` ~1879).
- Spectacle adjunta el archivo en el hint `x-kde-urls`; los botones Copiar/Abrir/Carpeta que
  se ven en Plasma los pone Plasma, no la app.
- Historial: tabla `notifications` sin columna de archivos; `NotificationRecord` sin acciones.

## Objetivos

1. Hover sobre el aviso transitorio: pausa su caducidad y muestra una fila de botones.
2. Botones de la app (acciones freedesktop) cuando isle es el servidor.
3. Botones propios de isle para archivos adjuntos (`x-kde-urls`): **Copiar**, **Abrir**,
   **Carpeta**. Sirven siempre, también si Plasma es el servidor.
4. Las tarjetas del historial muestran los mismos botones al pasar el cursor.
5. Clic en el cuerpo del aviso/tarjeta: acción `"default"` de la app si existe; si no, enfocar
   la ventana (comportamiento actual).

## No objetivos

- Respuesta en línea (`inline-reply`), sonidos, urgencia, miniaturas de imagen (posible
  siguiente paso: la miniatura de la captura en la píldora).
- Botones de la app cuando Plasma es el servidor (no se pueden invocar).
- Acciones de app que sobrevivan a un reinicio de isle (los ids del servidor se reinician).

## Anti-objetivos

- Notificaciones duplicadas (servidor y monitor reportando la misma).
- Quitarle el nombre a Plasma.
- Botones que no hacen nada: una acción de app muerta debe desaparecer, no quedarse.

## Enfoques considerados

- **A — isle-servidor como fuente de eventos (elegido).** Cuando isle tiene el nombre, el
  propio `Notify` del servidor emite el evento con id, acciones y archivos; el monitor deja de
  procesar `Notify` mientras isle sirva. Cuando Plasma tiene el nombre, el monitor sigue como
  hoy (solo botones de archivo). Única forma de que `ActionInvoked` funcione.
- **B — monitor + correlación de la respuesta.** Leer el `method_return` del `Notify` para
  sacar el id. Frágil y, de todas formas, sin nombre no se puede emitir `ActionInvoked`.
  Descartado.
- **C — solo botones de archivo de isle.** Cubre la captura pero no "Anotar" ni las acciones de
  otras apps (navegadores, KDE Connect). Insuficiente para "general con todas". Queda como el
  modo degradado de A cuando Plasma es el servidor.

## Diseño

### Servidor (`notify_server.rs`)

- Capacidades: `["body", "body-markup", "actions"]`.
- Comparte un `AtomicBool SERVING` (true mientras sea dueño del nombre; false si Plasma lo
  reemplaza: escuchar `NameLost`).
- `Notify` emite `SystemEvent::Notification` con los campos nuevos:
  `server_id: Option<u32>`, `actions: Vec<(String, String)>` (pares clave/etiqueta del array
  plano), `urls: Vec<String>` (hint `x-kde-urls`, solo `file://`). `replaces_id != 0`
  actualiza la notificación existente en vez de crear otra.
- Necesita el `EventSink`: `serve_if_missing(sink)`.
- Registro en memoria `id → sender (nombre único)`. `NameOwnerChanged` con dueño vacío o
  `CloseNotification` → emitir `SystemEvent::NotificationGone(server_id)` para retirar los
  botones de app.
- Invocar: canal de control desde la app (patrón `ControlController`/`TrayController`) con
  `InvokeAction { server_id, key }` → emitir `ActionInvoked(id, key)` y luego
  `NotificationClosed(id, 2)` salvo hint `resident=true`.

### Monitor (`power.rs`)

- Rama `Notify`: si `SERVING` es true, ignorar (ya lo reportó el servidor). Si no, como hoy
  más extraer `urls` de `x-kde-urls`; `server_id = None`, `actions = []`.

### Modelo (`isle-core`)

- `NotificationRecord` gana `urls: Vec<String>` (persistido) y `actions: Vec<(String,String)>`
  + `server_id: Option<u32>` (solo en memoria).
- `TransientEvent::Notification` gana `record_id: i64` para resolver acciones desde
  `recent_notifications`. El aviso agrupado ("N nuevas") no lleva botones.
- `IslandCommand::NotificationGone(server_id)`: vacía `actions`/`server_id` del registro.
- `HitAction` nuevas: `NotificationAction { record_id, key }` y
  `NotificationFile { record_id, op: FileOp }` con `FileOp = Copy | Open | Folder`.

### Almacenamiento (`storage.rs`)

- Migración: si `PRAGMA table_info(notifications)` no tiene `urls`, `ALTER TABLE
  notifications ADD COLUMN urls TEXT NOT NULL DEFAULT ''`. URLs separadas por `\n`.
- `insert` recibe `urls`; `list` las devuelve.

### Botones mostrados

- Orden: acciones de app (sin la `"default"`), luego archivo: Copiar, Abrir, Carpeta.
- Máximo 4; si hay más, se recortan las de app primero las últimas.
- Botones de archivo solo si hay exactamente una URL y el archivo existe (comprobar al
  construir la fila de hover, no en cada frame).

### Interacción del aviso transitorio

- Hover sobre la píldora con un `TransientEvent::Notification`: congela la caducidad (guardar
  lo que falta); al salir, reanudar con `max(lo que faltaba, 1.5 s)`.
- La píldora crece en alto (spring existente de tamaño) y muestra la fila de botones con el
  estilo de las píldoras frosted existentes; el texto se mantiene.
- Clic en un botón → ejecuta, cierra el aviso.
- Mientras el aviso está en hover no aplica `expand_on_hover` (si no, se expandiría la isla en
  vez de mostrar los botones).

### Historial (pestaña Notificaciones)

- La tarjeta en hover (`hover_cards` ya existe) reemplaza la línea de cuerpo por la fila de
  botones; misma altura de tarjeta, sin reflujo. La × de descartar se mantiene.

### Ejecución de acciones (app, `wayland.rs`)

- **Copiar**: leer el archivo (respetar el tope de 12 MiB de `clipboard_wl`); si es imagen,
  payloads `image/<ext>` + `text/uri-list`; si no, solo `text/uri-list`. `push_captured` +
  `activate_clipboard_item`. Toast `Info "Copiado"` ✓ (o ✕ si falla).
- **Abrir**: `setsid -f xdg-open <url>` (mismo patrón que `OpenSettings`).
- **Carpeta**: D-Bus `org.freedesktop.FileManager1.ShowItems([url], "")`; si falla,
  `xdg-open` del directorio.
- **Acción de app**: enviar `InvokeAction` al servidor, y además enfocar la ventana con
  `focus_notification_window` (en Wayland la app no siempre puede enfocarse sola; se omite
  `ActivationToken` en v1).

## Pruebas

- `state.rs`: el hover pausa la caducidad del aviso y la reanuda al salir; `NotificationGone`
  retira acciones; el aviso agrupado no lleva botones.
- `storage.rs`: migración de una tabla sin `urls` + ida y vuelta de `urls`.
- `notify_server.rs` (ignorada, `dbus-run-session`): `Notify` con acciones produce el evento;
  `InvokeAction` emite `ActionInvoked` y `NotificationClosed`.
- Snapshot nuevo: aviso en hover con botones y tarjeta de historial en hover.
- Prueba manual: captura con atajo → hover → Copiar → pegar en otra app.

## Decisiones tomadas por mí (revisables)

- Máximo 4 botones; 1.5 s de gracia al salir del hover.
- Botones de archivo solo con una URL.
- Acciones de app no persisten tras reiniciar isle.
- Copiar ofrece imagen + `uri-list` para que funcione tanto en editores de imagen como en
  gestores de archivos.
- Sin `ActivationToken` en v1; isle enfoca la ventana por su cuenta.

## Para quien lo construya

Estilo exacto de los botones, alto final de la píldora en hover y animación: seguir lo ya
existente en `compact.rs`/`pages/notifications.rs` y comprobar con snapshots.
