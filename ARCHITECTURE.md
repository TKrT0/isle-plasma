# Arquitectura Técnica (Rust Puro)

Este documento define la arquitectura base para una isla dinámica nativa en **Rust** sobre **KDE Plasma 6 (Wayland)**.

---

## 1. Visión general por capas

```mermaid
flowchart TD
    subgraph System["Sistema KDE Plasma 6 / Linux"]
        KWIN["KWin Wayland\n(layer-shell, blur, outputs)"]
        DBUS["D-Bus\n(MPRIS2, Notifications, Klipper, PowerDevil)"]
        PW["PipeWire\n(Audio / Mic)"]
    end

    subgraph App["Binario Rust (Workspace)"]
        INT["isle-integrations\n(zbus, pipewire, data-control, lrclib)"]
        CORE["isle-core\n(Estado, Eventos, Timers, Config, SQLite)"]
        UI["isle-ui\n(Render, Animaciones Spring, Layouts, Temas)"]
        WL["isle-wayland\n(Layer surface, Input region, Blur KWin)"]
    end

    DBUS <--> INT
    PW <--> INT
    INT <--> CORE
    CORE <--> UI
    UI <--> WL
    WL <--> KWIN
```

### Separación propuesta (Cargo Workspace)
- **`isle-core`**: Lógica pura independiente de la UI y del compositor.
  - Máquina de estados de la isla y prioridad de eventos.
  - Módulos de dominio: media/letras, pomodoro/timers, tareas, historial local, configuración (`config.toml`).
  - Pruebas unitarias sin necesidad de sesión gráfica.
- **`isle-integrations`**: Adaptadores asíncronos (`tokio`) hacia el sistema.
  - D-Bus con `zbus` (MPRIS2, notificaciones, brillo/batería, Klipper).
  - PipeWire (`pipewire-rs` o capa de eventos de audio).
  - Fetch HTTP opcional (letras sincronizadas LRC, etc.).
- **`isle-ui` + `isle-wayland`** (o crate unificado `isle-app`):
  - Ventana *layer-shell* en Wayland, manejo de input/hover, animaciones físicas (*spring*) y renderizado de widgets.

---

## 2. Capa Wayland sobre KWin

A diferencia de GNOME (donde `zickrian/isle` requiere una extensión GJS porque Mutter no expone `layer-shell`), **KWin Wayland soporta `zwlr_layer_shell_v1` de forma nativa**.

Requisitos críticos de la superficie:
1. **Anclaje y capa:**
   - `Layer::Overlay` (o `Layer::Top` configurable) anclado a `Anchor::TOP`, centrado horizontalmente.
   - `exclusive_zone = 0` (flota sobre el escritorio sin empujar ventanas maximizadas, o configurable si el usuario quiere reserva).
   - `keyboard_interactivity = None` en reposo; cambiar dinámicamente a `OnDemand` solo cuando el usuario abra un campo de texto (tareas, buscador, IA).
2. **Región de input dinámica (`wl_surface.set_input_region`):**
   - Para animaciones suaves sin redimensionar buffers en cada frame, la superficie puede reservar un lienzo máximo (ej. `560x280` lógico) transparente.
   - En cada cambio de tamaño animado de la píldora, se actualiza `set_input_region` al rectángulo actual de la isla para que **todos los clics fuera de la píldora pasen directo a las ventanas debajo**.
3. **Efecto *Liquid Glass* (Blur nativo de KWin):**
   - Preferir el protocolo estándar moderno **`ext_background_effect_manager_v1`** si KWin lo anuncia.
   - Fallback a **`org_kde_kwin_blur_manager`** mediante el crate `wayland-protocols-plasma`.
   - Sincronizar la región de blur con la geometría/radio de la píldora.
4. **Multi-monitor y HiDPI:**
   - Respetar `wp_fractional_scale_v1` / `wl_output` scale factor.
   - Permitir elegir monitor objetivo (`primary`, monitor por nombre o seguir foco).

---

## 3. Stack UI elegido (Rust puro)

Se eligió **SCTK (`smithay-client-toolkit`) + `tiny-skia` + `cosmic-text`**:
- **Cliente Wayland directo:** Control exacto sobre `zwlr_layer_shell_v1`, `wl_surface.set_input_region` por frame, `wp_fractional_scale_manager_v1` + `wp_viewport` y blur nativo de KWin 6.8 vía `ext_background_effect_manager_v1`.
- **Renderizado 2D (`tiny-skia` sobre `wl_shm`):** Antialiasing vectorial de alta precisión para cápsulas, bordes *hairline* de 1px, sombras suaves y barras de progreso, con consumo mínimo de RAM/VRAM y arranque instantáneo (sin sobrecarga de contexto GPU para una superficie flotante pequeña).
- **Tipografía (`cosmic-text`):** Shaping Unicode/Nerd Font nativo leyendo la fuente configurada en `~/.config/kdeglobals` (con override en `config.toml`).
- **Estilo universal armonizado con Punchi Dock (`isle-core::theme`):**
  - Sincroniza por defecto (`preset = "punchi"`) con `~/.config/punchi-dock-quickshell.json`, extrae la paleta del wallpaper de Plasma (`plasma-org.kde.plasma.desktop-appletsrc`, histograma HSL de 24 buckets) y usa `kdeglobals` como fallback.
  - Todo el estilo (preset, colores, opacidad, blur, radio, margen, fuente, comportamiento en reposo) es editable en `~/.config/isle/config.toml` con hot-reload.

---

## 4. Máquina de estados de la Isla

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Compact : Actividad activa (Media / Timer)
    Idle --> Transient : Evento breve (OSD Volumen/Brillo / Notificación)
    Compact --> Transient : Evento breve de mayor prioridad
    Transient --> Compact : Timeout (si hay actividad)
    Transient --> Idle : Timeout (sin actividad)
    Idle --> Expanded : Hover prolongado / Clic / Atajo
    Compact --> Expanded : Hover / Clic / Atajo
    Expanded --> Compact : Clic fuera / Esc (si hay actividad)
    Expanded --> Idle : Clic fuera / Esc (sin actividad)
```

- **Prioridad de capas (de mayor a menor):**
  1. Interacción directa del usuario (`Expanded`).
  2. Alertas/Notificaciones entrantes y OSD (volumen/brillo).
  3. Actividades en curso (música reproduciéndose, pomodoro corriendo, grabación/micrófono activo).
  4. Estado `Idle` (píldora mínima discreta o auto-ocultable).

---

## 5. Configuración y persistencia

- **Configuración:** `~/.config/isle/config.toml` (hot-reload con `notify`).
  - Monitor, márgenes, tema (`obsidian` / `glass`), opacidad, activación de módulos, comportamiento en pantalla completa.
- **Datos locales:** `~/.local/share/isle/state.db` (SQLite con `rusqlite` o JSON ligero) para tareas, historial de portapapeles opcional y estadísticas.
- **Autostart en KDE:** Servicio de usuario `systemd` (`~/.config/systemd/user/isle.service` vinculado a `graphical-session.target`) para reinicio automático y logs en `journalctl`.
