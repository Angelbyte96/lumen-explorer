---
title: 0002 - egui-winit vendorizado con un parche para la tecla Menú
owner: Angelbyte96
sources:
  - Cargo.toml
  - vendor/egui-winit/**
  - src/main.rs
verified: db68506
status: current
---

# 0002. egui-winit vendorizado con un parche para la tecla Menú

- **Status:** accepted
- **Date:** 2026-10-08 (fecha del commit `79d81df`, "the Menu key opens the right-click menu (patched egui-winit)"; ADR registrado a posteriori)
- **Deciders:** Angelbyte96
- **Affects:** navegación y operaciones con archivos (apertura del menú contextual con el teclado), [local-setup.md](../operations/local-setup.md) (actualizaciones de `eframe`)

## Context

Lumen es "keyboard-first" (`Cargo.toml: description`) y quiere abrir su menú contextual con la tecla Menú, junto al Ctrl derecho. `egui` no tiene una tecla para ella, así que `egui-winit` descartaba `NamedKey::ContextMenu` (`vendor/egui-winit/LUMEN.md`; comentario "Lumen patch" en `vendor/egui-winit/src/lib.rs:menu_key_event`). En Windows y GTK su equivalente de teclado es Mayús+F10.

## Decision

Mantendremos en el repositorio una copia de `egui-winit` 0.36.2 en `vendor/egui-winit/` con un solo cambio: `on_keyboard_input` llama a `menu_key_event`, que convierte `NamedKey::ContextMenu` en un evento `F10` con el modificador Mayús. Lumen la usa mediante `[patch.crates-io] egui-winit = { path = "vendor/egui-winit" }` (`Cargo.toml`). Así Lumen abre su menú contextual con la tecla Menú o con Mayús+F10. La copia conserva las licencias originales (MIT o Apache-2.0) y un archivo explicativo `LUMEN.md`.

## Alternatives considered

| Option | Why not |
|---|---|
| Ninguna registrada | `vendor/egui-winit/LUMEN.md`, `Cargo.toml` y el commit no discuten otras opciones (por ejemplo, proponer el cambio a `egui` o interceptar la tecla fuera de `egui-winit`). No se inventan aquí |

## Consequences

- **Good:** la tecla Menú funciona en Linux y Windows sin depender de un cambio aceptado en `egui`.
- **Bad:** hay que rehacer el parche con cada actualización de `egui`/`eframe`. Cuando `eframe` pasa a otra versión de `egui-winit`, Cargo ignora la copia local con solo una advertencia (`vendor/egui-winit/LUMEN.md`; comentario de `Cargo.toml`). Es una dependencia vendorizada que no recibe actualizaciones de seguridad automáticamente.
- **Mitigación en el código:** la prueba `the_patched_egui_winit_is_the_one_built` (`src/main.rs`) falla si `Cargo.lock` registra `egui-winit` con un origen de registro (`source = `), es decir, si el parche dejó de aplicarse.
- **Follow-ups:** al actualizar `eframe`, seguir los pasos de `vendor/egui-winit/LUMEN.md`: copiar el nuevo `egui-winit` sobre la carpeta (conservando `LUMEN.md` y las licencias), volver a aplicar el bloque "Lumen patch" en `on_keyboard_input` y `menu_key_event`, y ejecutar `cargo test` y `cargo test --manifest-path vendor/egui-winit/Cargo.toml --lib lumen_patch`.
