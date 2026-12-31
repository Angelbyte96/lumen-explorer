---
title: Requisitos no funcionales
owner: Angelbyte96
sources:
  - Cargo.toml
  - src/fs/preview.rs
  - src/fs/svg.rs
  - src/fs/index.rs
  - src/fs/search.rs
  - src/fs/watch.rs
  - src/fs/video.rs
  - src/fs/heif.rs
  - src/file_manager1.rs
  - src/portal.rs
  - src/wayland_dnd.rs
  - src/places.rs
  - src/setup/update.rs
  - src/app.rs
  - src/app/**
  - .github/workflows/release.yml
verified: db68506
status: draft
---

# Requisitos no funcionales

Lumen es una aplicación de escritorio de un solo usuario: no tiene SLO de disponibilidad, ni RPO/RTO, ni retención de datos de servidor. El repositorio no declara objetivos numéricos de rendimiento; solo hay **límites de diseño** en el código y **mediciones** anotadas en comentarios. Esta tabla separa ambos y deja `TBD` donde ninguna fuente fija un objetivo.

## Objetivos

| Área | Objetivo | Medido por | Fuente | Actual |
|---|---|---|---|---|
| Disponibilidad (SLO) | No aplica: aplicación local sin servicio | — | — | — |
| Tamaño del binario | "Mucho más pequeño" que con wgpu; sin cifra | — | `Cargo.toml` (comentario de `eframe`), `[profile.release]`; [ADR 0001](../adr/0001-glow-opengl-backend-instead-of-wgpu.md) | TBD (owner: Angelbyte96) |
| Latencia de listado de carpeta | TBD (owner: Angelbyte96) | `LUMEN_LOG=1` imprime el tiempo de cada listado en stderr (`src/main.rs`) | — | sin medición registrada |
| Latencia de búsqueda rápida | TBD (owner: Angelbyte96) | — | — | 25-40 ms por consulta, 76 ms para una letra, con un millón de nombres de 35 letras, en release: medición anotada en el comentario de `src/fs/search.rs` |
| Escala del índice de salto rápido | TBD (owner: Angelbyte96) | — | — | `/` completo: 1,3 millones de entradas, unos 66 MB, 23 s con caché de disco frío y 2 s con caché caliente; solo carpeta personal y discos: 0,7 millones, 1 s en caliente (medición anotada en `src/fs/index.rs`) |
| Throughput de copia | TBD (owner: Angelbyte96) | — | — | sin medición registrada |
| Retención de datos | No aplica; lo guardado es solo configuración local ([config.md](../operations/config.md)) | — | — | `visited` conserva como máximo 200 carpetas (`src/places.rs:VISIT_LIMIT`) |
| Copias de seguridad (RPO/RTO) | No aplica | — | — | — |
| Privacidad | Sin telemetría; la red solo a pedido | — | `README.md`: "Code signing policy"; [ADR 0005](../adr/0005-linux-self-update-from-github-releases.md), [ADR 0007](../adr/0007-windows-self-update-renames-the-running-exe.md) | El único cliente HTTP (`ureq`, con `rustls` en Linux y Schannel en Windows, `src/setup/update.rs`) pregunta a GitHub al pulsar «Check for updates», o una vez al arrancar si «Check for updates on startup» está activada (apagada por defecto). Envía un GET sin identificadores, con `User-Agent: lumen/<versión>`. `zbus` solo habla con el bus de sesión local. "Send with Tailscale" envía archivos solo a pedido, a través de la CLI `tailscale` |

## Plataformas soportadas

| Plataforma | Versión | Fuente |
|---|---|---|
| Windows | 10 y 11, x86_64 | `README.md`: "Download"; `.github/workflows/release.yml` |
| Ubuntu / Debian (`.deb`) | Ubuntu 24.04 o posterior, Debian 13 (glibc 2.39 como mínimo) | `release.yml`: comentario del job `linux` |
| Linux genérico | x86_64 (`.tar.gz`) | `README.md`: "Download" |
| Compilador | Rust 1.95 o posterior, edición 2024 | `Cargo.toml: rust-version, edition` |
| Pantalla | Wayland o X11 en Linux | `Cargo.toml: eframe features` |
| Ventana mínima | 480 x 320 puntos | `src/config.rs:MIN_WINDOW` |
| Idiomas de la interfaz | Inglés y español (el del sistema por defecto) | `src/i18n/mod.rs:Language`, `src/i18n/es` |

No hay ARM ni macOS en los flujos de CI (`release.yml` solo construye x86_64).

## Límites de diseño en el código

Son topes de protección o de coste, no objetivos de servicio. Los valores salen de las constantes citadas.

| Límite | Valor | Código |
|---|---|---|
| Texto de la vista previa | 256 KiB | `src/fs/preview.rs:TEXT_LIMIT` |
| Imagen que se decodifica | hasta 50 MiB de archivo | `src/fs/preview.rs:IMAGE_LIMIT` |
| Memoria del decodificador de imágenes | 192 MiB | `src/fs/preview.rs:IMAGE_MEMORY_LIMIT` |
| Lado máximo de imagen decodificada | 2048 px | `src/fs/preview.rs:IMAGE_MAX_SIDE` |
| Lado de la primera página de un PDF | 1024 px | `src/fs/preview.rs:PDF_SIDE` |
| Tiempo de `pdftoppm`, `ffmpeg`/`ffprobe`, `heif-thumbnailer` | 10 s cada uno (en Linux) | `src/fs/preview.rs:PDF_TIMEOUT`, `src/fs/video.rs:TIMEOUT`, `src/fs/heif.rs:TIMEOUT` |
| Ayudante SVG: tiempo y memoria | 10 s y 512 MiB | `src/fs/svg.rs:TIMEOUT`, `MEMORY_LIMIT` |
| Anidamiento máximo de un SVG | 256 niveles | `src/fs/svg.rs:MAX_NESTING` |
| Miniaturas | 256 px de lado | `src/fs/thumbs.rs:THUMB_SIDE` |
| Carpetas vigiladas en vista aplanada | 5 000 | `src/fs/watch.rs:WATCH_LIMIT` |
| Profundidad de rastreo de una red compartida | 16 | `src/fs/index.rs:SHARE_DEPTH` |
| Lista de archivos soltados desde otra app (Wayland) | 4 MiB | `src/wayland_dnd.rs:MAX_LIST` |
| Escritura hacia la app receptora de un arrastre | 10 s | `src/wayland_dnd.rs:WRITE_LIMIT` |
| Llamada al portal de documentos | 10 s | `src/portal.rs:CALL_LIMIT` |
| Inactividad del servicio FileManager1 | 10 s | `src/file_manager1.rs:IDLE` |
| Ventanas por llamada de FileManager1 | 8 | `src/file_manager1.rs:MAX_WINDOWS` |
| Descarga de una actualización | 64 MiB; en Linux, el binario extraído, 256 MiB; la respuesta de la API, 1 MiB | `src/setup/update.rs:MAX_DOWNLOAD`, `MAX_BINARY`, `MAX_ANSWER` |
| Red de la actualización | 30 s para resolver, conectar, recibir la respuesta y por cada lectura; 10 min en total | `src/setup/update.rs:Https::new` |
| Lectura de discos del panel lateral | cada 5 s; en Windows las letras de unidad se miran cada 500 ms | `src/app.rs:DISKS_INTERVAL`, `MASK_INTERVAL` |
| Carpetas recientes en el panel lateral | 10 | `src/places.rs:RECENT_LIMIT` |

## Open questions

- ¿Hay objetivos de arranque, de listado o de tamaño de binario que el proyecto quiera fijar? Hoy solo existen mediciones en comentarios: TBD (owner: Angelbyte96).
- ¿Se quiere declarar soporte para ARM o para otras distribuciones aparte de las probadas en CI? TBD (owner: Angelbyte96).
