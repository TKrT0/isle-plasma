# Guía para agentes de IA (Claude Code, Codex, Antigravity…)

Lee esto antes de tocar nada si vas a continuar o hacer un fork de `isle-plasma`.

## Qué es

Isla dinámica para KDE Plasma 6 (Wayland) en Rust puro: un solo binario (`isle`) con la píldora central, la píldora de estado y la de escritorios. Ya sustituye al panel de Plasma. Qué hace cada cosa, para el usuario: [`docs/GUIA.md`](./docs/GUIA.md) y `isle help`.

## Dónde está cada cosa

| Documento | Para qué |
| :--- | :--- |
| [`ROADMAP.md`](./ROADMAP.md) | **Estado y planes:** lo hecho, lo pendiente, lo descartado y las ideas siguientes. Empieza aquí. |
| [`ARCHITECTURE.md`](./ARCHITECTURE.md) | Crates, capas Wayland y render. |
| [`KDE_INTEGRATION.md`](./KDE_INTEGRATION.md) | Servicios D-Bus y protocolos de KDE que se usan. |
| [`PLAN_V2.md`](./PLAN_V2.md), [`PLAN_FASE8.md`](./PLAN_FASE8.md) | Planes antiguos (Fases 5–8), ya cumplidos; útiles por sus decisiones. |
| [`docs/superpowers/`](./docs/superpowers/) | Diseños (`specs/`) y planes de implementación (`plans/`) de las entregas grandes. Pon aquí los nuevos, con fecha. |

Crates: `isle-core` (estado, reglas, config, sin E/S), `isle-integrations` (D-Bus, PipeWire, archivos, procesos), `isle-app` (Wayland, render, IPC, CLI).

## Reglas que no se negocian

1. **Rendimiento primero.** 0 % CPU y ~0 wakeups en reposo: nada de sondeo; escucha señales D-Bus o eventos; si hace falta mirar algo periódicamente, cuélgalo de un despertar que ya exista (el del reloj, por minuto). Mide con `scripts/bench.sh` y compara con la tabla del README.
2. **Todo opcional va detrás de `config.modules` o de su sección** en `~/.config/isle/config.toml`.
3. **Textos de la interfaz en español llano**, cortos, sin jerga técnica («avisos», no «notificaciones push»). Comprueba que caben en la píldora.
4. **Nunca aprobar por silencio:** en permisos de agentes, sin respuesta decide la terminal.
5. **Respeta lo descartado** (lista en ROADMAP); si crees que hay que reabrirlo, pregúntalo antes.

## Cómo se trabaja

- Una rama por tanda (`feat/<tema>`), commits en inglés con prefijo (`feat(calls): …`, `fix(…)`, `docs: …`), y a `main` cuando el usuario lo pide.
- Antes de commit: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --release -- -D warnings`, `cargo test --workspace --release`. Si tocas el render, también las pruebas visuales (`cargo test -p isle-app snapshot -- --ignored`, ver README).
- Probar en vivo: `./packaging/install.sh && systemctl --user restart isle.service`, y mirar la isla de verdad (capturas con `spectacle -b -n -o <archivo>`). Lo que no se pudo probar en vivo se anota en ROADMAP → Pendientes.
- Al cerrar una tanda: marca ✅ en ROADMAP, actualiza `docs/GUIA.md` y el README si cambia algo visible, y pasa lo no probado a Pendientes.
- `scripts/panel.sh restore` devuelve el panel de Plasma si algo se rompe.
