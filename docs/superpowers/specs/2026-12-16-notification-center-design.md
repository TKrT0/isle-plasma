# Notificaciones completas y permisos de agentes — diseño

## Intención

isle sustituye a Plasma de forma permanente: es el único centro de notificaciones. Tocar una
notificación debe llevar siempre a lo que la originó, y ningún caso debe quedar a medias.
Con Claude Code, Codex y Antigravity (agy), además, se debe poder responder al permiso desde
la isla.

## Estado actual

- El clic ya invoca la acción `default` o enfoca una ventana (`FocusNotification`), pero:
  - sin acción ni ventana no pasa nada (`focus_notification_window` solo deja un `debug!`);
  - con varias ventanas de la misma app gana la de clave más alta, no la que envió el aviso;
  - no se entrega `ActivationToken`, así que una app puede no lograr ponerse al frente.
- Los avisos de agentes (`agents.rs` → `isle.sock`) no llevan origen: el clic solo abre la isla.
- `UpdateNotification` (`replaces_id`) cambia el texto sin volver a avisar.
- `notify` ignora `urgency`, `app_icon`, imágenes y `expire_timeout`.
- Descartar o borrar no emite `NotificationClosed`.
- Los enlaces del cuerpo se pierden al limpiar el marcado.

## Objetivos

### Entrega 1: notificaciones

1. **El clic siempre lleva a algún sitio.** En este orden:
   1. acción `default`, si la app sigue viva, precedida de `ActivationToken`; además se enfoca
      su ventana si existe, como hoy;
   2. la ventana que corresponde;
   3. abrir la app por su `desktop_entry`;
   4. abrir la isla en Notificaciones, con el texto completo de esa tarjeta.

   Tras invocar `default` no se lanza la app: podría abrirse dos veces.
2. **La ventana correcta.** Primero por PID de quien envió el aviso, luego por la puntuación
   actual de `match_score`. En caso de empate, la ventana usada más recientemente.
3. **«N nuevas»** abre la pestaña Notificaciones.
4. **Avisos fiables:**
   - Un reemplazo con texto distinto vuelve a avisar si el aviso anterior ya no se ve.
   - No vuelve a avisar si es progreso: lleva el hint `value` o solo cambian los dígitos.
   - `urgency=2` atraviesa No molestar y permanece hasta que se atienda o la app lo cierre.
     En pantalla completa se encola como hoy y se muestra al salir.
   - Un `expire_timeout` positivo se respeta entre 3 y 15 s. Con `-1` o `0`, la duración actual.
   - Descartar una tarjeta o borrar todo emite `NotificationClosed(id, 2)` para las vivas.
5. **Más información a la vista:** icono real de la app, miniatura de la imagen, cuerpo completo
   al pasar el cursor y botón «Abrir enlace» para el primer enlace `http(s)`.
6. **Responder en línea** si la app ofrece la acción `inline-reply`. Intro envía, Esc cancela.

### Entrega 2: agentes

1. Tocar el aviso enfoca la ventana de la terminal de esa sesión.
2. El aviso de permiso muestra el agente, el proyecto y el comando o archivo completo, con
   **Permitir**, **Denegar** e **Ir a la terminal** (Claude Code y Codex, `PermissionRequest`).
3. agy solo avisa cuando de verdad pide permiso, y al tocar lleva a su terminal. Sin botones.

## No objetivos

- Sonidos, progreso de copias de archivos (`kuiserver`) y otras mejoras de la isla.
- Enfocar la pestaña exacta de kitty: exige activar su control remoto.
- Reglas permanentes desde la isla, o responder a preguntas y planes de los agentes
  (`AskUserQuestion`, `ExitPlanMode`): en esos casos solo se ofrece ir a la terminal.

## Lo que sería un fracaso

- Aprobar algo sin un clic explícito en Permitir.
- Dejar un agente bloqueado porque isle se cerró, se reinició o falló.
- Un botón que no hace nada.
- Wakeups o consumo en reposo. Sigue vigente el principio rector del roadmap.

## Enfoques considerados

**Permisos de agy** (decidido por el usuario: B, cambiado durante la construcción)

- **A — Preguntar desde la isla antes de comandos y cambios.** agy no tiene un evento de «voy a
  pedir permiso»: en su modo Auto se preguntaría por cosas que hace sin consultar.
- **B — Solo avisar e ir a la terminal (elegido).** Sin preguntas de más, pero sin botones en agy.
  Su ajuste `notifications` hace que la terminal avise cuando espera una confirmación.

**Cómo se conecta el permiso** (decisión mía)

- **A — El hook espera la respuesta en `isle.sock` (elegido).** Reutiliza lo que hay. Si el
  socket se cierra, no hay decisión y la terminal pregunta como siempre.
- **B — Simular teclas en la terminal.** Frágil, y podría aprobar algo distinto. Descartado.

## Diseño

### Servidor de notificaciones

- Capacidades nuevas: `body-hyperlinks`, `inline-reply`, `icon-static`, `persistence`.
- `Notify` pasa también urgencia, duración, `value`, enlaces, icono, imagen (`image-data`,
  `image-path`), texto del campo de respuesta (`x-kde-reply-placeholder-text`) y PID del
  remitente (`GetConnectionUnixProcessID`).
- Señales nuevas: `ActivationToken(id, token)` antes de `ActionInvoked`, y
  `NotificationReplied(id, texto)`.
- Comandos nuevos del controlador: cerrar y responder.
- Las imágenes se validan (dimensiones, `rowstride` y longitud) y se reducen al recibirlas.
  Las que superen 16 MiB se ignoran. Solo se guarda la miniatura, en memoria.

### Foco y apertura

- El token se pide con `xdg_activation_v1` usando el serial del clic. Si no llega en 200 ms se
  continúa sin él.
- `TrackedWindow` guarda el PID (`pid_changed`) y cuándo estuvo activa por última vez.
- La app se abre con `gtk-launch <desktop_entry>`, sin pasar por una shell y con el nombre
  validado. Si falla, se pasa al último recurso.

### Protocolo de agentes

- El hook añade a la petición el identificador de sesión, sus PID antecesores (leídos de
  `/proc`) y, si es un permiso, la herramienta y el comando o archivo.
- Al escribir a Claude Code (`UserPromptSubmit`, sin enviar el texto), isle recuerda la ventana
  activa como la de esa sesión: un mismo proceso de kitty puede tener varias ventanas.
- Si no la conoce, compara los PID antecesores con los de las ventanas. Si no coincide ninguno (por
  ejemplo, dentro de tmux), usa cualquier terminal al frente para decidir si interviene, y al
  tocar enfoca la terminal usada más recientemente.
- En un permiso, la conexión queda abierta hasta recibir `allow`, `deny` o nada. La espera vive
  en el bucle de eventos, sin sondeo ni bloquear la interfaz.
- Respuestas:

| Agente | Permitir | Denegar | Sin decisión |
|---|---|---|---|
| Claude Code, Codex | `decision.behavior: "allow"` | `"deny"` con mensaje | `{}` |

- Se devuelve «sin decisión» cuando:
  - la terminal de la sesión está al frente o pasa a estarlo;
  - se pulsa Ir a la terminal o se toca el cuerpo;
  - se descarta el aviso;
  - No molestar o la pantalla completa impiden mostrarlo;
  - pasan 110 s (el hook se instala con `timeout` de 120 s);
  - isle no responde o se cierra.
- Si el agente cierra la conexión, el aviso se retira. Claude Code no la cierra al contestar en
  la terminal, así que también se retira cuando la sesión termina su turno o recibe un mensaje.
- Varias peticiones se muestran de una en una, con «1 de N».
- `isle hooks install` añade los eventos nuevos, con sus tiempos, y conserva los hooks ajenos.

### Avisos duplicados

Claude Code avisa por su hook y también a través de kitty. Se descarta el de kitty si nombra a
un agente cuyo hook ya ha avisado, salvo la confirmación de agy, que no tiene hook. El `permission_prompt` de Claude se ignora si la
misma sesión ya mostró esa petición.

### Aviso de permiso

- Los tres botones se ven siempre, sin pasar el cursor, y el aviso no caduca con los 4,5 s.
- Ignora clics en los botones durante los primeros 500 ms, para no aprobar por accidente.
- El comando se muestra literal, con los caracteres de control visibles. Si no cabe, se recorta
  con una marca clara y **Permitir se oculta** hasta desplegar el texto completo.

## Pruebas

- `state.rs`: orden de destinos del clic, urgentes con No molestar, reaviso frente a progreso,
  «N nuevas», margen de 500 ms, cola de permisos y Permitir oculto con texto recortado.
- `windows.rs`: gana el PID y, en empate, la ventana más reciente.
- `notify_server.rs` (bus privado): cierre al descartar, respuesta, token antes de la acción e
  `image-data` malformada.
- `agents.rs`: salida exacta por agente, instalación repetible y que `{}` sea la salida ante
  cualquier fallo.
- Snapshots: icono, miniatura, texto completo, respuesta y permiso.
- En vivo: kitty con dos ventanas, Chrome, una app en bandeja, Claude Code y agy. **Codex no está
  instalado**, así que solo tendrá pruebas automáticas.
- `scripts/bench.sh` antes y después.

## Comprobado al construir

- Claude Code 2.1.350 aplica la decisión en la sesión interactiva; su diálogo se muestra a la vez.
- KWin acepta el token pedido desde una superficie `layer-shell`.
- KWin no quita el foco a una superficie que deja de aceptar teclado: al cerrarse, la isla activa
  la última ventana usada.
- Codex no está instalado: su parte solo tiene pruebas automáticas.
