# Guía de uso de isle

Todo lo que hace la isla y cómo se usa. En la terminal: `isle help` (o `isle help | less`).

## Lo esencial

| Quiero… | Hago… |
| :--- | :--- |
| Abrir la isla | Clic en la hora (píldora del centro), o `Meta+S` |
| Cerrarla | `Esc`, o clic en cualquier otro sitio |
| Ajustes rápidos (Wi-Fi, volumen…) | Clic en la píldora de la derecha |
| Anotar un recordatorio | `Meta+N`, escribir, `Enter` |
| Buscar algo que copié | `Meta+Mayús+V`, escribir, `Enter` |
| Copiar texto o un QR de la pantalla | `Meta+Mayús+T` y marcar la zona |
| Ver archivos recientes o guardados | `Meta+A` |
| Llevar archivos de un sitio a otro | Arrastrarlos a la hora y sacarlos después con `Meta+A` |
| Ir a la app de un aviso | Clic en el aviso |
| Silenciar el micrófono en una llamada | Clic en el micrófono de la píldora |
| Mandar algo al teléfono | Cursor sobre su tarjeta (portapapeles o archivos) → icono de teléfono |
| Encontrar el teléfono | Control → clic en el icono del teléfono |
| Bloquear, suspender, reiniciar o apagar | `Meta+S` → icono de apagado, abajo a la derecha |

El portapapeles también puede abrirse con `Meta+V`: quítaselo antes a Plasma y añádelo a isle.

Los atajos se cambian en Ajustes del sistema → Atajos → **isle**.

## Con el teclado

`Meta+S` abre la isla y la cierra. Con ella abierta:

| Tecla | Qué hace |
| :--- | :--- |
| `Tab`, `Mayús+Tab` | Pestaña siguiente o anterior |
| `Ctrl+1` … `Ctrl+7` | Ir a esa pestaña |
| Flechas | Pasar de un botón a otro (el elegido lleva un borde blanco) |
| `Enter` | Pulsarlo. En reiniciar y apagar, mantenlo |
| `Supr` | Quitar el aviso, recordatorio o tarjeta elegido |
| `Esc` | Volver atrás o cerrar |

En el portapapeles, `←` `→` eligen tarjeta y `↓` `↑` entran en los botones. En las listas, `↓` al final sigue bajando.

## Las píldoras

- **Centro:** fecha y hora. También enseña lo que está pasando: avisos, volumen, brillo, pomodoro, grabación, copias de archivos y permisos de los agentes.
- **Derecha (estado):** red, volumen, batería, No molestar, No suspender (una taza), cámara en uso (punto verde), memorias USB, idioma del teclado si tienes varios, y los iconos de las apps.
  - Clic en la píldora: abre Control.
  - Red: clic izquierdo abre la lista de redes; clic derecho abre Ajustes.
  - Iconos de apps: clic izquierdo las activa, clic derecho abre su menú.
  - Memoria USB: clic para **Abrir** o **Expulsar**.
  - Idioma del teclado: clic para pasar al siguiente.
- **Izquierda (escritorios y actividades):** solo si tienes más de uno. Clic para cambiar, rueda para pasar al siguiente.

Si una ventana tapa una píldora, esta se encoge hasta ser una línea en el borde; acerca el cursor y asoma. Con una app a pantalla completa se esconden, y al salir se resume lo que llegó.

## Control

| Botón | Qué hace |
| :--- | :--- |
| Wi-Fi | Clic en el icono para encender o apagar; clic en el resto (`›`) para ver y elegir redes |
| Bluetooth | Clic en el icono para encender o apagar; clic en el resto (`›`) para ver y conectar dispositivos |
| Luz nocturna | Pausarla o reanudarla |
| Energía | Cambiar de perfil |
| No molestar (luna) | Los avisos se guardan sin interrumpir (los urgentes y los recordatorios sí pasan) |
| No suspender (taza) | La pantalla y el equipo siguen despiertos hasta que lo apagues |

- **Clic derecho** en un botón abre su página de Ajustes (el de apagado, en cambio, programa el apagado).
- Volumen y brillo: arrastra la barra o usa la rueda encima. Clic en el altavoz para silenciar, y en el nombre de la salida («Altavoces ›») para cambiarla.

### Redes

Desde el botón **Wi-Fi** (`›`) en Control o el icono de red de la píldora derecha se abre la vista de **Redes**:

- Enciende o apaga el Wi-Fi, pulsa **Buscar** para refrescar las redes cercanas y usa la rueda o las flechas para moverte por la lista.
- Las redes guardadas y abiertas se conectan con un clic; las nuevas con clave muestran una barra abajo para escribirla (o pegarla con `Ctrl+V`), con botón **Ver** y `Enter` para conectar.
- En la conexión activa aparece **Desconectar**; en las guardadas, pasa el cursor para **Olvidar** el perfil. El icono de ajustes arriba a la derecha abre la configuración del sistema para redes empresariales o ajustes avanzados.

### Bluetooth

Desde el botón **Bluetooth** (`›`) en Control se abre la lista de dispositivos:

- Enciende o apaga el Bluetooth, pulsa **Buscar** para descubrir dispositivos cercanos (solo busca mientras la vista está abierta) y muévete con la rueda o las flechas.
- Un clic conecta un dispositivo guardado o empareja y conecta uno nuevo; en los conectados muestra su batería (si la reportan) y **Desconectar**.
- En los guardados, pasa el cursor para **Olvidar** el dispositivo. El icono de ajustes abre la configuración de Bluetooth del sistema.

### Apagar, reiniciar, suspender, bloquear

El icono de apagado está abajo a la derecha, junto a No molestar y No suspender. Al tocarlo, la fila se convierte en cuatro botones:

- **Bloquear** y **Suspender:** un clic.
- **Reiniciar** y **Apagar:** mantén pulsado un segundo, hasta que se cierre el anillo. Si sueltas antes no pasa nada. Las apps pueden preguntar por lo que no hayas guardado.
- **Programar el apagado:** clic derecho en el icono. Cada clic cambia entre 30 min, 1 h, 2 h y nunca; la fila de la batería muestra la hora. Un minuto antes avisa, con **Cancelar**. Se olvida si reinicias isle.

### Baterías

- **Equipo:** porcentaje y tiempo que queda (o que falta para llenarse). Avisa al 20, 10 y 5 %.
- **Al 80 % cargando** avisa de que ya puedes desenchufar. Si el portátil tiene puesto un límite de carga de 80 % o menos, para él solo y la fila dice «Límite de carga».
- **Teléfono, audífonos, mouse, teclado y mandos:** su carga sale bajo la del equipo cuando están conectados. Los inalámbricos avisan al 15 %.

### Apps que gastan demasiado

- **Procesador:** avisa si una app que no estás mirando usa un núcleo entero durante unos 5 minutos. En una terminal señala el programa, no la terminal.
- **Memoria:** avisa cuando queda menos del 8 % y dice qué app usa más.
- **Cerrar** la cierra como si pulsaras su ×, así que puede preguntar si guardar. Si está colgada: `Meta+Ctrl+Esc` y clic en su ventana.

**Disco casi lleno:** lo vigila KDE y su aviso sale en la isla, por defecto cuando queda menos del 5 %. Para que avise antes, por ejemplo al 10 %:

```bash
kwriteconfig6 --file freespacenotifierrc --group General --key minimumSpacePercentage 10
```

## Notificaciones

- **Clic en un aviso:** te lleva a su origen. Primero prueba la acción de la app, luego su ventana, luego abrir la app; si no hay nada de eso, muestra el texto completo.
- **Cursor encima:** el aviso no se va y aparecen sus botones: los de la app, **Responder** si lo permite, y con archivos **Copiar**, **Abrir** o **Carpeta**. Las capturas añaden **Editar** y **Borrar** (a la papelera).
- **Reloj junto a la ×:** posponerlo 10 min, 1 h o hasta mañana a las 9:00. Vuelve aunque reinicies.
- **×:** descartarlo. **Borrar:** vaciar la lista. **Luna:** No molestar. **Rueda:** bajar por la lista.
- Los **urgentes** se quedan hasta que los atiendas. Tres o más seguidos se juntan en uno («4 nuevas»).
- Se guardan los últimos 50.
- Si una app no manda avisos pero su ventana pide atención, también sale aquí.

## Reuniones

Cuando una app usa el micrófono o la cámara, la píldora dice cuál es y cuánto llevas («Meet 12 min»), y la isla se calla. Al abrirla sale primero la pestaña **Llamada**:

| Botón | Qué hace |
| :--- | :--- |
| Silenciar | Apagar el micrófono, o volver a activarlo |
| Dejar de compartir | Cortar la pantalla compartida (solo sale mientras la compartes) |
| Ir a la llamada | Traer su ventana. Si cambiaste de pestaña en el navegador, la pestaña la eliges tú |
| Altavoces, audífonos… | Pasar el sonido a la siguiente salida (si hay varias) |
| N avisos | Ver los que están esperando |

Reconoce Meet, Teams, Zoom, Jitsi, WhatsApp, Discord, Slack y Webex por el título de la ventana; si no, muestra el nombre de la app. De Meet y Jitsi también dice el nombre o código de la reunión. El tiempo cuenta desde que se abre el micrófono, y sigue si vuelves a la misma reunión de Meet o Jitsi antes de 30 min.

- **Avisos:** se guardan sin salir. Al terminar verás cuántos llegaron («3 nuevas»). Los urgentes, los recordatorios y las llamadas del teléfono sí pasan.
- **Micrófono:** el botón de la píldora lo silencia y lo reactiva. En rojo y tachado, nadie te oye. Silencia el micrófono del equipo, así que sigue en silencio al colgar hasta que lo reactives.
- **Cámara:** sale en verde junto al micrófono.
- **Pantalla compartida:** la isla avisa al empezar y al terminar, con un monitor naranja en la píldora mientras dure. Los avisos no salen, así que nadie los ve. No detecta que compartas solo una pestaña del navegador: eso no pasa por Plasma, y lo indica el propio navegador.
- **Agentes de IA:** mientras dure, sus permisos se contestan en la terminal.
- OBS abierto (aunque capture la pantalla) no cuenta como reunión hasta que grabas.
- Para que los avisos salgan también en reuniones: `quiet_in_meetings = false` en `[notifications]`.

## Teléfono

Funciona con **KDE Connect**: instálalo en el equipo y en el teléfono, y vincúlalos con los dos en la misma red. Si el teléfono no está conectado, sus botones no aparecen.

| Quiero… | Hago… |
| :--- | :--- |
| Mandarle un texto | Copiarlo, `Meta+Mayús+V` y, en la tarjeta, el icono de teléfono. Queda en su portapapeles |
| Mandarle un enlace | Igual. Se abre allí |
| Mandarle una imagen o archivos | Igual, o desde `Meta+A` |
| Hacerlo sonar | Control → clic en el icono del teléfono. Suena aunque esté en silencio |
| Silenciar una llamada | **Silenciar llamada**, en el aviso que sale con el nombre o número. El aviso se va cuando deja de sonar |
| Contestar un mensaje | Cursor sobre el aviso → **Responder**, escribir y `Enter` |
| Pasar diapositivas | En el teléfono: KDE Connect → **Control de presentaciones** |
| Pegar en el teléfono lo que copio aquí | Nada: KDE Connect lo comparte solo |
| Pegar aquí lo que copio en el teléfono | En el teléfono: KDE Connect → **Enviar portapapeles** (Android no deja hacerlo solo) |

**Permisos en el teléfono:** en KDE Connect, entra en el equipo y acepta los que pida: teléfono y contactos para las llamadas, y acceso a notificaciones para los mensajes.

**Si no llegan los mensajes:** en Ajustes del sistema → KDE Connect → tu teléfono, activa **Recibir notificaciones**. Llegarán las de todas las apps; en el teléfono, en los ajustes de ese complemento, eliges cuáles.

## Recordatorios

Escribe como hablas; a la derecha se ve qué entendió antes de guardar.

| Escribes | Suena |
| :--- | :--- |
| `llamar al banco 17:30` | Hoy a las 17:30, o mañana si ya pasó |
| `cena a las 8` | La próxima vez que sean las 8, mañana o tarde, en horas normales |
| `en 20 min sacar la pasta` | Dentro de 20 minutos |
| `pausa en media hora` | Dentro de 30 minutos |
| `cita mañana a las 8` | Mañana a las 8:00 |
| `pan mañana por la tarde` | Mañana a las 17:00 |
| `dentista el viernes 16:00` | El viernes |
| `regalo el 24/12` | Ese día a las 9:00 |
| `agua cada 2 horas` | Se repite |
| `vitaminas cada día a las 8` | Todos los días |
| `gimnasio cada lunes y jueves 19:00` | Esos días |
| `bus de lunes a viernes 7:15` | Entre semana |
| `renta cada mes el 1` | Cada mes |
| `comprar pan` | Sin hora: solo queda en la lista |

- **Rápido:** `Meta+N` desde cualquier app; `Enter` guarda y cierra, `Esc` cancela. Desde la terminal: `isle add "llamar al banco 17:30"`.
- **Al sonar:** atraviesa No molestar y se queda hasta que elijas **Hecho**, **10 min**, **1 h** o **Mañana**. Si el equipo estaba apagado, suena al encenderlo.
- **En la lista:** clic en el círculo para marcarlo hecho; los que se repiten pasan a la siguiente fecha. Rueda para ver más.

## Portapapeles

Guarda lo que copias: textos, imágenes y archivos. Si cierras la app de la que copiaste, sigue ahí para pegarlo.

- **Clic en una tarjeta:** vuelve a copiarla. Después pega con `Ctrl+V`.
- **Buscar:** abre la pestaña y escribe; no hace falta tocar el campo. Da igual poner acentos o no. `←` `→` eligen tarjeta, `Enter` la copia y `Esc` borra la búsqueda.
- **Rueda:** ver más tarjetas. Los iconos filtran por texto, imágenes o archivos.

Con el cursor sobre una tarjeta salen sus botones:

| Botón | Sale en | Qué hace |
| :--- | :--- | :--- |
| Chincheta | Todo | **Fijar:** no se borra nunca, ni al reiniciar ni al vaciar. Están en **Fijados** |
| Flecha hacia fuera | Enlaces | Abrir en el navegador |
| Carpeta | Archivos | Mostrarlo en su carpeta |
| QR | Textos de hasta 280 letras y enlaces | Mostrar un código para leerlo con el teléfono |
| Aa | Imágenes | Copiar el texto, o el código QR, que haya en ella |
| Teléfono | Todo, con el teléfono conectado | Enviárselo |
| Papelera | Todo | Quitar esa tarjeta |

- Un color copiado (`#22AAFF`, `rgb(34, 170, 255)`) se ve en la propia tarjeta.
- **Copiar de la pantalla:** `Meta+Mayús+T`, el botón de las esquinas o `isle scan`. Marca una zona y confirma con `Enter`; si hay un QR copia lo que dice (y si es un enlace, el aviso lo abre); si no, copia el texto.
- **Papelera de arriba:** vacía todo menos lo fijado; pide confirmar con otro clic.
- **Privado:** lo no fijado vive solo en memoria y se pierde al reiniciar. Lo que los gestores de contraseñas marcan como secreto no se guarda. Lo fijado queda en tu disco sin cifrar, en un archivo que solo tú puedes leer: no fijes contraseñas.

Necesita `tesseract` (texto), `zbar` y `qrencode` (códigos):

```bash
sudo pacman -S tesseract tesseract-data-spa tesseract-data-eng zbar qrencode
```

## Archivos

`Meta+A`, o la sección **Archivos** del portapapeles. Primero sale la bandeja y luego tus 12 últimas descargas, capturas e imágenes.

**La bandeja** sirve para llevar archivos sin tener dos ventanas a la vista:

1. Arrastra uno o varios hasta la hora. La isla se abre; suéltalos dentro.
2. Ve a donde los quieras, pulsa `Meta+A` y arrastra la tarjeta hasta allí. **Llevar los N** los arrastra todos juntos (con un clic, los copia).
3. El explorador pregunta si mover o copiar. Al soltarlos salen de la bandeja.

La bandeja solo recuerda dónde están: no copia ni mueve nada por su cuenta, y sigue ahí al reiniciar.

- **Clic** en una tarjeta abre el archivo. **Arrastrarla** lo lleva a otra app; vale también para los recientes.
- Con el cursor encima: guardar en la bandeja (o × para sacarlo), copiar, mostrar en su carpeta y enviar al teléfono.
- Escribe para buscar por nombre. La papelera de arriba vacía la bandeja, sin borrar los archivos.


- **Copias** de Dolphin y skwir: se ve el progreso en la píldora y avisa al terminar las de más de 5 s. Con Dolphin además se pueden pausar y cancelar; skwir solo publica el porcentaje.
- **Descargas** de Chrome y Firefox: aviso al terminar, con **Abrir** y **Carpeta**.

## Temporizador, calendario y grabación

- **Temporizador (pomodoro):** iniciar, pausar y reiniciar; con − y + cambias los minutos de trabajo y de descanso.
- **Calendario:** navega por meses. Muestra los eventos de los `.ics` que pongas en `~/.local/share/isle/`.
- **Grabación (botón rojo):** graba con OBS si está abierto, o con `gpu-screen-recorder`. Mientras graba, la píldora tiene pausa y parar.

## Agentes de IA

```bash
isle hooks install    # Claude Code, Codex y Antigravity (los que tengas)
isle hooks remove     # quitarlo
```

- **Claude Code y Codex:** cuando piden permiso, la isla muestra el comando con **Permitir**, **Denegar** e **Ir a la terminal**. Si es largo, baja con la rueda hasta el final para que aparezca Permitir. Si no contestas en 110 s, decide la terminal: nunca se aprueba solo.
- **Antigravity:** avisa; se contesta en su terminal.
- Clic en cualquier aviso lleva a la terminal de esa sesión.
- **Al instalar Codex:** ábrelo una vez, ejecuta `isle hooks install` y, dentro de Codex, escribe `/hooks` y acepta los de isle.
- **Pestaña Uso:** cuánto llevas gastado de Claude, ChatGPT y Antigravity y cuándo se reinicia. Rueda para cambiar de plan.

## Comandos largos

```bash
isle shell install    # fish y zsh
isle shell remove
```

Si un comando tarda 30 s o más y no estás mirando su terminal, avisa al terminar. Clic para volver a ella.

## Comandos

| Comando | Qué hace |
| :--- | :--- |
| `isle help` | Esta guía |
| `isle open PESTAÑA` | Abre o cierra `control`, `notifications`, `timer`, `reminders`, `clipboard`, `files`, `calendar` o `usage` |
| `isle add "TEXTO"` | Nuevo recordatorio |
| `isle scan` | Copiar texto o QR de una zona |
| `isle notify "TÍTULO" "MENSAJE"` | Mandar un aviso (`--app NOMBRE` opcional) |
| `isle hooks install` / `remove` | Agentes de IA |
| `isle shell install` / `remove` | Avisos de comandos largos |

Para ponerle un atajo a cualquiera: Ajustes del sistema → Atajos → Añadir nuevo → Orden.

## Configuración

`~/.config/isle/config.toml`. Se aplica al guardar, sin reiniciar (salvo donde se indica).

| Opción | Para qué |
| :--- | :--- |
| `[general] window_mode` | `"dodge"`: las píldoras se apartan de las ventanas. `"panel"`: franja fija arriba |
| `[general] idle_mode` | `"pill"` siempre visible, `"autohide"` escondida |
| `[general] expand_on_hover` | Abrir al pasar el cursor, sin clic |
| `[position] anchor`, `offset_x`, `offset_y` | Dónde se coloca |
| `[theme] preset` | `"punchi"`, `"glass"`, `"obsidian"` o `"custom"` |
| `[modules]` | Encender o apagar cada parte |
| `[notifications] attention_exclude` | Apps cuyas ventanas no deben avisar |
| `[notifications] heavy_apps` | Avisos de apps que gastan demasiado |
| `[notifications] quiet_in_meetings` | Callar los avisos con el micrófono o la cámara en uso |
| `[notifications] downloads` | Avisos de descargas (al reiniciar isle) |
| `[status_pill] tray_hidden` | Iconos de apps que no quieres ver |
| `[recorder] backend` | Con qué se graba |

## Si algo falla

```bash
systemctl --user restart isle        # reiniciarla
systemctl --user status isle         # ver si está corriendo
journalctl --user -u isle -n 50      # qué ha pasado
```

- Recordatorios, historial y lo fijado están en `~/.local/share/isle/state.db`.
- Actualizar tras cambiar el código: `packaging/install.sh` y reiniciarla.
- Volver al panel de Plasma: `scripts/panel.sh restore`, desde la carpeta del proyecto.
