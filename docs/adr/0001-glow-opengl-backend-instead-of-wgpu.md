---
title: 0001 - Backend gráfico glow (OpenGL) en lugar de wgpu
owner: Angelbyte96
sources:
  - Cargo.toml
  - scripts/build-deb.sh
verified: db68506
status: current
---

# 0001. Backend gráfico glow (OpenGL) en lugar de wgpu

- **Status:** accepted
- **Date:** 2026-10-06 (fecha del commit `f603ad3`, que ya fija `glow` en `Cargo.toml`; ADR registrado a posteriori)
- **Deciders:** Angelbyte96
- **Affects:** todas las funcionalidades (el dibujado de la interfaz), el empaquetado `.deb` y [deployment.md](../architecture/deployment.md)

## Context

Lumen es un explorador de archivos "rápido, ligero" (`Cargo.toml: description`) construido con eframe/egui. `eframe` puede dibujar con `wgpu` (el backend por defecto) o con `glow` (OpenGL). El perfil de release del proyecto está ajustado al tamaño: `opt-level = "z"`, `lto = true`, `codegen-units = 1`, `panic = "abort"`, `strip = true` (`Cargo.toml:[profile.release]`). El comentario del propio `Cargo.toml` da el motivo de la elección: "glow (OpenGL) backend instead of the default wgpu: much smaller binary".

## Decision

Usaremos `eframe` con `default-features = false` y las características `default_fonts`, `glow`, `wayland` y `x11` (`Cargo.toml:[dependencies] eframe`), es decir, el backend `glow` de OpenGL y no `wgpu`.

## Alternatives considered

| Option | Why not |
|---|---|
| `wgpu` (backend por defecto de `eframe`) | Produce un binario mucho más grande (`Cargo.toml`, comentario sobre `eframe`). Las fuentes no mencionan ninguna otra razón |

## Consequences

- **Good:** binario más pequeño, coherente con el perfil de release orientado al tamaño. El texto del comentario no da cifras (ver [nfr.md](../architecture/nfr.md): tamaño del binario, TBD).
- **Bad:** Lumen necesita OpenGL/EGL en el sistema. `scripts/build-deb.sh` lo refleja al declarar a mano como dependencias de carga dinámica `libegl1`, `libgl1`, `libwayland-egl1`, entre otras, "ldd no las muestra, y Lumen no arranca sin ellas" (variable `loaded`). Un equipo sin OpenGL utilizable no puede ejecutar Lumen.
- **Follow-ups:** mantener esa lista del `.deb` al día cuando cambien las dependencias gráficas de `winit`/`glutin`. > Inferred: en Windows `glow` usa el OpenGL del controlador de vídeo; las fuentes del repositorio no lo documentan, y tampoco hay una medición de la diferencia de tamaño: TBD (owner: Angelbyte96).
