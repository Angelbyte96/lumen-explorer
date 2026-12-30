---
title: Contexto del sistema (C4 nivel 1)
owner: Angelbyte96
sources:
  - Cargo.toml
  - src/main.rs
  - src/file_manager1.rs
  - src/portal.rs
  - src/wayland_dnd.rs
  - src/windows_drag.rs
  - src/shell_menu.rs
  - src/setup/**
  - src/fs/**
verified: db68506
status: current
---

# Contexto del sistema

Lumen es un explorador de archivos de escritorio, rápido, ligero y pensado para el teclado, escrito en Rust con eframe/egui (`Cargo.toml`: `description`; `README.md`: sección "Lumen"). Corre en Linux (Wayland y X11, features `wayland` y `x11` de `eframe`) y en Windows 10/11 (`README.md`: "Download"). Lo usa una sola persona sobre su propio equipo: abre carpetas, copia, mueve, envía a la papelera, previsualiza y busca archivos. No tiene servidor, cuenta de usuario ni telemetría (`README.md`: "Code signing policy", párrafo de privacidad). En Linux, y solo a pedido, pregunta a GitHub por una versión más nueva y la descarga ([ADR 0005](../adr/0005-linux-self-update-from-github-releases.md)).

## Un solo desplegable

Lumen es un único ejecutable (`[package] name = "lumen"` en `Cargo.toml`; sin workspace). Por eso no existe `c4-containers.md`. El mismo binario se vuelve a lanzar a sí mismo con dos banderas internas para aislar trabajo, pero sigue siendo un solo artefacto:

- `--lumen-internal-draw-svg <ruta> <lado>`: ayudante que dibuja un SVG fuera del proceso de la aplicación (`src/main.rs:main` → `src/fs/svg.rs:helper`, `HELPER_FLAG`).
- `--file-manager1` (solo Linux): servicio D-Bus sin ventana que atiende `org.freedesktop.FileManager1` (`src/main.rs:main` → `src/file_manager1.rs:serve`).

Las demás banderas (`--restore`, `--setup`, `--select=NOMBRE`, una carpeta) solo cambian lo que abre la ventana; ver [config.md](../operations/config.md).

## Diagrama

```mermaid
flowchart LR
    usuario(["Persona usuaria<br/>Teclado y ratón"])
    otras(["Otras aplicaciones<br/>Navegadores, editores, gestores"])
    lumen["<b>Lumen</b><br/>Explorador de archivos<br/>(un solo ejecutable)"]
    fs[("Sistema de archivos<br/>y papelera")]
    shell["Escritorio y shell<br/>Abrir con la app por defecto,<br/>menú contextual (Windows)"]
    bus["Bus de sesión D-Bus<br/>FileManager1 y portal de documentos<br/>(solo Linux)"]
    win["Servidor gráfico<br/>Wayland, X11, Windows<br/>arrastrar y soltar"]
    tools["Herramientas del sistema<br/>pdftoppm, ffmpeg, heif-thumbnailer,<br/>gio, gdbus, gsettings, tailscale"]
    reg["Configuración de usuario del SO<br/>HKCU, accesos, mimeapps.list, PATH"]
    gh["GitHub Releases<br/>(distribución)"]

    usuario -->|"Navega, busca, copia, mueve"| lumen
    otras -->|"ShowItems, soltar archivos"| lumen
    lumen -->|"Lee, escribe, vigila (notify)"| fs
    lumen -->|"Abre archivos, menú del shell"| shell
    lumen -->|"Sirve FileManager1, abre transferencias"| bus
    lumen -->|"Arrastra y recibe archivos"| win
    lumen -->|"Procesos hijo"| tools
    lumen -->|"Setup y el instalador escriben interruptores"| reg
    usuario -->|"Descarga e instala"| gh
    lumen -->|"Busca y descarga una version (Linux, a pedido)"| gh
```

| Actor o sistema | Rol | Integración | Responsable |
|---|---|---|---|
| Persona usuaria | Única usuaria; opera Lumen con teclado y ratón | Ventana propia sin decoración del sistema (`src/main.rs`: `with_decorations(false)`) | Angelbyte96 |
| Sistema de archivos y papelera | Fuente y destino de todo el trabajo | `std::fs`, crate `notify` (vigilancia), crate `trash` y `src/recycle_bin.rs` | — |
| Escritorio y shell | Abrir un archivo con su aplicación por defecto; menú contextual del shell | `open` en Linux, `ShellExecuteExW` y COM en Windows (`src/fs/ops.rs:open_with_default_app`, `src/shell_menu.rs`) | — |
| Bus de sesión D-Bus (Linux) | Recibe llamadas de otras apps y entrega archivos a apps en sandbox | `src/file_manager1.rs`, `src/portal.rs` (`zbus`) | — |
| Servidor gráfico | Entrega y recibe archivos arrastrados | `src/wayland_dnd.rs`, `src/windows_drag.rs`, `src/ui/dnd.rs` | — |
| Herramientas del sistema | Vistas previas de PDF, vídeo y HEIC/AVIF; temas de iconos; terminal; envío de archivos por Tailscale | Procesos hijo (`src/fs/preview.rs:run_for`, `src/fs/video.rs`, `src/fs/heif.rs`, `src/apps.rs`, `src/tailscale.rs`) | — |
| Configuración de usuario del SO | Lo que modifica Lumen Setup | `src/setup/linux.rs`, `src/setup/windows.rs` | — |
| GitHub Releases | Único canal de distribución de binarios; en Linux, también de donde Lumen se actualiza | `.github/workflows/release.yml`; `src/setup/update.rs` (HTTPS); ver [deployment.md](deployment.md) | Angelbyte96 |

## Funcionalidades

| Funcionalidad | Documento |
|---|---|
| Navegación | [features/navigation](../features/navigation/README.md) |
| Búsqueda | [features/search](../features/search/README.md) |
| Operaciones con archivos | [features/file-operations](../features/file-operations/README.md) |
| Vistas previas | [features/previews](../features/previews/README.md) |
| Arrastrar y soltar | [features/drag-and-drop](../features/drag-and-drop/README.md) |
| Instalación (Setup) | [features/setup](../features/setup/README.md) |
| Opciones | [features/options](../features/options/README.md) |
| Lugares | [features/places](../features/places/README.md) |

Para los límites de confianza de este diagrama ver [threat-model.md](../security/threat-model.md).

## Open questions

- Ninguna sobre el contexto. El detalle de plataformas y versiones mínimas está en [nfr.md](nfr.md).
