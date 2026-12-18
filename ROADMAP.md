# Roadmap y Decisiones Cerradas — Isle Plasma

Registro completo de fases completadas y siguientes pasos para **`isle-plasma`** (`https://github.com/TKrT0/isle-plasma`), armonizado con **Punchi Dock** sobre KDE Plasma 6.8 (Wayland).

---

## Decisiones cerradas

0. **Principio rector absoluto — Optimización y rendimiento primero:** **La optimización y el rendimiento van siempre primero sobre todas las cosas.** Toda nueva característica debe cumplir 0 polling/wakeups en reposo, mínimo CPU/RAM, cachés antes que recomputación, carga condicional según `config.modules` y verificación de métricas reales en vivo tras compilar.
1. **Repositorio y binario:** Repo público **`TKrT0/isle-plasma`** (para evitar conflictos de nombre con [`zickrian/isle`](https://github.com/zickrian/isle)); binario local `~/.local/bin/isle` (`lto = "thin"`, `strip`, `panic = "abort"`, `-C target-cpu=native`; tamaño en las [métricas](./README.md#rendimiento)) gestionado por `systemd --user` (`plasma-workspace.target`, `Nice=5`, `RUST_LOG=warn`).
2. **Stack UI (100% Rust puro):** `smithay-client-toolkit` (SCTK) + `tiny-skia` + `cosmic-text` (`wl_shm` + `wp_fractional_scale_v1` + `wp_viewport` + `ext_background_effect_manager_v1`).
3. **Estética 1:1 `zickrian/isle` + `preset = "punchi"`:**
   - Isla expandida `600×216` (`r=32`), alertas *Peek* `50px` (`r=25`), resortes `155/18` y `155/25`, borde especular de cristal y botones *frosted* iluminados desde arriba.
   - Armonizado por defecto con `~/.config/punchi-dock-quickshell.json`, paleta de wallpaper de Plasma (con caché por `(path, mtime)`) y `~/.config/kdeglobals`, todo editable en `~/.config/isle/config.toml`.
4. **Reglas de UX fijadas:**
   - **Sin** scroll/clic de volumen o brillo sobre la cápsula compacta.
   - OSD nativo de Plasma desactivado (`~/.config/plasmarc` → `[OSD] Enabled=false`) mientras `isle` intercepta `org.kde.osdService` incluso al 0 % y 100 %.
   - OBS en reposo no muestra micro ni pulso; al iniciar grabación se activa la cápsula *Recording* con pulso rojo, estado de micro, cronómetro, Pausa y Stop.
   - **Arquitectura v2 (Opción A):** Un solo binario Rust (`isle`) con **Control Center dentro de la pill central** y una **segunda mini-pill lateral opcional** para Actividades y Escritorios Virtuales de KDE (momento en el que se retirará el panel superior de Plasma).
   - **Multimedia / Letras:** Se mantienen en **Punchi Dock** por ahora.

---

## Fases completadas (Fases 0–6) ✅

- **Fase 0 — Scaffolding y Tema Universal ✅:** Cargo workspace (`isle-core`, `isle-integrations`, `isle-app`), `config.toml` con hot-reload seguro, motor *spring* y empaquetado (`isle.service`, `install.sh`, `PKGBUILD`).
- **Fase 1 — MVP Wayland + KWin ✅:** `zwlr_layer_shell_v1` con `ignore_panels = true`, `set_input_region` dinámico, blur KWin `ext_background_effect_manager_v1`, HiDPI fraccional, colapso por `Esc` y clic fuera.
- **Fase 2 — OSD de Sistema + Fullscreen ✅:** PipeWire volumen/micro, `BecomeMonitor` en `org.kde.osdService` (0 % / 100 %), PowerDevil brillo, UPower batería y auto-ocultado en fullscreen.
- **Fase 3 — Notificaciones y Portapapeles ✅:** Monitor Mode de `org.freedesktop.Notifications` + *Clipboard Shelf* nativo Wayland (`ext-data-control-v1`: imágenes, archivos, texto, filtro de contraseñas) + semilla Klipper + limpieza segura en 2 clics.
- **Fase 4 — Productividad y Refactor Visual 1:1 ✅:** Pomodoro con steppers `Work`/`Break`, Recordatorios SQLite inline, Calendario navegable + `.ics`, refactor visual 1:1 `zickrian/isle` y autoarranque `systemd --user`.
- **Fase 5 — Micrófono Inteligente + Uso de Agy (`Usage`) + Animaciones Suaves ✅:** Detección real de mute de micro (`Facility::Source` + `osdService` + filtro `*.monitor`), pulsos de respiración suave (cargando / micro / grabación), *cross-fade*, copiado rápido de región activa, caché de wallpaper y pestaña **`Usage`** con `agy --print /usage`.
- **Fase 6 — Grabación de Pantalla Unificada ✅:** Cliente nativo **OBS WebSocket v5** (grabación, pausa, streaming, Replay Buffer y mute interno de micro OBS) + lanzador **`gpu-screen-recorder`** / fallback **`spectacle`** + botón rápido en header y cápsula compacta *Recording* con Pausa/Stop de 1 clic.
- **Fase 6.5 — Optimización Profunda de Rendimiento y Eficiencia ✅:**
  - **Renderizador:** caché de cápsula base, caché de glifos rasterizados (256 entradas), caché de los 20 iconos vectoriales, `FontSystem` ligero vía `fc-match`, cero clonaciones de `theme`/listas por frame (`UiHits`) y limpieza/daño incremental por rectángulo sucio + slot SHM.
  - **Bucle y KWin:** `event_loop.dispatch(None)`, temporizador adaptativo exacto (sin 1 Hz en `Expanded` ocioso), filtro de `PointerMove` solo al cambiar el objetivo hover, blur cuantizado a pasos de 4 px durante morphs y debounce *trailing-edge* de 300 ms con comparación `Config`/`ResolvedTheme`.
  - **Integraciones y sistema:** `isle-audio` bloqueante (`0 wakeups/s`), runtime Tokio single-thread unificado (`isle-runtime`, 5 hilos totales), backoff exponencial OBS (`3s → 20s`), portapapeles con tope global `24 MiB` + pipes asíncronos con timeout de 2 s + Klipper `seed_only`, monitores condicionados a `config.modules`, SQLite en modo **WAL** + `prepare_cached`, `config.toml` en `0600` y perfil release optimizado (`RSS 30,2 → 18,9 MB`, `PSS 12,6 MB`, arranque `4,6 % → 0,7 % CPU`, interacción `27–32 % → ~0,3 % CPU`).

---

- **Fase 6.6 — Preparación para Fases 7–8 ✅:**
  - Orbe de carga / micrófono que respira 8 s y luego queda quieto (antes redibujaba a 20 Hz mientras durase la carga o la llamada).
  - Clippy a cero avisos, `rustfmt` y CI de GitHub Actions (`fmt`, `clippy -D warnings`, `test`).
  - Pruebas visuales con imágenes de referencia y reloj congelable (`isle_core::clock`).
  - `renderer.rs` (4k líneas) dividido en `renderer/` y estado por superficie en `surface.rs` (`IslandSurface`), listo para la mini-pill.
  - `scripts/bench.sh` para medir CPU, wakeups y memoria; cifras centralizadas en el README.

- **Fase 7 — Notificaciones v2 y Apps Silenciosas ✅:**
  - Historial persistente (SQLite, últimas 50), No Molestar persistente, descartar por tarjeta, scroll y clic para enfocar la ventana de la app (`org_kde_plasma_window::set_state`).
  - Ventanas que piden atención (`DEMANDS_ATTENTION`) como notificaciones, con debounce de 30 s, exclusiones y sin duplicar una notificación real de la misma app.
  - CLI `isle notify` sobre `$XDG_RUNTIME_DIR/isle.sock` (fuente calloop, 0 coste en reposo).
  - De `zickrian/isle`: agrupación de ráfagas («N nuevas») y resumen de lo recibido durante pantalla completa.
  - Pendiente opcional: puente `StatusNotifierWatcher` (`NeedsAttention` de iconos de bandeja); `DEMANDS_ATTENTION` ya cubre la mayoría de casos.

## Próximas fases (ver detalle completo en [`PLAN_V2.md`](./PLAN_V2.md))

- **Fase 8 — Sustituir el panel de Plasma ✅** (detalle en [`PLAN_FASE8.md`](./PLAN_FASE8.md)): píldora de estado (red, volumen, batería, No molestar), pestaña Control, bandeja del sistema con menús, píldora de escritorios/actividades, USB, distribución de teclado, batería del móvil (KDE Connect), punto de cámara. El panel de Plasma ya está retirado.

- **Pulido de animaciones ✅:** cambio de pestaña con resaltado que se desliza y página que entra con fundido; el contenido espera a que la isla alcance su ancho; al cerrar, el contenido se desvanece antes de encoger; el menú de la bandeja entra con fundido; `filmstrip` (test ignorado) vuelca fotogramas de las transiciones.
- **Esquivar ventanas ✅** (`general.dodge_windows`): una píldora tapada por una ventana del escritorio y actividad actuales se reduce a una línea pegada al borde; con el cursor encima 150 ms asoma, y vuelve a reducirse 400 ms después de salir. Avisos, isla abierta, grabación y menús la mantienen fuera.
- **Modo panel ✅** (`general.window_mode = "panel"`, `panel_height`): franja reservada arriba (las ventanas maximizadas empiezan debajo); cuando una ventana la alcanza, el cristal de las píldoras se estira hasta fundirse en un panel difuminado de lado a lado y sus fondos se desvanecen; sin ventana vuelven las píldoras. Píldoras a 28 px en todos los modos.
- **`StatusNotifierWatcher` propio ✅:** si `kded6` no lo ofrece, isle lo sirve para que las apps puedan registrar iconos de bandeja.
- **Fase 9 — Lo que se trae de `zickrian/isle` ✅:**
  - Avisos de Claude Code, Codex y Antigravity por hooks (`isle hooks install|remove`, `isle agent-hook`), callados con su terminal delante. Permitir/Denegar desde la isla para Claude Code y Codex; tocar el aviso lleva a la ventana de la sesión.
  - Uso de IA con Claude y ChatGPT/Codex además de Antigravity, hasta 3 límites por tarjeta y cambio de tarjeta con la rueda.
  - Descartado por rendimiento: asistente de voz (Whisper), bandeja de archivos GTK, compartir por QR. Fuera por decisión: música/letras (Punchi Dock), atajos globales, enlaces de reunión, to-do.

- **Centro de notificaciones ✅:** el clic lleva siempre a algún sitio (acción de la app con `ActivationToken`, la ventana que envió el aviso, abrir la app o el texto completo); urgentes que atraviesan No molestar, reaviso cuando hay novedades, cierre comunicado a la app, icono y miniatura, enlaces y respuesta en línea. Lo que se abre desde la isla vive en su propio scope de systemd y sobrevive a un reinicio.

- **Archivos, pantalla y terminal ✅:** copias de Dolphin con progreso, pausa y cancelar, y de skwir con progreso; descargas terminadas; captura y selector de color desde Control (retirados después, para despejarla); editar y borrar capturas; No suspender; aviso de comandos largos en fish y zsh.

- **Recordatorios ✅:** fecha y repetición en lenguaje normal (`isle-core/src/when.rs`), aviso a la hora exacta sin sondeo, posponer notificaciones, captura rápida (`Meta+N`, `isle add`).
- **Redes en Control ✅:** subvista **Redes** nativa sobre `NetworkManager` (clic en `Wi-Fi ›` o en el icono de red de la píldora derecha): listar y buscar redes Wi-Fi bajo demanda (0 wakeups en reposo), conectar/desconectar Wi-Fi y cable, contraseña en línea (WPA2/WPA3, con `Ver` y `Ctrl+V`), olvidar redes guardadas y acceso directo a Ajustes del sistema.
- **Bluetooth en Control ✅:** subvista **Bluetooth** nativa sobre BlueZ (clic en `Bluetooth ›`): descubrimiento bajo demanda (se detiene al salir, 0 coste en reposo), conectar/emparejar/desconectar/olvidar dispositivos, iconos por tipo, batería de dispositivos conectados y acceso directo a Ajustes.

### Pendientes menores
- Uso de ChatGPT desde los logs de Codex cuando no hay red (el original lo hace; hoy se queda con el último dato).
- Codex: probar los permisos con Codex real al instalarlo (pasos en el [README](./README.md)) y recordar la ventana de su sesión, como con Claude Code; hoy se busca por el proceso.
- Ir a la pestaña exacta de la terminal, no solo a la ventana.
- Mostrar los cambios, y no solo el archivo, cuando un agente pide permiso para editar.
- Reuniones y teléfono: probar con el teléfono real **enviar**, **hacer sonar** y una **llamada real** (solo se probó con llamada simulada). Responder mensajes necesita «Recibir notificaciones» activado en KDE Connect, en el teléfono y en el PC.
- Portapapeles: el OCR en español necesita `tesseract-data-spa` instalado.
- Dolphin: `Ctrl+V` no pegaba mientras había un atajo duplicado en Ajustes → Atajos (es configuración del usuario, no de isle; vigilar que isle no registre atajos que choquen).

### Siguiente tanda (elegida, en este orden)
1. ✅ **Portapapeles:** buscador y fijados, acciones según lo copiado (enlace, color, QR) y texto o QR desde una zona de la pantalla.
2. ✅ **Archivos:** bandeja temporal para arrastrar y soltar, y últimos archivos (descargas y capturas).
3. ✅ **Sistema:** aviso de consumo de CPU o memoria con botón para cerrar, batería (tiempo restante y aviso al 80 %), batería de audífonos y mouse, disco casi lleno, menú de apagado discreto y atajos de teclado para toda la isla.
4. ✅ **Reuniones y teléfono:** modo reunión con cámara o micrófono en uso; enviar archivos, enlaces y texto al teléfono, hacerlo sonar, responder sus mensajes, llamada entrante, portapapeles compartido y control de diapositivas (KDE Connect).
5. ✅ **Tarjeta de llamada:** nombre real (Meet, Zoom, Teams… por el título), tiempo en minutos con el despertar del reloj, pestaña Llamada (silenciar, ir a ella, salida de audio) y aviso de pantalla compartida con «Dejar de compartir». Sin despertares nuevos. Ideas siguientes: ondas de voz y «Estás en silencio» (medir antes), quién habla (extensión del navegador).

### Ideas para las siguientes tandas (sin decidir, de más a menos útil)
Cada una con su coste en reposo; todas deben cumplir el principio 0.
1. **Panel de sesiones de agentes:** lista de las sesiones de Claude Code, Codex y Antigravity con su estado (trabajando, esperando permiso, terminada) y clic para ir a su terminal. Los hooks ya mandan esos eventos: coste 0.
2. **Responder preguntas de Claude desde la isla** (las de opciones, no solo permisos), con el mismo mecanismo que Permitir/Denegar.
3. **Ver los cambios al pedir permiso para editar** (pendiente arriba): el hook trae el texto viejo y el nuevo; mostrar un diff corto con scroll.
4. **«Estás en silencio» al hablar con el micro apagado** en una llamada. Necesita medir nivel de audio solo durante la llamada; medir el coste antes.
5. **Límite de carga de la batería** (activar/desactivar el tope del 80 % desde Control) con `ChargeThresholdEnabled` de UPower, si el portátil lo admite; complementa el aviso al 80 %.
6. **Modo concentración:** al iniciar un Pomodoro, activar No molestar y quitarlo al terminar (opción en `[modules]` o en la pestaña Timer). Sin coste.
7. **Avisos de CI:** `isle watch-ci` (o un ejemplo en la guía con `gh run watch && isle notify …`) para saber cuándo termina un pipeline sin mirar.
8. **Ajustes dentro de la isla:** una página para activar módulos y cambiar el tema sin editar `config.toml` (el hot-reload ya existe; solo falta la interfaz).
9. **Interfaz en inglés** (textos en un único sitio y elegir por `LANG`), para publicar el proyecto fuera de habla hispana.
10. **Paquete en AUR** a partir del `PKGBUILD` existente, sin `target-cpu=native`.

Ya pensadas antes y aún sin decidir: ondas de voz y quién habla en la llamada (extensión del navegador).
