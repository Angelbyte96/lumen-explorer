---
title: Previsualizaciones y miniaturas
owner: Angelbyte96
sources:
  - src/fs/preview.rs
  - src/fs/thumbs.rs
  - src/fs/pdf.rs
  - src/fs/svg.rs
  - src/fs/heif.rs
  - src/fs/video.rs
  - src/ui/preview.rs
  - src/ui/thumbnails.rs
  - src/ui/icon_grid.rs
  - src/app.rs
  - src/app/**
verified: db68506
status: current
---

# Previsualizaciones y miniaturas

Dos superficies que muestran el contenido de una entrada sin abrirla, ambas con la lectura fuera del hilo de la interfaz:

- **Panel de vista previa** (Space, o "Preview Panel" en el menú de carpeta): sigue la entrada seleccionada y muestra el contenido de una carpeta, el texto de un archivo, una imagen, la primera página de un PDF, un fotograma de un vídeo, o solo sus detalles cuando no hay nada que mostrar. Dónde se abre lo decide Inspector Layout ([options](../options/README.md)).
- **Miniaturas en las vistas Icons** (M, L, XL): la imagen propia de cada archivo gráfico o un fotograma de cada vídeo, y por cada carpeta lo que asoma de su interior (su primer archivo).

Quien lo usa: cualquier persona que navegue con la vista de iconos o con el panel abierto. Casos de uso:

- Ver el texto (los primeros 256 KiB) o la imagen de la entrada seleccionada con Space (`LumenApp::sync_preview`).
- Ver la primera página de un PDF, un fotograma de un vídeo o una foto HEIC/AVIF, apoyándose en programas del sistema (`pdftoppm`, `ffmpeg`/`ffprobe`, `heif-thumbnailer` en Linux; APIs de Windows en Windows).
- Ver SVG dibujados por un proceso auxiliar con límites de memoria y tiempo (`fs::svg::picture`).
- Ver en las vistas Icons solo las tarjetas visibles, pidiendo primero las más necesarias (`fs::thumbs::Pool::want`).

## Componentes (C4 nivel 3)

```mermaid
flowchart TB
    subgraph ui["Interfaz (hilo de la ventana)"]
        app["LumenApp: sync_preview y thumbnails.poll"]
        pane["ui/preview.rs: PreviewPane y show"]
        thumbs_ui["ui/thumbnails.rs: Thumbnails"]
        grid["ui/icon_grid.rs: picture y held"]
    end
    subgraph worker["Hilos de segundo plano"]
        prev["fs/preview.rs: Previewer y load"]
        pool["fs/thumbs.rs: Pool, thumbnail y peek"]
    end
    subgraph decoders["Decodificadores"]
        img["image crate: decode_fit"]
        svg["fs/svg.rs: picture y helper"]
        heif["fs/heif.rs"]
        vid["fs/video.rs"]
        pdf["fs/pdf.rs (solo Windows)"]
    end
    app --> pane
    app -->|"request y poll"| prev
    grid --> thumbs_ui
    app -->|"poll cada fotograma"| thumbs_ui
    thumbs_ui -->|"want y done"| pool
    prev --> img
    prev --> svg
    prev --> heif
    prev --> vid
    prev --> pdf
    pool --> img
    pool --> svg
    pool --> heif
    pool --> vid
    svg -->|"Lumen relanzado con --lumen-internal-draw-svg"| helper["Proceso auxiliar SVG (externo, es Lumen mismo)"]
    heif -->|"heif-thumbnailer"| ext1["libheif (externo)"]
    vid -->|"ffprobe y ffmpeg"| ext2["ffmpeg (externo)"]
    prev -->|"pdftoppm"| ext3["poppler-utils (externo)"]
```

| Componente | Responsabilidad | Código |
|---|---|---|
| `Previewer` | Un hilo que atiende todas las peticiones del panel y salta siempre a la más nueva; `request` y `poll`. | `src/fs/preview.rs` |
| `preview::load` | Decide qué mostrar para una ruta (carpeta, PDF, vídeo, HEIF, SVG, imagen, texto, o información) y aplica los límites. | `src/fs/preview.rs` |
| `preview::run_for` | Ejecuta un programa externo, lee su salida en otro hilo y lo mata pasado el tiempo permitido. | `src/fs/preview.rs` |
| `fs::pdf` | Primera página de un PDF con `Windows.Data.Pdf` (solo Windows). | `src/fs/pdf.rs` |
| `fs::svg` | Dibuja SVG con `resvg` en un proceso auxiliar acotado; verifica la profundidad de anidamiento. | `src/fs/svg.rs`, arranque en `src/main.rs` |
| `fs::heif` | HEIC y AVIF: `heif-thumbnailer` en Linux, la miniatura del shell en Windows. | `src/fs/heif.rs` |
| `fs::video` | Un fotograma de un vídeo: `ffprobe` + `ffmpeg` en Linux, miniatura del shell en Windows. | `src/fs/video.rs` |
| `thumbs::Pool` | Hilos (1 a 4) que leen miniaturas y "peeks" de carpeta; la lista pedida reemplaza la cola. | `src/fs/thumbs.rs` |
| `ui::preview` | `PreviewPane` (estado del panel) y su dibujo: cabecera con detalles, y cuerpo según `Content`. | `src/ui/preview.rs` |
| `ui::thumbnails::Thumbnails` | Texturas de miniaturas y peeks con clave (ruta, fecha de modificación); expulsa las menos usadas. | `src/ui/thumbnails.rs` |

## Depende de / usado por

- Usa: la crate `image` (PNG, JPEG, WebP, GIF, BMP, ICO, TIFF, sin características por defecto, `Cargo.toml`) y `resvg` para SVG; `egui` para texturas; `fs::lister::read_entries` para el listado de la carpeta previsualizada; `ui::file_list` para la tabla de la carpeta (`COLUMNS`, `name_label`, `count_cols`).
- Programas externos opcionales en Linux: `pdftoppm` (poppler-utils), `ffmpeg` y `ffprobe`, `heif-thumbnailer`. Si faltan, el panel dice cuál instalar (`Content::Info`).
- Lo usan: la vista de iconos (`ui::icon_grid`, tarjetas con `Thumbnails::picture` y `held`); [file-operations](../file-operations/README.md) reutiliza `ui::preview::plural` en la tarjeta de `ui::confirm`; las dimensiones de la tarjeta de confirmación se leen aparte de la cabecera de la imagen (`ui::confirm::dimensions`).
- Ver también la selección en [navigation](../navigation/README.md), de la que `selected_entry` decide qué se previsualiza.

## Ver también

[Datos](data.md) · [Estados](states.md) · [Flujos](flows.md) · [Opciones](../options/README.md) (Inspector Layout, Inspector Font, Inspector Font Size)
