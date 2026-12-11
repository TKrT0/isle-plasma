# Fase 8 — Sustituir el panel de Plasma por isle

Objetivo: retirar el panel superior de Plasma (bandeja, reloj y adornos) y que **isle + Punchi Dock** cubran todo lo que hacía, sin perder ninguna función y sin romper la regla de rendimiento (0 % CPU y ~0 wakeups en reposo). El panel siempre se puede restaurar (ver 8.0).

## Estado de partida (medido el 2026-12-11)

| Del panel actual | ¿Quién lo cubre? |
| :--- | :--- |
| Reloj y fecha | isle (píldora central) ✅ |
| Notificaciones, No molestar | isle (Fase 7) ✅ |
| Portapapeles | isle (Shelf) ✅ |
| OSD de volumen / brillo / batería | isle ✅ |
| Reproductor | Punchi Dock (píldora de música) ✅ |
| Lista de ventanas / apps | Punchi Dock ✅ |
| Wi-Fi, Bluetooth | **8.2** ✅ |
| Volumen (deslizador y salida), brillo | **8.2** ✅ |
| Perfil de energía, luz nocturna | **8.2** ✅ |
| Batería (detalle) | **8.2** ✅ |
| Iconos de apps (`vicinae`, `Cachy-Update`, futuras Discord/Steam…) | **8.3** ✅ (clic real pendiente de probar a mano) |
| Unidades USB (device notifier) | **8.5** ✅ (probado con datos simulados; falta una memoria real) |
| Distribución de teclado | **8.5** ✅ (oculto: hay una sola) |
| KDE Connect | **8.5** ✅ |
| Indicador de cámara | **8.5** ✅ |
| Escritorios virtuales / actividades | **8.4** ✅ (oculto con 1 y 1) |
| Tiempo | Punchi Dock (tarjeta de tiempo) / fuera de alcance |

Servicios comprobados: `org.kde.StatusNotifierWatcher` lo sirve **kded6** (sobrevive sin el panel), NetworkManager, BlueZ, `net.hadess.PowerProfiles`, UDisks2, `org.kde.KWin.NightLight`, `org.kde.ScreenBrightness`, `org.kde.keyboard`, `org.kde.ActivityManager` y `kdeconnectd` están activos.

## Diseño

Tres superficies en el **mismo binario** (`IslandSurface`, Fase 6.6), mismo `Renderer` y tema:

```
[ 1 · 2 · 3 ]            [ Jue 11  09:41 ]            [ ⌁ ◖ ▮▮ 64% ▾ ]
 workspace pill            pill central (actual)         status pill
 (8.4, opcional)           + pestaña Control (8.2)       (8.1 + bandeja 8.3)
```

- **Status pill (derecha):** lo que hoy se mira sin pulsar: red, volumen (silenciado), batería con %, No molestar y los iconos de apps de la bandeja. Clic en un indicador → abre la píldora central en la pestaña **Control**; clic en un icono de app → su acción (8.3).
- **Pestaña Control (centro):** el panel de control completo dentro de `600×216`.
- **Workspace pill (izquierda):** escritorios virtuales y actividad; se oculta sola si solo hay un escritorio y una actividad.

Reglas de robustez que aplican a todas las sub-fases:

1. **Cada servicio es opcional.** Si un servicio D-Bus no existe o se cae, su mosaico se oculta o se muestra deshabilitado; nunca bloquea el arranque ni otros módulos. Reconexión pasiva por `NameOwnerChanged` (sin polling).
2. **Solo eventos.** Todo por señales `PropertiesChanged` / Wayland; ningún temporizador en reposo. Cada sub-fase se cierra con `scripts/bench.sh` sin regresión.
3. **Acciones con confirmación visual.** Un toggle cambia en cuanto el servicio confirma (no optimista), con el estado anterior si falla.
4. **Pruebas visuales** para cada pantalla nueva (`snapshot_tests.rs`) y pruebas de estado para la lógica.
5. **Convivencia.** Todo funciona con el panel de Plasma todavía puesto (isle se registra como un host de bandeja más); el panel solo se retira al final (8.6).

## Sub-fases

### 8.0 — Red de seguridad del panel

- `scripts/panel.sh backup|hide|restore`:
  - `backup`: copia `plasma-org.kde.plasma.desktop-appletsrc` y `plasmashellrc` a `~/.local/share/isle/panel-backup/<fecha>/`.
  - `hide`: hace `backup` y elimina el panel superior por scripting de Plasma (`org.kde.PlasmaShell.evaluateScript`).
  - `restore`: detiene `plasmashell`, repone los archivos del último backup y lo vuelve a arrancar.
- Nada se retira automáticamente: `hide` solo se ejecuta a mano en 8.6.

### 8.1 — Status pill (segunda superficie) ✅

> Hecho: superficie `isle-status` arriba a la derecha (red de NetworkManager, volumen, batería, luna de No molestar), se redibuja solo cuando cambia lo que muestra, se oculta en pantalla completa y un clic abre la isla (pestaña Control desde 8.2). Coste en reposo: el vigilante de red escucha solo las interfaces y el punto de acceso que se muestran y relee únicamente si cambia el número de barras (~0,1 wakeups/s).


- Segunda `IslandSurface` anclada arriba a la derecha (`[status_pill]` en `config.toml`: `enabled`, `offset_x`, `offset_y`), mismo blur y estilo cristal.
- Indicadores: Wi-Fi/ethernet (intensidad), volumen (o silenciado), batería con % y carga, luna si No molestar.
- Datos: se reutilizan los eventos actuales (audio, UPower) + NetworkManager (8.2).
- Clic → expande la píldora central en **Control**.
- `IslandState` sigue siendo uno; cada superficie renderiza su parte. Las regiones de input/blur ya son por superficie.

### 8.2 — Pestaña Control ✅

> Hecho: pestaña **Control** (primera) con mosaicos Wi-Fi, Bluetooth, No molestar, Luz nocturna, Energía y Micrófono (clic = alternar cuando el servicio confirma; clic derecho = su página de Ajustes del sistema), deslizadores de volumen y brillo (arrastre y rueda; el icono del altavoz silencia) y batería. La rueda sobre la píldora de estado cambia el volumen. `isle open <pestaña>` abre/cierra una pestaña (para atajos de KDE). Selector de salida de audio sobre el deslizador de volumen (clic = siguiente dispositivo; solo aparece con más de uno). Pendiente: tiempo restante de batería. El mosaico «Grabar» no se añadió: la grabación ya está en la cabecera de la isla.


Mosaicos (toggle + subtítulo) y deslizadores:

| Control | Fuente | Acción |
| :--- | :--- | :--- |
| Wi-Fi (SSID, intensidad) | NetworkManager (`org.freedesktop.NetworkManager`) | activar/desactivar; abrir ajustes de red de KDE al mantener o segundo clic |
| Bluetooth (dispositivos conectados) | BlueZ (`org.bluez`, `Adapter1.Powered`, `Device1.Connected`) | activar/desactivar |
| No molestar | estado propio (Fase 7) | toggle |
| Luz nocturna | `org.kde.KWin.NightLight` | inhibir/reanudar |
| Perfil de energía | `net.hadess.PowerProfiles` (`ActiveProfile`) | ciclar Ahorro / Equilibrado / Rendimiento |
| Micrófono | PipeWire (ya conectado) | silenciar |
| Grabar | OBS / gpu-screen-recorder (Fase 6) | iniciar/parar |
| Volumen | PipeWire (sink por defecto) | deslizador + selector de salida |
| Brillo | `org.kde.ScreenBrightness` | deslizador |
| Batería | UPower | % y tiempo restante |

- El hilo de audio existente recibe comandos `SetVolume` / `SetDefaultSink` por su socket de wakeup.
- NetworkManager, BlueZ, PowerProfiles y NightLight van al runtime `isle-runtime` (zbus, `PropertiesChanged`), sin hilos nuevos.
- Arrastrar en un deslizador: el valor se aplica con un límite de ~30 Hz mientras se arrastra y exacto al soltar.

### 8.3 — Bandeja del sistema (StatusNotifierHost) ✅

> Hecho: isle es un `StatusNotifierHost` más (convive con el panel). Iconos de apps en la píldora de estado (pixmap o nombre del tema de iconos de KDE, SVG con `resvg` 0.45 —misma tiny-skia— o PNG; caché por icono y tamaño). Clic izquierdo = `Activate` (o el menú si la app solo tiene menú o `Activate` falla), derecho = menú, central = `SecondaryActivate`, rueda = `Scroll`. Menús dbusmenu dentro de la píldora: submenús por navegación, separadores, casillas, radio, desactivados y scroll; se cierran con Esc o al hacer clic fuera, y se refrescan si la app los cambia. `NeedsAttention` lanza un aviso una vez. `[status_pill] tray_hidden` oculta ids. La superficie solo crece mientras hay un menú abierto. Queda opcional: registrar un watcher propio si kded6 no estuviera.


- isle se registra como host (`RegisterStatusNotifierHost`) y escucha `StatusNotifierItemRegistered/Unregistered` del watcher de kded6. Si no hubiera watcher, isle registra `org.kde.StatusNotifierWatcher` él mismo.
- Por elemento: `Id`, `Title`, `Status` (`Passive` se oculta, `NeedsAttention` → alerta Peek una vez), `IconPixmap` o `IconName` (+ `IconThemePath`), `ToolTip`, `Menu`, `ItemIsMenu`; se actualiza con `NewIcon` / `NewStatus` / `NewToolTip`.
- Iconos: `IconPixmap` (ARGB) directo; `IconName` → búsqueda en el tema de iconos (tema de `kdeglobals` → `breeze` → `hicolor`) y render de SVG con **`resvg`** (Rust puro). Caché por nombre y tamaño.
- Clic izquierdo → `Activate(x, y)` (o el menú si `ItemIsMenu`); clic central → `SecondaryActivate`; rueda → `Scroll`; clic derecho → menú.
- Menús (`com.canonical.dbusmenu`): `GetLayout` + `LayoutUpdated` / `ItemsPropertiesUpdated`; se dibujan en una lista dentro de la status pill expandida, con submenús por navegación (entrar / volver), separadores, casillas y elementos deshabilitados; `Event("clicked")` + `AboutToShow`.
- Se ocultan los elementos que isle ya cubre (red, volumen, batería, Bluetooth, notificaciones, portapapeles) si alguna app los publica.

### 8.4 — Workspace pill ✅

> Hecho: píldora arriba a la izquierda (`[workspace_pill]`). Escritorios por `org_kde_plasma_virtual_desktop_management` (Wayland, sin sondeo): un chip por escritorio, el activo iluminado; clic = activar, rueda = anterior/siguiente. Actividades por `org.kde.ActivityManager` (solo señales): nombre de la actual, clic = siguiente. Solo existe con más de un escritorio o actividad; con 1 y 1 no se crea la superficie.


- Escritorios virtuales vía `org_kde_plasma_virtual_desktop_management` (Wayland): lista, activo, clic para cambiar, rueda para pasar.
- Actividad actual vía `org.kde.ActivityManager` (solo si hay más de una).
- `[workspace_pill]` en `config.toml` (`enabled = "auto"`): se muestra solo con más de un escritorio o actividad.

### 8.5 — Resto de funciones del panel ✅

> Hecho: **USB** (UDisks2, señales con nombre): aviso al conectar e icono en la píldora de estado mientras haya unidades; su menú tiene *Abrir* (monta si hace falta y abre el gestor de archivos) y *Expulsar* (desmonta y apaga la unidad). En vez de botones dentro del aviso, las acciones viven en ese menú de la píldora. **Teclado** (`org.kde.keyboard`): código de la distribución en la píldora solo con más de una; clic = siguiente. **KDE Connect**: batería del móvil alcanzable en Control. Solo se escuchan señales concretas, porque `mprisremote` emite cada ~2 s. **Cámara**: punto verde en la píldora mientras algún proceso tenga `/dev/video*` abierto; se detecta con inotify sobre el reactor de tokio y luego un escaneo de `/proc` solo cuando hay evento. Cámaras conectadas después se detectan tras reiniciar isle.


- **Unidades USB** (UDisks2): alerta Peek al conectar con *Abrir* (`xdg-open` del punto de montaje, montando si hace falta) y *Expulsar*; lista en Control mientras haya alguna.
- **Distribución de teclado** (`org.kde.keyboard`): indicador en la status pill solo con más de una distribución; clic para cambiar.
- **KDE Connect** (opcional, si `kdeconnectd` existe): batería del móvil en Control.
- **Cámara en uso**: punto de privacidad junto al del micrófono (nodos de vídeo de PipeWire).

### 8.6 — Retirada del panel

1. Lista de comprobación: cada fila de la tabla de arriba funciona con el panel puesto.
2. `scripts/panel.sh hide`, usar un día normal.
3. Si algo falta: `scripts/panel.sh restore` y se vuelve a la sub-fase correspondiente.

## Orden y entregas

8.0 → 8.1 → 8.2 → 8.3 → 8.4 → 8.5 → 8.6. Cada sub-fase es un commit (o varios) con pruebas, capturas de referencia, medición con `scripts/bench.sh` y despliegue en `isle.service`.

## Fuera de alcance

- Asistente de voz y bandeja de archivos GTK de `zickrian/isle` (coste de RAM).
- Música y letras (siguen en Punchi Dock).
- Tiempo meteorológico en isle (Punchi Dock ya lo muestra).
