---
title: Previsualizaciones — estados
owner: Angelbyte96
sources:
  - src/fs/preview.rs
  - src/fs/thumbs.rs
  - src/fs/svg.rs
  - src/ui/preview.rs
  - src/ui/thumbnails.rs
  - src/app.rs
  - src/app/**
verified: db68506
status: current
---

# Estados

Ninguna de estas entidades tiene un campo de estado explícito; los estados se deducen de qué campos están presentes o vacíos. Cada diagrama lo indica.

## Panel de vista previa (`PreviewPane`)

> Inferred: `Cerrado`, `Cargando` y `Mostrando` se deducen de `LumenApp.preview_open`, `LumenApp.preview: Option<PreviewPane>` y `PreviewPane.content: Option<Content>`. `Mostrando` se subdivide por la variante de `Content`.

```mermaid
stateDiagram-v2
    [*] --> Cerrado
    Cerrado --> Cargando: Space con seleccion
    Cargando --> Mostrando: poll entrega el contenido
    Mostrando --> Cargando: otra seleccion o cambio en disco
    Cargando --> Cargando: otra seleccion antes de terminar
    Mostrando --> Cerrado: Space o menu de carpeta
    Cargando --> Cerrado: Space o menu de carpeta
    state Mostrando {
        [*] --> Carpeta
        [*] --> Texto
        [*] --> Imagen
        [*] --> Info
    }
```

| De | A | Disparador | Guarda | Código |
|---|---|---|---|---|
| Cerrado | Cargando | Space con el filtro vacío, o "Preview Panel" del menú de carpeta | `preview_open` pasa a cierto; si no hay entrada seleccionada (`selected_entry`) no se pide nada y el panel dice "Nothing selected" | `handle_action` (`Action::TypeChar(' ')`), `FolderMenuEvent::TogglePreview`, `LumenApp::sync_preview` |
| Cargando / Mostrando | Cargando | La selección se mueve, o la entrada cambia en disco | `PreviewPane::shows(entry)` es falso: ruta, tamaño o fecha distintos | `sync_preview` crea un `PreviewPane` nuevo y llama `Previewer::request` |
| Cargando | Mostrando | `Previewer::poll` entrega la respuesta más reciente | `pane.path == preview.path` (se descarta una respuesta de otra ruta) | `sync_preview` |
| Mostrando / Cargando | Cerrado | Space o "Preview Panel" otra vez | — | `handle_action`, `FolderMenuEvent::TogglePreview` |
| (cualquiera) | Cargando o vacío | Cambio de idioma | `LumenApp::rename_for_language` pone `self.preview = None` para volver a cargar con los textos nuevos | `src/app.rs` |

Variantes de `Content` dentro de `Mostrando` (`ui::preview::show`):

| Variante | Qué dibuja |
|---|---|
| `Folder(Ok)` | Tabla de solo lectura, ordenada y filtrada como la lista principal (`visible_rows`); "Empty folder" si no hay filas, y "{0} items" sobre la tabla. |
| `Folder(Err)` | El error, con el color de error del tema. |
| `Text { text, truncated }` | "Empty file" si está vacío, "Showing the first 256 KB" si se cortó, y el texto monoespaciado con el tamaño de Inspector Font Size. |
| `Image` | Textura creada en el primer dibujo (`get_or_insert_with`) y ajustada al panel (`shrink_to_fit`). |
| `Info(reason)` | El motivo en gris (ver los mensajes en [flujos](flows.md)). |

## Hilo de vista previa y solicitud más reciente

```mermaid
stateDiagram-v2
    [*] --> Esperando
    Esperando --> Cargando: llega una peticion
    Cargando --> Esperando: resultado enviado, wake
    Esperando --> [*]: el Previewer se descarta
```

| De | A | Disparador | Guarda | Código |
|---|---|---|---|---|
| Esperando | Cargando | `inbox.recv()` devuelve una petición | antes de cargar, descarta las peticiones ya encoladas y se queda con la última (`try_recv`) | `Previewer::new` |
| Cargando | Esperando | `load(&path)` termina y se envía un `Preview` | si el receptor ya no existe, el hilo termina | `Previewer::new` |

> Inferred: una carga en curso no se puede interrumpir (no hay bandera de cancelación en `load`); solo se evita empezar las peticiones que ya quedaron viejas. Las cargas de programas externos sí están acotadas por tiempo (`run_for`).

## Miniatura de un archivo (`Thumbnails.pictures`)

> Inferred: los estados se deducen de si la clave `(ruta, fecha)` está en `pictures` y de si su valor es `Some` o `None`, más la presencia del `Job` en `thumbs::Queue`.

```mermaid
stateDiagram-v2
    [*] --> SinPedir
    SinPedir --> Pedida: se dibuja la tarjeta, picture_at agrega a wanted
    Pedida --> EnCola: poll envia want al Pool
    EnCola --> EnCola: want posterior la mantiene o la reemplaza
    EnCola --> Leyendo: un hilo hace take
    EnCola --> SinPedir: want posterior ya no la incluye
    Leyendo --> ConImagen: thumbnail devuelve Some
    Leyendo --> SinImagen: thumbnail devuelve None
    ConImagen --> SinPedir: evict por antiguedad
    SinImagen --> [*]
    ConImagen --> [*]
```

| De | A | Disparador | Guarda | Código |
|---|---|---|---|---|
| SinPedir | Pedida | Se dibuja una tarjeta cuyo archivo tiene imagen propia | `thumbs::has_picture(path)` y no es carpeta; la clave `(ruta, fecha)` no está en `pictures` | `Thumbnails::picture`, `picture_at` |
| Pedida | EnCola | Después de dibujar, `Thumbnails::poll` envía la lista deduplicada al `Pool` | solo si hay algo pedido o ya se había enviado antes (una lista vacía limpia la cola) | `Thumbnails::poll`, `Pool::want` |
| EnCola | Leyendo | Un hilo del pool se despierta | `Queue::take` saca el primero y lo marca `running` | `thumbs::work` |
| EnCola | SinPedir | Siguiente `want` que no la incluye (la tarjeta salió de pantalla al hacer scroll) | `Queue::want` reemplaza `waiting` y deja fuera lo que ya está `running` | `thumbs::Queue::want` |
| Leyendo | ConImagen / SinImagen | `thumbs::thumbnail` termina | `None` cuando el archivo no es imagen, supera `IMAGE_LIMIT`, no es archivo regular (FIFO, dispositivo), o no se pudo leer o decodificar | `thumbs::thumbnail`, `Thumbnails::poll` |
| ConImagen | SinPedir | Hay más de `MAX_PICTURES` | solo la dibujada hace más tiempo y nunca la del último fotograma | `Thumbnails::evict`, `stale` |

`SinImagen` (`pictures[key] = None`) es terminal mientras la clave exista: el archivo conserva su icono de tipo y no se vuelve a pedir hasta que cambie su fecha de modificación (otra clave). `Queue.running` guarda el trabajo hasta que la interfaz toma el resultado (`Pool::done` llama `finish`), de modo que la interfaz, que lo sigue pidiendo, no lo reencola.

## Peek de una carpeta (`Thumbnails.peeks`)

Misma mecánica que la miniatura, con `Job::Peek`: `Held::Nothing` mientras no se haya leído, y después `Empty`, `OnlyFolders` o `File`. Cuando es `File`, la imagen de ese primer archivo se pide como una miniatura más (`Thumbnails::held` llama `picture_at`). Se expulsa por antigüedad al pasar `MAX_PEEKS` (`evict_peeks`).

## Proceso auxiliar de SVG

```mermaid
stateDiagram-v2
    [*] --> Lanzado: svg picture ejecuta Lumen con la bandera
    Lanzado --> Limitado: cap_memory aplicado
    Lanzado --> Rechazado: argumentos invalidos, codigo 2
    Lanzado --> Rechazado: cap_memory falla, codigo 3
    Limitado --> Dibujando: hilo con pila de 32 MiB
    Dibujando --> Entregado: draw ok, encode en stdout
    Dibujando --> Fallido: no dibujable, codigo 1
    Dibujando --> Abortado: sin memoria, aborta el proceso
    Dibujando --> Detenido: pasa TIMEOUT, lo mata run_for
    Entregado --> [*]
    Rechazado --> [*]
    Fallido --> [*]
    Abortado --> [*]
    Detenido --> [*]
```

| De | A | Disparador | Guarda | Código |
|---|---|---|---|---|
| Lanzado | Rechazado (2) | `helper` recibe argumentos que no son `<ruta> <lado>` | el lado debe estar entre 1 y 8192 | `svg::helper` |
| Lanzado | Rechazado (3) | `cap_memory` devuelve falso | — | `svg::helper` |
| Dibujando | Fallido (1) | `draw` devuelve `None` | anidamiento > `MAX_NESTING`, el SVG tiene filtros, no se puede leer, o el archivo supera `IMAGE_LIMIT` | `svg::draw`, `svg::nesting` |
| Dibujando | Detenido | pasan 10 s | `run_for` mata al proceso y devuelve `RunError::TimedOut` | `svg::picture_from` |
| Dibujando | Abortado | el proceso supera 512 MiB | el sistema aborta el proceso; sin volcado de memoria (`RLIMIT_CORE` 0, `PR_SET_DUMPABLE` 0 en Linux) | `svg::cap_memory` |
| Entregado | — | El padre decodifica los 16 bytes de cabecera y los píxeles | la longitud debe ser ancho × alto × 4 y ambos ≤ `side`, si no se descarta | `svg::decode` |

En cualquier salida que no sea `Entregado`, `svg::picture` devuelve `None`: el panel dice "Cannot preview this image" y las tarjetas conservan el icono de tipo.

## Hallazgos

1. **PDF y vídeo no respetan `IMAGE_LIMIT`.** `preview::load` aplica el tope de 50 MiB a HEIF, SVG e imágenes, pero no a PDF ni a vídeo; para ellos manda solo el tiempo (`PDF_TIMEOUT`, `video::TIMEOUT`). No es necesariamente un error (el programa externo lee solo lo que necesita), pero la documentación del README habla del límite solo para imágenes.
2. **La detección de binarios es mínima.** Todo archivo que no es imagen, SVG, HEIF, vídeo ni PDF se lee como texto; solo un byte NUL o UTF-8 inválido en los primeros 256 KiB lo marca como "Binary file: no preview" (`preview::read_text`). Un binario sin ninguno de los dos en ese bloque se mostraría como texto. Es coherente con el diseño (no hay lista de extensiones de texto), pero conviene confirmarlo.
3. **Windows sin extensiones HEIF/AV1 no tiene mensaje específico.** `heif_content` devuelve "Cannot preview this image" en ese caso (el README lo reconoce: "without them they have no picture").
