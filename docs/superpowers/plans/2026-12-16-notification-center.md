# Centro de notificaciones (entrega 1) — plan de implementación

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Tocar una notificación lleva siempre a su origen, y urgencia, cierre, imágenes, enlaces y respuesta funcionan.

**Architecture:** `notify_server.rs` convierte `Notify` en un `NotificationRecord` completo y emite las señales. `isle-core` decide qué mostrar y deja acciones en `pending_*`. `wayland.rs` las ejecuta (ventana, token, lanzar app).

**Tech Stack:** Rust, zbus 5, smithay-client-toolkit 0.19, tiny-skia, `image` (ya en el workspace).

**Spec:** `docs/superpowers/specs/2026-12-16-notification-center-design.md` (solo «Entrega 1»)

## Global Constraints

- Sin dependencias nuevas ni trabajo en reposo.
- Capacidades: `body`, `body-markup`, `actions`, `body-hyperlinks`, `inline-reply`, `icon-static`, `persistence`.
- `expire_timeout` positivo: entre 3 y 15 s; `-1` y `0`: 4,5 s. `urgency=2` no caduca.
- Imágenes de más de 16 MiB se ignoran; solo se guarda una miniatura, en memoria.
- Token: espera máxima de 200 ms. App: `gtk-launch <entry>`, sin shell.
- Textos: `Responder`, `Abrir enlace`.
- CI: `cargo fmt --check`, `clippy -D warnings`, `cargo test`.

## Review Focus

1. `image-data` con dimensiones o `rowstride` falsos: se ignora sin pánico → Task 1.
2. `desktop_entry` con `/`, espacios o guion inicial: no se lanza → Task 3.
3. Progreso que cambia cada segundo: no reabre el aviso → Task 2.
4. La app muere mientras se escribe la respuesta: se cierra el campo, no se envía → Task 5.
5. Un aviso normal llega sobre uno urgente: el urgente vuelve al acabar → Task 2.

---

### Task 1: Servidor completo

**Files:** Modify `isle-core/src/state.rs` (`NotificationRecord`), `isle-integrations/src/{events,notify_server,power}.rs`, `isle-app/src/wayland.rs`.

**Interfaces — Produces:**
- `NotificationRecord` añade `urgent: bool`, `timeout: Option<Duration>`, `progress: bool`, `link: Option<String>`, `icon: TrayIcon`, `image: TrayIcon`, `reply_placeholder: Option<String>`, `sender_pid: Option<u32>`. `TrayIcon: Default` (`None`).
- `SystemEvent::Notification { record: Box<NotificationRecord>, replaces: bool }`
- `NotifyController::{invoke(u32, String, Option<String>), reply(u32, String), close(u32)}`
- `fn first_link(&str) -> Option<String>`, `fn parse_image_data(&HashMap<String, OwnedValue>) -> TrayIcon`, `fn alert_timeout(i32) -> Option<Duration>`

- [ ] Tests: `first_link` saca `https` de `<a href>` y de texto, y rechaza `javascript:`; `alert_timeout(1)=3 s`, `(60000)=15 s`, `(-1)=(0)=None`; `parse_image_data` válida, y `None` con `rowstride` corto, dimensiones negativas o datos cortos.
- [ ] Tests ignorados (bus privado): `close` emite razón 2; `reply` emite `NotificationReplied`; `ActivationToken` llega antes que `ActionInvoked`.
- [ ] Implementar y ejecutar `cargo test -p isle-integrations` → PASS; los de bus con `dbus-run-session`.

### Task 2: Reglas de aviso

**Files:** Modify `isle-core/src/state.rs`.

**Interfaces — Produces:** `pending_notif_close: Vec<u32>`; `fn is_progress_update(old, new) -> bool`.

- [ ] Tests: un urgente avisa con No molestar y sigue tras 1 h; un aviso normal encima de un urgente devuelve el urgente al caducar; un reemplazo con texto nuevo vuelve a avisar y uno de progreso no; descartar y borrar llenan `pending_notif_close`; `NotificationGone` retira el aviso urgente.
- [ ] Implementar; `cargo test -p isle-core` → PASS.

### Task 3: El clic siempre llega

**Files:** Modify `isle-app/src/{windows,wayland}.rs`, `isle-core/src/state.rs`.

**Interfaces — Produces:** `fn valid_desktop_entry(&str) -> Option<&str>`; `fn window_rank(pid, record_pid, score) -> u8`; `TrackedWindow.{pid, last_active}`; `IslandCommand::ShowNotification(i64)`; `IslandState.notif_open: Option<i64>`.

- [ ] Tests: el PID gana a la puntuación; `valid_desktop_entry` rechaza `../x`, `-x`, `a b` y quita `.desktop`; tocar «N nuevas» abre Notificaciones; `ShowNotification` abre esa tarjeta.
- [ ] Implementar ventana → `gtk-launch` → `ShowNotification`, y el token con `xdg_activation_v1`.

### Task 4: Información a la vista

**Files:** Modify `isle-core/src/state.rs`, `isle-app/src/renderer/{compact.rs,pages/notifications.rs}`, `snapshot_tests.rs`.

**Interfaces — Produces:** `fn wrap_words(&str, max_chars: usize, max_lines: usize) -> Vec<String>`; `HitAction::NotificationLink(i64)`.

- [ ] Tests: `wrap_words` respeta límites, parte palabras largas y marca el recorte con `…`; «Abrir enlace» aparece si hay `link`.
- [ ] Implementar icono, miniatura, cuerpo completo y tarjeta abierta. Snapshots revisados a ojo.

### Task 5: Responder en línea

**Files:** Modify `isle-core/src/state.rs`, `isle-app/src/{wayland.rs,renderer/compact.rs}`.

**Interfaces — Produces:** `IslandState.reply: Option<(i64, String)>`; `PendingNotifAction::Reply { server_id, text }`; `HitAction::NotificationReply(i64)`.

- [ ] Tests: escribir e Intro produce `Reply`; vacío no envía; Esc cancela sin enviar; `NotificationGone` cierra el campo.
- [ ] Implementar, pidiendo el teclado solo mientras se escribe.

### Task 6: Verificación

- [ ] `cargo fmt --check`, `clippy -D warnings`, `cargo test --workspace`, pruebas de bus privado y snapshots.
- [ ] Instalar, probar en vivo y comparar `scripts/bench.sh` antes y después. Actualizar README y ROADMAP.
