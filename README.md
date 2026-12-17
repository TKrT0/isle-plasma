# Isle Plasma (`isle-plasma`)

Isla dinámica tipo *notch* / píldora flotante nativa para **KDE Plasma 6 (Wayland)** escrita en **Rust puro**, inspirada visualmente en [`zickrian/isle`](https://github.com/zickrian/isle) (proyecto original para GNOME / Windows) y armonizada con [**Punchi Dock**](https://github.com/TKrT0/punchi-dock-quickshell-custom).

> **Estado:** Fases 0–6 + Optimización integral de rendimiento completadas y verificadas en KDE Plasma 6.8 (KWin Wayland). Autoarranque vía `systemd --user` (`Nice=5`) y **0 % CPU en reposo** (ver [Rendimiento](#rendimiento)).

> **Principio rector:** **La optimización y el rendimiento van siempre primero sobre todas las cosas.** Cada nueva característica debe respetar 0 polling en reposo, mínimo uso de CPU/RAM/wakeups, cachés antes que recomputación y carga condicional bajo demanda.

---

## Créditos e Inspiración

El lenguaje visual (*frosted glass* con borde especular, dimensiones `600×216` / `r=32`, resortes `stiffness=155 / damping=18`, tabs de cabecera, alertas *Peek* y vista de uso de IA) está inspirado en el excelente proyecto [`zickrian/isle`](https://github.com/zickrian/isle) (licencia GPL-3.0-or-later). **`isle-plasma`** es una implementación independiente en Rust puro construida específicamente para **KWin Wayland y KDE Plasma 6**, manteniendo este nombre de repositorio propio para evitar cualquier conflicto con el proyecto original.

---

**¿Cómo se usa?** Todo está en la [guía de uso](./docs/GUIA.md), también con `isle help`.

## Características implementadas

- **Nativo KWin Wayland (100% Rust puro, orientado a rendimiento):**
  - `smithay-client-toolkit` (SCTK) + `tiny-skia` + `cosmic-text` con `FontSystem` ligero vía `fc-match`.
  - Caché de cápsula base, caché de glifos rasterizados (256 entradas), caché de iconos y limpieza/daño incremental por rectángulo sucio y slot SHM.
  - `zwlr_layer_shell_v1` con posicionamiento libre (`ignore_panels = true`, `offset_x`, `offset_y`), `wl_surface.set_input_region` dinámico, auto-ocultado en pantalla completa (`org_kde_plasma_window_management`) y `event_loop.dispatch(None)` con temporizador exacto (0 wakeups en reposo).
  - Blur nativo de KWin 6.8 vía `ext_background_effect_manager_v1` (cuantizado a pasos de 4 px durante morphs y exacto al asentarse) + escala fraccional HiDPI (`wp_fractional_scale_v1` + `wp_viewport`).
- **Estética universal sincronizada con Punchi Dock + hot-reload sin ruido:**
  - Lee `~/.config/punchi-dock-quickshell.json`, extrae la paleta del wallpaper de Plasma (24 buckets HSL con caché por archivo/mtime) y respeta `~/.config/kdeglobals`.
  - Presets `punchi`, `glass`, `obsidian` y `custom` editables en vivo en `~/.config/isle/config.toml` (permisos `0600`), con debounce *trailing-edge* de 300 ms y salto de recarga cuando no hay delta efectivo.
- **OSD del sistema y animaciones suaves:**
  - Volumen, brillo (PowerDevil), batería/carga (UPower) y micrófono (PipeWire bloqueante con 0 wakeups/s en reposo + filtro de `*.monitor`).
  - Interceptación de `org.kde.osdService` mediante D-Bus `BecomeMonitor` para mostrar feedback incluso al **0 % y 100 %**.
  - Orbes con animación de respiración suave (*breathing pulse* a ~20 Hz) para carga conectada, micrófono activo y grabación en curso.
- **Grabación de pantalla unificada (OBS + `gpu-screen-recorder`):**
  - Cliente nativo **OBS WebSocket v5** (sin dependencias externas, autenticación SHA-256, backoff exponencial `3s → 20s` cuando OBS está cerrado): detecta grabación, pausa, transmisión, Replay Buffer y silencio de micrófono dentro de OBS.
  - Lanzador integrado para **`gpu-screen-recorder`** (y fallback `spectacle`) cuando OBS no está abierto.
  - Cápsula compacta *Recording* con pulso rojo, icono de micrófono (activo/silenciado), cronómetro `MM:SS` y botones directos de **Pausa** y **Stop**.
- **Productividad e IA (carga condicional según `[modules]`):**
  - **Uso de IA**: Claude (con la sesión de Claude Code), ChatGPT (con la de Codex) y Antigravity (`agy --print /usage`, sin gastar cuota). Una tarjeta por plan con sus límites (sesión de 5 h, semana, semana por modelo) y cuándo se reinician; la rueda o el riel de la derecha cambia de tarjeta. Claude y ChatGPT se consultan al abrir la página como mucho cada 5 min, Antigravity cada 30; el token nunca aparece en la línea de órdenes (va a `curl` por stdin). Un plan sin sesión iniciada no aparece.
  - **Shelf (Portapapeles)**: captura nativa Wayland (`ext-data-control-v1`) con tope global de `24 MiB` en RAM, I/O asíncrono con timeout de 2 s (cero hilos extra), filtro de gestores de contraseñas y Klipper en modo `seed_only` (una sola lectura inicial). Lo copiado sigue disponible al cerrar la app de origen.
    - **Buscar** escribiendo (sin acentos ni mayúsculas) y copiar con Enter; **fijados** que sobreviven a reinicios (SQLite).
    - Cada tarjeta ofrece lo que tiene sentido: abrir el enlace, ver el color, mostrar un **QR** para el teléfono, abrir la carpeta o copiar el texto de una imagen.
    - **Texto o QR de la pantalla:** `Meta+Mayús+T` o `isle scan`. Abrir el portapapeles: `Meta+Mayús+V`.
  - **Timer (Pomodoro)** con anillo circular y steppers `Work`/`Break`.
  - **Recordatorios con hora y repetición**, escritos en lenguaje normal: «llamar al banco 17:30», «dentista el viernes 16:00», «agua cada 2 horas», «renta cada mes el 1», «en 20 min sacar la pasta». Mientras escribes se ve cómo lo entendió. Al llegar la hora, el aviso atraviesa No molestar y se queda hasta que elijas **Hecho**, **10 min**, **1 h** o **Mañana** (9:00); los que vencieron con el equipo apagado suenan al iniciar.
    - **Captura rápida:** `Meta+N` abre el campo listo para escribir y Enter guarda y cierra (se cambia en Ajustes → Atajos → isle). También `isle add "llamar al banco 17:30"`.
    - **Posponer** cualquier notificación con el reloj que sale junto a su ×; vuelve aunque se reinicie isle.
  - **Reminders** con entrada inline y persistencia SQLite en modo **WAL** (`~/.local/share/isle/state.db`).
  - **Calendar** navegable con soporte opcional de archivos `.ics` locales (`~/.local/share/isle/*.ics`).
  - **Notifications** en Modo Monitor (`org.freedesktop.Notifications::Notify`) con historial persistente (últimas 50 en SQLite), **No molestar** (se guardan sin avisar), descartar con ×, scroll con la rueda y **clic para ir a su origen** (la acción de la app, la ventana que la envió, abrir la app si está cerrada o, si no hay nada de eso, el texto completo). Las **urgentes** atraviesan No molestar y se quedan hasta que las atiendas. Icono de la app, miniatura de la imagen, enlaces y **respuesta en línea** en las apps que la ofrecen. Al pasar el cursor, el aviso se queda abierto y muestra **botones**: los de la app (p. ej. *Anotar* en Spectacle) y, si trae un archivo, **Copiar / Abrir / Carpeta**; las tarjetas del historial muestran los mismos.
  - Ráfagas de 3 o más se agrupan en una sola alerta («4 nuevas») y las que llegan con una app a pantalla completa se resumen al salir de ella.
  - **Apps sin notificaciones:** una ventana inactiva que pide atención (`DEMANDS_ATTENTION` de KWin) aparece como notificación; configurable en `[notifications]` (`window_attention`, `attention_exclude`).
  - **Píldora de estado** arriba a la derecha: red (Wi-Fi con barras, cable o sin conexión), volumen, batería y No molestar; clic para abrir la isla. Configurable en `[status_pill]` (`enabled`, `offset_x`).
  - **Dispositivos:** punto verde con la cámara en uso, memorias USB con *Abrir/Expulsar*, distribución de teclado (si tienes varias) y batería del móvil vía KDE Connect en Control.
  - **Reuniones:** con el micrófono o la cámara en uso, la píldora dice qué llamada es (Meet, Zoom, Teams…, por el título de la ventana) y cuánto llevas, con una pestaña **Llamada** para silenciar, dejar de compartir la pantalla (avisa cuando se comparte), ir a ella o cambiar la salida de audio. El tiempo va en minutos para aprovechar el despertar del reloj. Trae un botón para silenciar el micrófono que de verdad usa; los avisos esperan y al terminar se resumen (`[notifications] quiet_in_meetings`).
  - **Teléfono (KDE Connect):** enviar textos, enlaces, imágenes y archivos desde sus tarjetas, hacerlo sonar desde Control, llamadas entrantes con **Silenciar llamada** y respuesta a sus mensajes.
  - **Escritorios y actividades** arriba a la izquierda (solo si tienes más de uno): clic para cambiar, rueda para pasar al siguiente.
  - **Bandeja del sistema** en la píldora de estado: iconos de las apps (Discord, Steam, actualizadores…) con su menú; clic derecho abre el menú, clic izquierdo activa la app.
  - **Pestaña Control:** Wi-Fi, Bluetooth, luz nocturna y perfil de energía; deslizadores de volumen y brillo; batería y menú de apagado; **No molestar** y **No suspender** (pantalla y equipo despiertos hasta que lo apagues o se cierre isle; se ve una taza en la píldora de estado). Clic derecho en un botón abre su página de Ajustes. `isle open control` la abre o cierra: asígnalo a un atajo global en Ajustes del sistema → Atajos.
  - **Sistema:** aviso, con botón para cerrarla, de la app en segundo plano que gasta un núcleo entero durante 5 min o la memoria que queda (una mirada por minuto, en el despertar que ya pide el reloj); batería de audífonos, mouse, teclado y mandos (UPower); aviso para desenchufar al 80 %; menú de apagado con **reiniciar** y **apagar** protegidos por pulsación larga, y apagado programado.
  - **Todo con el teclado:** `Meta+S` abre la isla; `Tab` cambia de pestaña, las flechas recorren los botones y `Enter` pulsa.
  - **Bandeja de archivos** (`Meta+A`): arrastra archivos a la isla y sácalos luego en otra ventana, de uno en uno o todos juntos; también muestra las últimas descargas y capturas, con miniatura.
  - **Archivos:** progreso de las copias de Dolphin y skwir en la píldora, con pausa y cancelar (servicio `org.kde.JobViewServerV2`, solo si nadie más lo ofrece; de skwir solo el porcentaje, que es lo que publica), y aviso al terminar las de más de 5 s; aviso de descargas terminadas de Chrome y Firefox (`[notifications] downloads`); en los avisos con una imagen, **Copiar**, **Editar** (Spectacle), **Carpeta** y **Borrar** (a la papelera).
  - **Comandos largos:** `isle shell install` añade a fish y zsh un aviso cuando un comando tarda 30 s o más y su terminal no está delante; al tocarlo vuelves a ella. Solo muestra el programa y su subcomando, nunca los argumentos. `isle shell remove` lo quita.
  - **`isle notify`** para scripts, compilaciones y hooks: `isle notify --app cargo "Compilación terminada" "28 pruebas en verde"` (socket `$XDG_RUNTIME_DIR/isle.sock`, modo 0600).
  - **Agentes de IA:** `isle hooks install` añade los hooks de isle a Claude Code (`~/.claude/settings.json`), Codex (`~/.codex/hooks.json`; después hay que aceptarlos con `/hooks`) y Antigravity (`~/.gemini/config/hooks.json`, más `notifications` en `~/.gemini/antigravity-cli/settings.json`), solo para los que estén instalados; `isle hooks remove` los quita.
    - **Permisos de Claude Code y Codex:** la isla muestra el comando literal con **Permitir**, **Denegar** e **Ir a la terminal**. Si no cabe, hay que bajar con la rueda hasta el final para que aparezca Permitir. Sin respuesta en 110 s, o si isle no corre, decide la terminal como siempre: el silencio nunca aprueba.
    - **Antigravity** avisa cuando necesita tu permiso; se responde en su terminal.
    - Tocar cualquier aviso lleva a la ventana de esa sesión. Con ella delante no se avisa.
    - **Al instalar Codex** (hasta ahora solo tiene pruebas automáticas):
      1. Abre Codex una vez, para que exista `~/.codex`, y ejecuta `isle hooks install`.
      2. En Codex, escribe `/hooks` y acepta los de isle. Hay que repetirlo si cambian.
      3. Pide algo que necesite permiso y cambia a otra ventana: debe salir con **Permitir** y **Denegar**. Codex no muestra su pregunta en la terminal mientras la isla espera; vuelve al pulsar **Ir a la terminal**, al ponerla delante o a los 110 s.
- **Ventanas (`[general]`):**
  - `window_mode = "dodge"` (por defecto): una píldora tapada por una ventana se reduce a una línea pegada al borde; con el cursor encima asoma.
  - `window_mode = "panel"`: reserva una franja de `panel_height` px arriba (las ventanas maximizadas empiezan debajo); cuando una ventana la alcanza, las píldoras se funden en un panel difuminado de lado a lado, y sin ventana vuelven las píldoras.

---

## Instalación rápida (Arch / CachyOS / KDE Plasma 6)

```bash
git clone https://github.com/TKrT0/isle-plasma.git
cd isle-plasma
./packaging/install.sh
systemctl --user enable --now isle.service
```

Opcional (recomendado para grabación rápida sin abrir OBS):
```bash
sudo pacman -S gpu-screen-recorder
```

Opcional (texto y códigos QR en el portapapeles):
```bash
sudo pacman -S tesseract tesseract-data-spa tesseract-data-eng zbar qrencode
```

Opcional (ocultar el OSD duplicado de Plasma manteniendo los eventos hacia `isle`):
```bash
kwriteconfig6 --file plasmarc --group OSD --key Enabled false
```

---

## Rendimiento

Única fuente de las cifras del proyecto: el resto de documentos enlaza aquí. Medido con `scripts/bench.sh` en reposo (ventana de 15 s, KDE Plasma 6.8, 2026-12-10):

| Métrica | Valor |
| :--- | :--- |
| CPU en reposo | 0,00 % |
| Wakeups en reposo | ~0,1 /s |
| PSS | 13,2 MB |
| RAM anónima | 2,9 MB |
| RSS | 18,1 MB |
| Hilos | 5 |
| Binario release | 7,6 MB |

El orbe de carga / micrófono respira 8 s al aparecer y luego queda quieto (vuelve a respirar al pasar el ratón; durante una grabación respira siempre), así que tampoco despierta la CPU con el portátil enchufado.

```bash
scripts/bench.sh            # 30 s en reposo
scripts/bench.sh 20 hover   # etiqueta la medición mientras interactúas
```

## Desarrollo

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --release -- -D warnings
cargo test --workspace --release
```

El CI de GitHub Actions (`.github/workflows/ci.yml`) ejecuta esos tres pasos en cada push y pull request.

**Pruebas visuales:** cada estado de la isla se renderiza con un tema aislado y un reloj congelado y se compara con las imágenes de `crates/isle-app/tests/snapshots/`. Dependen de las fuentes del sistema, así que no corren en CI; ejecútalas antes y después de tocar el renderizador:

```bash
cargo test -p isle-app snapshot -- --ignored                           # comparar
ISLE_UPDATE_SNAPSHOTS=1 cargo test -p isle-app snapshot -- --ignored   # regrabar tras un cambio visual intencionado
```

**Binarios:** `packaging/install.sh` compila con `-C target-cpu=native` (más rápido, solo válido en tu CPU). Para publicar un binario que funcione en otras máquinas usa el `PKGBUILD` o `cargo build --release` sin ese flag.

## Documentación del proyecto

| Documento | Contenido |
| :--- | :--- |
| [`docs/GUIA.md`](./docs/GUIA.md) | **Guía de uso** completa: gestos, atajos, comandos y configuración. |
| [`ARCHITECTURE.md`](./ARCHITECTURE.md) | Arquitectura 100% Rust, capas Wayland/UI, sistema visual y estructura del workspace. |
| [`KDE_INTEGRATION.md`](./KDE_INTEGRATION.md) | Integración con KDE Plasma 6 (PipeWire, PowerDevil, `BecomeMonitor`, Klipper, blur KWin). |
| [`AGENTS.md`](./AGENTS.md) | **Para agentes de IA** que continúen el proyecto: reglas, flujo de trabajo y dónde está cada plan. |
| [`ROADMAP.md`](./ROADMAP.md) | Estado del proyecto: decisiones, fases hechas, pendientes e ideas siguientes. |
| [`PLAN_FASE8.md`](./PLAN_FASE8.md) | Plan detallado de la Fase 8: sustituir el panel de Plasma (status pill, pestaña Control, bandeja, escritorios) y `scripts/panel.sh` para restaurarlo. |
| [`PLAN_V2.md`](./PLAN_V2.md) | Plan maestro v2 (Fases 5–8: Mic/Agy, Grabación, Notificaciones v2, Panel de Control y Mini-Pill de Actividades/Escritorios). |

## Licencia

Distribuido bajo licencia **GPL-3.0-or-later**. Iconos: [Phosphor](https://phosphoricons.com) (MIT, ver `crates/isle-app/assets/icons/LICENSE`).
