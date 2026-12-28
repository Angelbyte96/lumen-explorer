---
title: Previsualizaciones — flujos
owner: Angelbyte96
sources:
  - src/fs/preview.rs
  - src/fs/thumbs.rs
  - src/fs/svg.rs
  - src/fs/heif.rs
  - src/fs/video.rs
  - src/fs/pdf.rs
  - src/ui/preview.rs
  - src/ui/thumbnails.rs
  - src/app.rs
  - src/app/**
  - src/main.rs
verified: db68506
status: current
---

# Flujos

## Panel de vista previa: solo gana la petición más reciente

```mermaid
sequenceDiagram
    autonumber
    actor U as Usuario
    participant App as LumenApp
    participant P as Previewer
    participant W as Hilo de carga
    participant UI as ui preview
    U->>App: mantiene una flecha sobre fotos
    loop cada fotograma
        App->>App: sync_preview, PreviewPane shows falso
        App->>P: request(ruta, wake)
        P->>W: (id, ruta, wake)
    end
    W->>W: toma una peticion y descarta las ya encoladas
    W->>W: load(ruta)
    W-->>P: Preview con id y content
    W-->>App: wake, request_repaint
    App->>P: poll
    P-->>App: solo el Preview con el id mas reciente
    App->>App: pane content igual a Some(content) si pane path coincide
    App->>UI: show(pane)
    UI-->>U: texto, imagen, tabla de carpeta o informacion
```

Cómo se decide qué cargar (`preview::load`, en este orden):

```mermaid
flowchart TD
    start["load(ruta)"] --> meta{"metadata sigue enlaces"}
    meta -->|"error"| e1["Info: Cannot read"]
    meta -->|"carpeta"| folder["Folder: read_entries"]
    meta -->|"no es archivo regular"| e2["Info: Special file, no preview"]
    meta -->|"archivo"| pdf{"extension pdf"}
    pdf -->|"si"| pdfpage["pdf_page"]
    pdf -->|"no"| vid{"is_video"}
    vid -->|"si"| vidframe["video::frame con IMAGE_MAX_SIDE"]
    vid -->|"no"| heif{"is_heif"}
    heif -->|"si"| big1{"mayor que IMAGE_LIMIT"}
    big1 -->|"si"| e3["Info: Image larger than 50 MB"]
    big1 -->|"no"| heifpic["heif::picture, stored falso"]
    heif -->|"no"| svg{"is_svg"}
    svg -->|"si"| big2{"mayor que IMAGE_LIMIT"}
    big2 -->|"si"| e3
    big2 -->|"no"| svgpic["svg::picture, o Info: Cannot preview this image"]
    svg -->|"no"| img{"is_image"}
    img -->|"si"| big3{"mayor que IMAGE_LIMIT"}
    big3 -->|"si"| e3
    big3 -->|"no"| dec["decode_image, errores en Info"]
    img -->|"no"| text["read_text: Text o Info Binary file"]
```

Mensajes de `Content::Info` que produce `preview::load` (textos tal como están en el código):

| Situación | Mensaje |
|---|---|
| No se puede leer la entrada | "Cannot read: {0}" |
| Pipe, socket o dispositivo | "Special file: no preview" |
| Imagen, SVG o HEIF mayor que `IMAGE_LIMIT` | "Image larger than 50 MB: no preview" |
| `image::ImageError::Limits` | "Image too large to preview" |
| Otro error de decodificación | "Cannot read image: {0}" |
| SVG no dibujable, HEIF fallido | "Cannot preview this image" |
| `pdftoppm` no instalado (Linux) | "Install poppler-utils to preview PDFs" |
| PDF supera 10 s (Linux) | "This PDF takes too long to preview" |
| PDF falla | "Cannot preview this PDF" |
| `ffmpeg` no instalado (Linux) | "Install ffmpeg to preview videos" |
| Vídeo supera 10 s (Linux) | "This video takes too long to preview" |
| Vídeo falla | "Cannot preview this video" |
| `heif-thumbnailer` no instalado (Linux) | "Install heif-thumbnailer to preview HEIC and AVIF images" |
| HEIF supera 10 s (Linux) | "This image takes too long to preview" |
| Contenido binario | "Binary file: no preview" |

## SVG dibujado por un proceso auxiliar

```mermaid
sequenceDiagram
    autonumber
    participant Caller as preview load o thumbnail
    participant S as svg picture
    participant R as run_for
    participant H as Lumen auxiliar
    Caller->>S: picture(ruta, lado)
    S->>R: Command proc self exe, bandera, ruta, lado
    R->>H: arranca el proceso, stdin nulo
    H->>H: main detecta la bandera, svg helper
    H->>H: cap_memory 512 MiB
    H->>H: hilo con pila de 32 MiB, lee el archivo, draw
    alt dibujado
        H-->>R: 16 bytes de cabecera y rgba por stdout, exit 0
        R-->>S: bytes
        S->>S: decode valida longitud y lado
        S-->>Caller: Some(Picture)
    else fallo, sin memoria o tiempo agotado
        R-->>S: Failed o TimedOut, el proceso se mata
        S-->>Caller: None
    end
```

El proceso es Lumen mismo: en Linux se lanza `/proc/self/exe` (sigue funcionando aunque el binario se haya reemplazado o borrado); en otras plataformas `std::env::current_exe` (`svg::picture`). `src/main.rs` comprueba la bandera `--lumen-internal-draw-svg` antes que cualquier otro argumento y termina con el código de `svg::helper`. Motivo, según el comentario de `src/fs/svg.rs`: pocos bytes de SVG pueden pedirle a resvg minutos, gigabytes o una reserva que aborta el proceso (un patrón enorme, marcadores anidados), y su dibujo no se puede detener a medias; por eso se aísla, se acota y se mata. Además `svg::draw` no carga imágenes enlazadas o incrustadas, y descarta SVG con filtros.

## PDF, vídeo y HEIF mediante programas del sistema

```mermaid
sequenceDiagram
    autonumber
    participant L as preview load
    participant R as run_for
    participant X as Programa externo
    participant D as decode_reader_fit
    L->>R: Command con tiempo limite
    R->>X: spawn con stdin nulo y stdout por tuberia
    R->>R: hilo lector de stdout
    alt no esta instalado
        X-->>R: NotFound
        R-->>L: RunError Missing, Info Install ...
    else supera el tiempo
        R->>X: kill y wait
        R-->>L: RunError TimedOut, Info takes too long
    else termina con exito
        X-->>R: PNG por stdout
        R-->>L: bytes
        L->>D: decodificar y reducir al lado pedido
        D-->>L: Picture
    else termina con error
        R-->>L: RunError Failed, Info Cannot preview
    end
```

Particularidades (todas en `src/fs/`):

- **PDF** (`preview::pdf_page_with`): `pdftoppm -png -f 1 -l 1 -singlefile -scale-to 1024 <ruta>`. En Windows `fs::pdf::first_page_png` usa `Windows.Data.Pdf` (`PdfDocument`, `PdfPageRenderOptions`) sobre una página de PNG en memoria, con el lado más largo de `PDF_SIDE`.
- **Vídeo** (`video::frame_with`): primero `ffprobe` lee la duración (con la mitad del tiempo que queda); el fotograma se toma a una décima parte de la duración (`seek_for`), "past a black or fading start"; si la búsqueda falla porque se pasó del último fotograma o da tiempo agotado, se vuelve a leer desde el principio con el resto del tiempo. Un único presupuesto de 10 s cubre a ambos. En Windows se usa la miniatura del shell (`IShellItemImageFactory::GetImage` con `SIIGBF_THUMBNAILONLY`).
- **HEIF** (`heif::picture_with`): `heif-thumbnailer -s <lado> [-p] <./ruta> /dev/stdout`. Con `stored` verdadero (miniaturas de las tarjetas) usa la miniatura pequeña que el archivo puede traer, sin `-p`; el panel la pide con `stored` falso y decodifica la imagen. Las rutas se pasan como `./<ruta>` para que una que empiece por `-` no se lea como opción (también en ffprobe y ffmpeg). En Windows reutiliza `video::frame`.
- **Ventana de consola:** en Windows `run_for` usa `CREATE_NO_WINDOW` (0x0800_0000) para que no parpadee una consola.

## Miniaturas en las vistas Icons

```mermaid
sequenceDiagram
    autonumber
    participant G as icon_grid
    participant T as Thumbnails
    participant App as LumenApp
    participant P as Pool
    participant W as Hilo del pool
    G->>T: picture(entry) o held(carpeta)
    T-->>G: None o Held Nothing si falta
    T->>T: wanted agrega Job.Picture o Job.Peek
    App->>T: poll al final del fotograma
    T->>P: want(lista deduplicada, orden de dibujo)
    P->>W: notify_all
    W->>W: Queue take, thumbnail o peek
    W-->>P: (Job, Done) y wake
    App->>T: poll
    T->>P: done
    P-->>T: resultados, Queue finish
    T->>T: load_texture y evict
    T-->>App: request_repaint
    G->>T: picture(entry)
    T-->>G: textura lista
```

- La interfaz solo "dice qué hay en pantalla y falta" en cada fotograma; esa lista **reemplaza** la cola (`Queue::want`), de modo que al desplazarse rápido no se decodifican las fotos que quedaron atrás.
- `thumbs::thumbnail`: vídeo → `video::frame(path, THUMB_SIDE)`; solo imagen, SVG y HEIF pasan por el filtro de tamaño y de archivo regular (`metadata` sigue enlaces; FIFOs y dispositivos no se leen); SVG → `svg::picture`; HEIF → `heif::picture(..., stored = true)`; el resto → `preview::decode_fit(path, THUMB_SIDE)`.
- `thumbs::peek` (carpeta): lee la carpeta, omite entradas ocultas (`peek_skips`: nombre con punto o atributo oculto en Windows), cuenta como carpeta un enlace que apunta a una, y se queda con el primer archivo por nombre sin distinguir mayúsculas.
- Falla silenciosa: un archivo que no se puede leer simplemente conserva su icono de tipo (`pictures[key] = None`).

Ver también [options](../options/README.md) (`Inspector Layout`, `Inspector Font`, `Inspector Font Size`).
