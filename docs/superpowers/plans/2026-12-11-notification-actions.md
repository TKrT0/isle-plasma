# Acciones en notificaciones — plan de implementación

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Botones (de la app y de archivo) en el aviso transitorio al pasar el cursor y en las tarjetas del historial.

**Architecture:** Cuando isle es dueño de `org.freedesktop.Notifications`, el servidor (`notify_server.rs`) es la fuente de eventos y conoce ids y acciones; el monitor deja de procesar `Notify`. El estado (`isle-core`) calcula qué botones hay y deja la acción pulsada en un campo `pending_*`; `wayland.rs` la ejecuta (portapapeles, `xdg-open`, FileManager1, `ActionInvoked`).

**Tech Stack:** Rust, zbus 5 (tokio), rusqlite, tiny-skia renderer propio, Wayland `ext-data-control-v1`.

**Spec:** `docs/superpowers/specs/2026-12-11-notification-actions-design.md`

## Global Constraints

- Etiquetas de botones de archivo, en este orden: `Copiar`, `Abrir`, `Carpeta`.
- Orden de botones: acciones de app (sin la clave `"default"`) y luego las de archivo; máximo 4; si sobran se quitan las últimas de app.
- Botones de archivo solo si hay exactamente una URL `file://` y el archivo existe.
- Gracia al salir del hover: reanudar con `max(restante, 1.5 s)`.
- Capacidades del servidor: `["body", "body-markup", "actions"]`.
- Tras invocar acción de app: `ActionInvoked(id, key)` y luego `NotificationClosed(id, 2)` salvo hint `resident=true`.
- Copiar: tope de 12 MiB por archivo (el de `clipboard_wl`); imagen → `image/<ext>` + `text/uri-list`; otro archivo → solo `text/uri-list`.
- Acciones de app solo en memoria; `urls` sí se persiste (columna `urls TEXT NOT NULL DEFAULT ''`, separadas por `\n`).
- Sin dependencias nuevas.

## Review Focus

1. Plasma (u otro daemon) tiene el nombre: no hay avisos duplicados ni perdidos, y salen solo los botones de archivo → test en Task 3 (`monitor_skips_notify_only_while_serving`).
2. La app que envió el aviso termina (Spectacle en segundo plano muere en segundos): su botón desaparece en vez de quedar muerto → test en Task 2 (`gone_drops_app_actions_keeps_files`).
3. El archivo adjunto se borra o se mueve antes del clic: no aparecen Copiar/Abrir/Carpeta → test en Task 2 (`file_buttons_need_existing_single_file`).
4. Notificación con `replaces_id` (progreso de descarga, KDE Connect): actualiza la existente, no crea otra → test en Task 3 (`replaces_id_keeps_id`) y Task 4 (actualizar registro por `server_id`).
5. Aviso agrupado ("N nuevas" / pantalla completa) en hover: sin botones y sin crecer → test en Task 2 (`burst_transient_has_no_buttons`).

---

### Task 1: Modelo y almacenamiento de URLs

**Files:**
- Modify: `crates/isle-core/src/state.rs:163-173` (`NotificationRecord`)
- Modify: `crates/isle-core/src/storage.rs:158-230` (`init`, `insert`, `list`)
- Modify: llamadas a `insert` / literales de `NotificationRecord` en `crates/isle-app/src/wayland.rs:1352-1369`, `crates/isle-app/src/snapshot_tests.rs:255`, `crates/isle-core/src/state.rs:2188` (`note`)

**Interfaces:**
- Produces:
  - `NotificationRecord` añade `pub urls: Vec<String>`, `pub actions: Vec<(String, String)>` (clave, etiqueta), `pub server_id: Option<u32>`; añadir `Default` al derive para que los literales usen `..Default::default()`.
  - `NotificationStore::insert(&self, app: &str, summary: &str, body: &str, desktop_entry: Option<&str>, urls: &[String]) -> rusqlite::Result<NotificationRecord>`
  - `list()` rellena `urls`; `actions` vacío, `server_id` `None`.

- [ ] **Step 1: Tests que fallan en `storage.rs`**

```rust
#[test]
fn urls_round_trip() {
    let s = NotificationStore::open_in_memory().unwrap();
    let urls = vec!["file:///tmp/a.png".to_string()];
    let r = s.insert("Spectacle", "Captura", "", None, &urls).unwrap();
    assert_eq!(r.urls, urls);
    assert_eq!(s.list()[0].urls, urls);
}

#[test]
fn migrates_table_without_urls() {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch("CREATE TABLE notifications (id INTEGER PRIMARY KEY AUTOINCREMENT,
        app TEXT NOT NULL, summary TEXT NOT NULL, body TEXT NOT NULL,
        desktop_entry TEXT, received_at INTEGER NOT NULL);
        INSERT INTO notifications (app, summary, body, received_at) VALUES ('a','s','b',0);").unwrap();
    let s = NotificationStore::init(conn).unwrap();
    assert!(s.list()[0].urls.is_empty());
}
```

(Usar el nombre real del constructor en memoria que ya existe en `storage.rs:155`.)

- [ ] **Step 2: Ejecutar** `cargo test -p isle-core storage` → FAIL (no compila: `insert` sin `urls`).
- [ ] **Step 3: Implementar.** En `init`, tras el `execute_batch`, si `PRAGMA table_info(notifications)` no lista `urls`, `ALTER TABLE notifications ADD COLUMN urls TEXT NOT NULL DEFAULT ''`. `insert` guarda `urls.join("\n")`; `list` hace `split('\n')` filtrando vacíos. Ajustar los llamadores (en `wayland.rs` pasar `&[]` por ahora).
- [ ] **Step 4: Ejecutar** `cargo test -p isle-core && cargo build` → PASS.
- [ ] **Step 5: Commit** `feat(notifications): persist attached file URLs`.

---

### Task 2: Estado — botones, hover que pausa, acciones pendientes

**Files:**
- Modify: `crates/isle-core/src/state.rs` (`TransientEvent::Notification` ~232, `IslandCommand` ~373, `HitAction` ~399, `PushNotification` ~1459, `SetFullscreen` ~1674, pointer ~1130-1182, `LeftClick` ~1185, `handle_hit_action` ~1740, `tick` ~1879/1890, tamaño de píldora ~1052, tests)

**Interfaces:**
- Consumes: `NotificationRecord { urls, actions, server_id }` (Task 1).
- Produces:
  - `TransientEvent::Notification { app, summary, body, record_id: Option<i64> }` — `None` en avisos agrupados.
  - `pub enum FileOp { Copy, Open, Folder }` (`Debug, Clone, Copy, PartialEq, Eq`).
  - `HitAction::NotificationAction(i64 /*record id*/, usize /*índice en record.actions*/)` y `HitAction::NotificationFile(i64, FileOp)`. (Índice en vez de `String` para que `HitAction` siga siendo `Copy`.)
  - `pub struct NotifButton { pub label: String, pub action: HitAction }`
  - `pub fn notification_buttons(record: &NotificationRecord, file_exists: impl Fn(&str) -> bool) -> Vec<NotifButton>`
  - `pub enum PendingNotifAction { App { server_id: u32, key: String }, File { url: String, op: FileOp } }`
  - `IslandState.pending_notif_action: Option<(NotificationRecord, PendingNotifAction)>`
  - `IslandCommand::NotificationGone(u32)`: vacía `actions` y `server_id` del registro con ese `server_id`.
  - `IslandCommand::UpdateNotification(NotificationRecord)`: reemplaza el registro con el mismo `id` sin aviso nuevo (para `replaces_id`, Task 4).
  - `IslandState::transient_buttons(&self) -> Vec<NotifButton>`: botones del aviso actual si está en hover y tiene `record_id`; si no, vacío.

- [ ] **Step 1: Tests que fallan** (en el `mod tests` de `state.rs`, usando `note()` con `..Default::default()`):

```rust
#[test]
fn buttons_order_and_cap() {
    let mut r = note(1, "spectacle");
    r.server_id = Some(7);
    r.actions = vec![("default".into(), "Abrir".into()), ("annotate".into(), "Anotar".into()),
                     ("a2".into(), "Dos".into()), ("a3".into(), "Tres".into())];
    r.urls = vec!["file:///tmp/x.png".into()];
    let labels: Vec<_> = notification_buttons(&r, |_| true).into_iter().map(|b| b.label).collect();
    assert_eq!(labels, ["Anotar", "Copiar", "Abrir", "Carpeta"]);
}

#[test]
fn file_buttons_need_existing_single_file() {
    let mut r = note(1, "x");
    r.urls = vec!["file:///tmp/x.png".into()];
    assert!(notification_buttons(&r, |_| false).is_empty());
    r.urls.push("file:///tmp/y.png".into());
    assert!(notification_buttons(&r, |_| true).is_empty());
}

#[test]
fn gone_drops_app_actions_keeps_files() {
    let t0 = Instant::now();
    let mut st = test_state();
    let mut r = note(1, "spectacle");
    r.server_id = Some(7);
    r.actions = vec![("annotate".into(), "Anotar".into())];
    r.urls = vec!["file:///tmp/x.png".into()];
    st.apply(IslandCommand::PushNotification(r), t0);
    st.apply(IslandCommand::NotificationGone(7), t0);
    let rec = &st.recent_notifications[0];
    assert!(rec.actions.is_empty() && rec.server_id.is_none());
    assert_eq!(rec.urls.len(), 1);
}

#[test]
fn hover_pauses_notification_peek() {
    let t0 = Instant::now();
    let mut st = test_state();
    st.apply(IslandCommand::PushNotification(note(1, "a")), t0);
    let (cx, cy) = st.current_pill().center();
    st.apply(IslandCommand::PointerMove(cx, cy), t0 + Duration::from_secs(1));
    st.tick(t0 + Duration::from_secs(30));
    assert!(st.transient.is_some());
    st.apply(IslandCommand::PointerLeave, t0 + Duration::from_secs(30));
    st.tick(t0 + Duration::from_millis(31_400));
    assert!(st.transient.is_some()); // gracia 1.5 s
    st.tick(t0 + Duration::from_secs(34));
    assert!(st.transient.is_none());
}

#[test]
fn burst_transient_has_no_buttons() { /* 3 PushNotification seguidos con urls existentes →
    transient tiene record_id None; tras hover, transient_buttons() vacío y el tamaño de
    píldora sigue 340×52 */ }

#[test]
fn clicking_file_button_sets_pending() {
    // PushNotification con urls; hover; handle_hit_action(NotificationFile(1, FileOp::Copy))
    // → pending_notif_action == Some((record, File { url, op: Copy })), transient None.
}
```

Usar el constructor de estado y los helpers de geometría que ya usan los tests existentes de `state.rs` (nombres reales en vez de `test_state`/`center` si difieren). Los dos últimos tests: escribir las aserciones descritas.

- [ ] **Step 2: Ejecutar** `cargo test -p isle-core state` → FAIL.
- [ ] **Step 3: Implementar.**
  - `notification_buttons`: app (`actions` sin `"default"`, solo si `server_id.is_some()`) + archivo (si `urls.len()==1`, empieza por `file://` y `file_exists(path)`); recortar app para que el total ≤ 4.
  - Hover: en `PointerMove`/`PointerEnter`, si `mode == Transient` con aviso de notificación, guardar `transient_paused: Option<Duration>` (restante) y mover la caducidad a lejos; en `PointerLeave`/salida, `expires_at = now + max(restante, 1.5 s)`. En `tick`, no aplicar `expand_on_hover` mientras el aviso transitorio de notificación esté en hover.
  - Tamaño: aviso de notificación en hover con `transient_buttons()` no vacío → `(340.0, 88.0, 26.0, 1.0)`.
  - `LeftClick` en modo `Transient`: primero buscar en `hit_targets` (como ya se hace en `Compact`); si nada, y el aviso tiene `record_id`, ejecutar la acción `"default"` si el registro la tiene (`PendingNotifAction::App`) o `FocusNotification`; si no tiene `record_id`, el comportamiento actual (expandir).
  - `FocusNotification` (clic en el cuerpo de la tarjeta): si el registro tiene `server_id` y una acción `"default"`, poner `PendingNotifAction::App { key: "default" }` en vez de `pending_focus` (la app enfoca su ventana en Task 4 igualmente).
  - `handle_hit_action` para las dos nuevas: rellenar `pending_notif_action`, cerrar el aviso (igual que `FocusNotification`). Acción de app: con `server_id` presente.
- [ ] **Step 4: Ejecutar** `cargo test -p isle-core` → PASS (incluidos los tests de avisos existentes).
- [ ] **Step 5: Commit** `feat(notifications): hover keeps the alert open and exposes its buttons`.

---

### Task 3: Servidor como fuente de eventos e invocación de acciones

**Files:**
- Modify: `crates/isle-integrations/src/notify_server.rs`
- Modify: `crates/isle-integrations/src/events.rs:60-66` (`SystemEvent::Notification`, nuevo `NotificationGone`)
- Modify: `crates/isle-integrations/src/power.rs` (`spawn_runtime_monitors` 139-230, `spawn_dbus_monitors` 234-262, `watch_kde_dbus_monitor` rama `Notify`)
- Modify: `crates/isle-integrations/src/lib.rs` (reexportar `NotifyController`)

**Interfaces:**
- Produces:
  - `SystemEvent::Notification { app, summary, body, desktop_entry, urls: Vec<String>, actions: Vec<(String, String)>, server_id: Option<u32>, replaces: bool }`
  - `SystemEvent::NotificationGone(u32)`
  - `pub struct NotifyController` con `pub fn invoke(&self, server_id: u32, key: String)` (canal `mpsc::unbounded`, patrón `TrayController` en `tray.rs:26-34`).
  - `pub async fn serve_if_missing(sink: EventSink, rx: mpsc::UnboundedReceiver<NotifyCmd>)`
  - `pub static SERVING: AtomicBool` (true mientras isle sea dueño del nombre).
  - `pub fn parse_urls(hints: &HashMap<String, OwnedValue>) -> Vec<String>` (lee `x-kde-urls` como `Vec<String>`, solo `file://`), usada por servidor y monitor.
  - `pub fn pair_actions(flat: &[String]) -> Vec<(String, String)>`
  - `spawn_runtime_monitors` devuelve además `NotifyController` (último elemento de la tupla).

- [ ] **Step 1: Tests que fallan**

```rust
#[test]
fn pairs_flat_actions() {
    let flat = ["default", "Abrir", "annotate", "Anotar", "huérfana"].map(String::from);
    assert_eq!(pair_actions(&flat), vec![("default".into(), "Abrir".into()),
                                         ("annotate".into(), "Anotar".into())]);
}

#[test]
fn parses_only_file_urls() { /* hints con x-kde-urls = ["file:///a.png", "https://x"] →
    vec!["file:///a.png"]; sin hint → vacío */ }

#[test]
fn monitor_skips_notify_only_while_serving() { /* extraer la decisión de la rama Notify a
    `fn monitor_should_report() -> bool { !SERVING.load(..) }` y probar ambos valores */ }

// Ignorado, dbus-run-session: ampliar answers_notify_when_name_is_free
#[tokio::test] #[ignore = "needs a private session bus"]
async fn replaces_id_keeps_id() { /* ya cubierto por el test actual: mantener la aserción
    notify(first) == first y comprobar que el evento lleva replaces: true */ }

#[tokio::test] #[ignore = "needs a private session bus"]
async fn invoke_emits_action_and_closed() {
    // sink que guarda eventos; Notify con actions ["annotate","Anotar"] → evento con
    // actions == [("annotate","Anotar")] y server_id Some(id). Suscribirse a ActionInvoked y
    // NotificationClosed; ctrl.invoke(id, "annotate") → recibir (id,"annotate") y (id, 2).
}
```

- [ ] **Step 2: Ejecutar** `cargo test -p isle-integrations` y `dbus-run-session -- cargo test -p isle-integrations notify_server -- --ignored` → FAIL.
- [ ] **Step 3: Implementar.**
  - `Notify` (con `#[zbus(header)]` para el remitente): limpiar texto con `power::clean_notification_text`, emitir el evento (misma regla que el monitor: omitir si summary y body quedan vacíos; `app` vacío → `"Sistema"`), guardar `id → (sender, resident)`.
  - Tras `PrimaryOwner`: `SERVING = true`; en un `select!` atender `rx` (`Invoke` → `ActionInvoked`, luego `NotificationClosed(id, 2)` si no es `resident` y quitar del mapa), `NameLost` de nuestro nombre (→ `SERVING = false`) y `NameOwnerChanged` con dueño nuevo vacío (→ `NotificationGone` por cada id de ese remitente). `CloseNotification` también emite `NotificationGone`.
  - Monitor: si `SERVING`, no reportar `Notify`; si no, reportar con `urls = parse_urls(&hints)`, `actions = []`, `server_id = None`, `replaces = false`.
  - En `power.rs`, crear el canal en `spawn_runtime_monitors` y llamar `serve_if_missing(sink, rx)` desde `watch_kde_dbus_monitor` (sustituye al `tokio::spawn` actual); en `spawn_dbus_monitors` pasar un receptor cuyo emisor se descarta.
- [ ] **Step 4: Ejecutar** ambos comandos del Step 2 → PASS; `cargo clippy --workspace` sin warnings nuevos.
- [ ] **Step 5: Commit** `feat(notifications): isle's server reports notifications and invokes app actions`.

---

### Task 4: App — conectar eventos y ejecutar acciones

**Files:**
- Modify: `crates/isle-app/src/wayland.rs` (manejo de `SystemEvent::Notification` ~818, `push_notification` ~1341, bloque de `pending_*` ~945, construcción ~317)

**Interfaces:**
- Consumes: `SystemEvent::Notification {..}`, `NotificationGone`, `NotifyController::invoke` (Task 3); `PendingNotifAction`, `FileOp`, `IslandCommand::{NotificationGone, UpdateNotification}` (Task 2); `NotificationStore::insert(.., urls)` (Task 1); `ClipStore::push_captured`, `activate_clipboard_item` (`clipboard_wl.rs:126`, `wayland.rs:1465`).
- Produces: `fn run_notification_action(&mut self, record: NotificationRecord, action: PendingNotifAction, qh: &QueueHandle<Self>)`.

- [ ] **Step 1: Implementar el flujo de entrada.** `push_notification` recibe `urls`, `actions`, `server_id`, `replaces`. Si `replaces` y hay un registro en `state.recent_notifications` con ese `server_id`: actualizar texto (y la fila SQLite si hace falta, o dejarla) y aplicar `UpdateNotification`, sin aviso nuevo. Si no, `insert(.., &urls)`, copiar `actions`/`server_id` al registro y `PushNotification`. `NotificationGone(id)` → `IslandCommand::NotificationGone(id)`.
- [ ] **Step 2: Implementar `run_notification_action`**, llamado desde el bloque de `pending_*`:
  - `App` → `notify.invoke(server_id, key)` y `focus_notification_window(&record)`.
  - `File Copy` → leer el archivo si ≤ 12 MiB; `CapturedClip` con payloads según Global Constraints (`image/png|jpeg|webp` por extensión; `text/uri-list` = `"{url}\r\n"`); `push_captured` + `activate_clipboard_item`; `SystemEvent::InfoToast`-equivalente: `TriggerTransient(Info { title: "Copiado", failed, subtitle: nombre de archivo })`.
  - `File Open` → `setsid -f xdg-open <url>` (patrón de `OpenSettings` en `run_control`).
  - `File Folder` → llamada D-Bus `org.freedesktop.FileManager1` `/org/freedesktop/FileManager1` `ShowItems(as uris, s startup_id="")` en el runtime de tokio existente (vía `pipe_io`/controlador; o `setsid -f dbus-send --session ...` si no hay ruta async a mano — usar la más corta); si falla, `xdg-open` del directorio padre.
- [ ] **Step 3: Verificar** `cargo build --release && cargo test --workspace` → PASS.
- [ ] **Step 4: Prueba manual:** instalar (`install -Dm755 target/release/isle ~/.local/bin/isle && systemctl --user restart isle`), `notify-send -A default=Abrir -A x=Equis hola` (con `notify-send --wait` para ver que imprime la clave pulsada tras el clic en el botón en Task 5) y `spectacle -b -f -o /tmp/…/s.png`: el registro en `state.db` tiene `urls`.
- [ ] **Step 5: Commit** `feat(notifications): run app and file actions from the island`.

---

### Task 5: Render — fila de botones en el aviso y en el historial

**Files:**
- Modify: `crates/isle-app/src/renderer/compact.rs:684-` (aviso `TransientEvent::Notification`)
- Modify: `crates/isle-app/src/renderer/pages/notifications.rs:155-210` (tarjetas)
- Modify: `crates/isle-app/src/snapshot_tests.rs` (dos snapshots nuevos)

**Interfaces:**
- Consumes: `IslandState::transient_buttons()`, `notification_buttons(record, |p| Path::new(p).exists())`, `NotifButton` (Task 2); `draw_frosted_button` (`paint.rs:264`); `hits.cards` / `HitTarget`.

- [ ] **Step 1: Snapshots nuevos que fallan:** `transient-notification-hover` (aviso con 1 acción de app + archivo existente en el directorio temporal del test, puntero dentro) y `expanded-notifications-hover` (puntero sobre la primera tarjeta con botones). Seguir el patrón de `snapshot_tests.rs:357`.
- [ ] **Step 2: Ejecutar** el comando de snapshots que ya usa el proyecto (ver cabecera de `snapshot_tests.rs`) → FAIL (sin imagen de referencia / difiere).
- [ ] **Step 3: Implementar.**
  - Aviso: si `transient_buttons()` no está vacío, dibujar el contenido actual en los 52 px de arriba y una fila de botones frosted de 26 px de alto centrada debajo (gap 8, ancho por texto + 20 de padding); empujar un `HitTarget` por botón a los hit targets del modo transitorio.
  - Tarjeta: si está en hover y `notification_buttons` no está vacío, sustituir la línea de cuerpo por la fila de botones (alto 22) dentro de los 52 px; los `HitTarget` de botones van antes que el de `FocusNotification` para ganar el clic; la × se mantiene.
- [ ] **Step 4: Revisar las imágenes generadas a ojo**, aceptarlas y volver a ejecutar → PASS; `cargo test --workspace` → PASS.
- [ ] **Step 5: Prueba manual completa:** captura con el atajo de KDE → hover en el aviso → no se cierra, salen Copiar/Abrir/Carpeta → Copiar → pegar en otra app; repetir desde el historial; `notify-send --wait -A x=Equis hola` → clic en "Equis" imprime `x`.
- [ ] **Step 6: Commit** `feat(notifications): action buttons on the alert and history cards`.

---

### Task 6: Documentación

**Files:**
- Modify: `README.md:41`, `KDE_INTEGRATION.md:34`, `ROADMAP.md` (pendientes menores)

- [ ] **Step 1:** Describir en una o dos líneas: botones de app cuando isle es el servidor, Copiar/Abrir/Carpeta para archivos adjuntos, hover que pausa el aviso.
- [ ] **Step 2: Commit** `docs: notification actions`.
