---
title: Previsualizaciones — datos
owner: Angelbyte96
sources:
  - src/fs/preview.rs
  - src/fs/thumbs.rs
  - src/fs/svg.rs
  - src/fs/heif.rs
  - src/fs/video.rs
  - src/ui/preview.rs
  - src/ui/thumbnails.rs
verified: db68506
status: current
---

# Datos

Todo vive en memoria; no hay archivos de configuración ni caché en disco propios de esta función. Las texturas y los resultados se pierden al cerrar la ventana.

> Inferred: que no haya caché en disco se deduce de que ni `src/fs/thumbs.rs` ni `src/ui/thumbnails.rs` escriben archivos; la clave de caché (ruta, fecha de modificación) es solo de memoria.

## Modelo

```mermaid
erDiagram
    PREVIEWER ||--o{ PREVIEW : "devuelve"
    PREVIEW ||--|| CONTENT : "contiene"
    CONTENT ||--o| PICTURE : "variante Image"
    PREVIEWPANE ||--o| CONTENT : "guarda el cargado"
    POOL ||--o{ JOB : "cola de lectura"
    JOB ||--|| DONE : "resultado"
    DONE ||--o| PICTURE : "variante Picture"
    DONE ||--o| PEEK : "variante Peek"
    THUMBNAILS ||--o{ LOADED : "pictures por clave"
    THUMBNAILS ||--o{ PEEK : "peeks por clave"
    PICTURE {
        usize_2 size
        u32_2 original
        u8_list rgba
    }
    PREVIEWPANE {
        PathBuf path
        u64 size
        SystemTime modified
        Content content
        TextureHandle texture
    }
    LOADED {
        TextureHandle texture
        Vec2 size
        u64 drawn
    }
```

## Diccionario de datos

### Contenido del panel (`src/fs/preview.rs`)

| Entidad.campo | Tipo | Significado | Valores válidos | Unidades | Escrito por |
|---|---|---|---|---|---|
| `Content` | enum | Lo que muestra el panel para una entrada | `Folder(Result<Vec<Entry>, String>)`, `Text { text, truncated }`, `Image(Picture)`, `Info(String)` | — | `preview::load` |
| `Picture.size` | `[usize; 2]` | Ancho y alto de `rgba`, tras reducir | ≥ 1 | píxeles | `decode_reader_fit`, `svg::draw`, `video::frame`, `heif::picture` |
| `Picture.original` | `[u32; 2]` | Ancho y alto del archivo mismo | ≥ 1 | píxeles. En HEIF y en vídeo de Windows (miniatura del shell), `original` es el tamaño de la imagen devuelta, no el del archivo | los mismos |
| `Picture.rgba` | `Vec<u8>` | Píxeles RGBA sin premultiplicar, 4 bytes por píxel | longitud = ancho × alto × 4 | bytes | los mismos |
| `Preview.id` | `u64` | Número de la petición; solo la más reciente se entrega | creciente desde 1 | — | `Previewer::request` |
| `Preview.path` | `PathBuf` | Ruta a la que responde | — | — | `Previewer` (hilo) |
| `PreviewPane.path` / `size` / `modified` | `PathBuf` / `Option<u64>` / `Option<SystemTime>` | La entrada tal como estaba al pedir la vista previa; si cambian en disco, se vuelve a cargar | — | bytes / fecha | `PreviewPane::new`; `PreviewPane::shows` los compara |
| `PreviewPane.content` | `Option<Content>` | `None` mientras el hilo carga | — | — | `LumenApp::sync_preview` |
| `PreviewPane.texture` | `Option<TextureHandle>` | Imagen subida a la GPU en el primer dibujo (`"lumen_preview"`, filtro lineal) | — | — | `ui::preview::show` |

### Límites y constantes

| Constante | Valor | Qué limita | Código |
|---|---|---|---|
| `TEXT_LIMIT` | 256 × 1024 bytes | Texto leído de un archivo; el resto no se muestra ("Showing the first 256 KB") | `src/fs/preview.rs` |
| `IMAGE_LIMIT` | 50 × 1024 × 1024 bytes | Imagen, SVG y HEIF por encima no se decodifican (mensaje "Image larger than 50 MB: no preview"); también se aplica en las miniaturas y dentro del proceso auxiliar de SVG | `src/fs/preview.rs`, `src/fs/thumbs.rs`, `src/fs/svg.rs` |
| `IMAGE_MEMORY_LIMIT` | 192 × 1024 × 1024 bytes | RAM que puede usar el decodificador de `image`; mayor da "Image too large to preview" | `src/fs/preview.rs` |
| `IMAGE_MAX_SIDE` | 2048 px | Lado más largo tras reducir una imagen (la reducción solo baja, nunca sube) | `src/fs/preview.rs` |
| `PDF_SIDE` | 1024 px | Lado más largo de la primera página de un PDF | `src/fs/preview.rs` |
| `PDF_TIMEOUT` | 10 s (solo fuera de Windows) | Un PDF que tarda más se deja sin vista previa | `src/fs/preview.rs` |
| `heif::TIMEOUT` | 10 s (solo fuera de Windows) | `heif-thumbnailer` | `src/fs/heif.rs` |
| `video::TIMEOUT` | 10 s (solo fuera de Windows) | Un solo presupuesto para `ffprobe` y todas las ejecuciones de `ffmpeg` juntas | `src/fs/video.rs` |
| `svg::TIMEOUT` | 10 s | El proceso auxiliar de SVG | `src/fs/svg.rs` |
| `svg::MEMORY_LIMIT` | 512 × 1024 × 1024 bytes | Espacio de direcciones (`RLIMIT_AS`, Unix) o memoria comprometida (objeto de trabajo, Windows) del auxiliar | `src/fs/svg.rs` |
| `svg::MAX_NESTING` | 256 niveles | Anidamiento de elementos más allá del cual no se dibuja | `src/fs/svg.rs` |
| `svg::STACK` | 32 × 1024 × 1024 bytes | Pila reservada del hilo que dibuja | `src/fs/svg.rs` |
| `THUMB_SIDE` | 256 px | Lado más largo de una miniatura | `src/fs/thumbs.rs` |
| `MAX_PICTURES` | 256 | Texturas guardadas como máximo (unos 64 MiB en el peor caso) | `src/ui/thumbnails.rs` |
| `MAX_PEEKS` | 4096 | Peeks de carpeta guardados | `src/ui/thumbnails.rs` |
| `threads()` | `available_parallelism` acotado a 1–4 (2 si no se conoce) | Hilos del `Pool` de miniaturas | `src/ui/thumbnails.rs` |

El proceso auxiliar acepta como lado entre 1 y 8192 (`svg::helper`); cualquier otro argumento termina con código 2.

### Tipos que cada decodificador reconoce

| Tipo | Extensiones | Decisión | Código |
|---|---|---|---|
| Imagen | `png`, `jpg`, `jpeg`, `webp`, `gif`, `bmp`, `ico`, `tif`, `tiff` (un GIF muestra su primer fotograma) | por extensión; el formato real sale de los bytes (`with_guessed_format`), así que un PNG llamado `.jpg` funciona | `preview::is_image`, `decode_fit` |
| SVG | `svg` | por extensión, sin distinguir mayúsculas | `svg::is_svg` |
| HEIF | `heic`, `heif`, `avif` | por extensión | `heif::is_heif` |
| Vídeo | `mp4`, `m4v`, `mkv`, `webm`, `mov`, `avi`, `wmv`, `flv`, `mpg`, `mpeg`, `3gp`, `ogv`; `.ts` queda fuera porque suele ser TypeScript | por extensión | `video::is_video` |
| PDF | `pdf` | por extensión; solo el panel lo muestra (las miniaturas de las vistas Icons no incluyen PDF) | `preview::load`, `thumbs::has_picture` |
| Texto | cualquier otro archivo | se lee y es texto si no contiene byte NUL y es UTF-8 válido; si el límite corta un carácter multibyte se descarta su primera mitad | `preview::read_text` |

### Miniaturas de las vistas Icons

| Entidad.campo | Tipo | Significado | Valores válidos | Escrito por |
|---|---|---|---|---|
| `thumbs::Peek` | enum | Qué asoma de una carpeta | `Empty`, `OnlyFolders`, `File(PathBuf, Option<SystemTime>)` (primer archivo por nombre sin distinguir mayúsculas, y su fecha) | `thumbs::peek` |
| `thumbs::Job` | enum | Algo que leer, con la fecha por la que se pidió para archivarlo bajo ella aunque cambie | `Picture(PathBuf, Option<SystemTime>)`, `Peek(PathBuf, Option<SystemTime>)` | `Thumbnails::picture_at`, `held` |
| `thumbs::Done` | enum | Resultado de un `Job` | `Picture(Option<Picture>)`, `Peek(Peek)` | `thumbs::work` |
| `thumbs::Queue` | struct | `waiting` (más necesario primero), `running` (leyéndose o ya leído y aún sin tomar), `closed` | — | `Queue::want`, `take`, `finish` |
| `Thumbnails.pictures` | `HashMap<(PathBuf, Option<SystemTime>), Option<Loaded>>` | `Some(Loaded)` = textura lista; `None` = leído y sin imagen propia (queda su icono de tipo) | — | `Thumbnails::poll` |
| `Thumbnails.peeks` | `HashMap<Key, (Peek, Cell<u64>)>` | Qué contiene cada carpeta y en qué `poll` se dibujó por última vez | — | `Thumbnails::poll` |
| `Held` | enum | Cómo se dibuja lo que asoma de una carpeta | `Nothing`, `Folders`, `Picture(TextureId, Vec2)`, `File(Entry)` | `Thumbnails::held` |
| Peek: entradas omitidas | — | Las ocultas (nombre con punto o atributo oculto en Windows) | — | `thumbs::peek_skips` |

## Reglas de dinero

No aplica.

## Retención

En memoria: hasta `MAX_PICTURES` texturas y `MAX_PEEKS` peeks; las dibujadas hace más tiempo salen primero y nunca una dibujada en el último fotograma ni recién leída (`Thumbnails::stale`). Una entrada en pantalla puede pasar del tope para no pedirla otra vez en bucle (`Thumbnails::evict`). El panel guarda solo la textura de la entrada seleccionada.

## Preguntas abiertas

- TBD (owner: Angelbyte96): los mensajes dicen "50 MB" y "256 KB", mientras que las constantes son 50 MiB (`50 * 1024 * 1024`) y 256 KiB (`256 * 1024`). ¿Se quiere unificar las unidades en la documentación y los textos?
