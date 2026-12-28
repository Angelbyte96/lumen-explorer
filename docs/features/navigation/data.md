---
title: Navegación — modelo de datos
owner: Angelbyte96
sources:
  - src/app.rs
  - src/app/**
  - src/fs/entry.rs
  - src/fs/lister.rs
  - src/fs/count.rs
  - src/fs/watch.rs
  - src/folder_views.rs
  - src/ui/tree.rs
  - src/ui/view_size.rs
verified: db68506
status: current
---

# Modelo de datos

Lumen no tiene base de datos: el modelo son estructuras en memoria y un archivo de texto de configuración. Las estructuras de abajo son las de la navegación; el diagrama es un resumen de cómo se relacionan, no un esquema de tablas.

```mermaid
erDiagram
    TAB ||--|| VIEW : tiene
    TAB ||--|| HISTORY : tiene
    TAB ||--o| LOOK_APLICADO : recuerda
    VIEW ||--o{ ENTRY : lista
    VIEW ||--o{ TOTALS : "conteos Alt+R"
    VIEW ||--o{ TREE_OPEN : "carpetas desplegadas"
    TREE_OPEN ||--o{ ENTRY : "contenido leido"
    FOLDER_RULE ||--|| LOOK : guarda
    LOOK_APLICADO ||--|| LOOK : es
    TAB }o--o| FOLDER_RULE : "se abre con"
    VIEW {
        PathBuf current
        Vec_Entry entries
        Vec_usize rows
        Option_usize selected
        bool show_hidden
        bool show_system
        Sort sort
        String filter
        Vec_PathBuf flat
    }
    ENTRY {
        String name
        PathBuf path
        bool is_dir
        Option_u64 size
        Option_SystemTime modified
        bool hidden
        bool system
    }
    HISTORY {
        Vec_PathBuf back
        Vec_PathBuf forward
    }
    LOOK {
        ViewSize view
        Sort sort
    }
    FOLDER_RULE {
        PathBuf folder
        Scope scope
    }
    TOTALS {
        u64 folders
        u64 files
        u64 bytes
        u64 unreadable
    }
    TREE_OPEN {
        PathBuf folder
        Kids kids
        u64 newest
        bool wanted
    }
```

## Diccionario de datos

Todos los tipos son de Rust; las rutas de código dicen quién escribe cada campo.

### `Entry` — una fila de la lista

| Campo | Tipo | Significado | Valores válidos | Unidades | Lo escribe |
|---|---|---|---|---|---|
| `Entry.name` | `String` | Nombre del archivo o carpeta | Nombre sin ruta | — | `lister::read_folder` |
| `Entry.path` | `PathBuf` | Ruta completa | Absoluta | — | `lister::read_folder` |
| `Entry.is_dir` | `bool` | Es carpeta; un enlace a carpeta cuenta como carpeta, un enlace roto como archivo | `true`/`false` | — | `lister::read_folder` |
| `Entry.size` | `Option<u64>` | Tamaño del archivo; `None` en carpetas y si no se pudo leer | `None` o ≥ 0 | bytes | `lister::read_folder` |
| `Entry.modified` | `Option<SystemTime>` | Fecha de modificación | `None` si no se pudo leer | — | `lister::read_folder` |
| `Entry.hidden` | `bool` | Oculto: nombre con punto (todas las plataformas) o atributo oculto de Windows | — | — | `entry::is_hidden` |
| `Entry.system` | `bool` | Atributo de sistema de Windows; junto con `hidden` forma una entrada protegida | siempre `false` fuera de Windows | — | `entry::own_attributes` |

Código: `src/fs/entry.rs:Entry`, `src/fs/lister.rs:read_folder`.

### `Filters` — qué entradas se listan

| Campo | Tipo | Significado | Lo escribe |
|---|---|---|---|
| `Filters.hidden` | `bool` | Se muestran las entradas ocultas (Ctrl+H, o búsqueda escrita con punto) | `View::filters` desde `View.show_hidden` |
| `Filters.system` | `bool` | «Mostrar archivos del sistema» está activo: una entrada protegida se lista junto con las ocultas | `View::filters` desde `View.show_system` (`LumenApp::sync_show_system`) |

Regla (`Filters::allows`): una entrada no oculta siempre se lista; una oculta solo con `hidden`; una protegida (oculta y de sistema) solo con `hidden` y `system` a la vez. Código: `src/fs/entry.rs:Filters::allows`.

### `View` — lo que se ve en una pestaña

| Campo | Tipo | Significado | Valores válidos | Lo escribe |
|---|---|---|---|---|
| `current` | `PathBuf` | Carpeta cuyas entradas se muestran; solo cambia cuando un listado tiene éxito | ruta o marcador (`This PC`, `Recycle Bin`) | `View::apply_listing_at` |
| `entries` | `Vec<Entry>` | Entradas propias de la carpeta, ya ordenadas (carpetas primero, nombre sin distinguir mayúsculas) | — | `apply_listing_at`, `apply_refresh`, `apply_reread` |
| `rows` | `Vec<usize>` | Índices que pasan los filtros, en orden de pantalla; indexan `entries` y luego `kids` | — | `View::rebuild_rows` |
| `selected` | `Option<usize>` | Fila del cursor (índice en `rows`) | — | movimientos, clics, listados |
| `picks` | `HashSet<PathBuf>` | Entradas elegidas con Ctrl+A, Ctrl+clic o Mayús; por ruta para que un refresco no las mueva | vacío: la selección es solo el cursor | `toggle_pick`, `extend_to`, `select_all`… |
| `show_hidden` | `bool` | Ctrl+H; se hereda a pestañas nuevas | — | `View::toggle_hidden` |
| `show_system` | `bool` | Mostrar archivos del sistema (opción de la ventana) | — | `View::set_show_system` |
| `sort` | `Sort { column, descending }` | Orden; las carpetas siempre van arriba | `SortColumn`: Name, Type, Modified, Folders, Files, Size | `View::sort_by`; se reemplaza por la vista guardada al abrir otra carpeta (`LumenApp::apply`) |
| `filter` | `String` | Texto del filtro; vive en `View`, su comportamiento está en [Búsqueda](../search/flows.md) | — | `push_filter`, `pop_filter`, `clear_filter` |
| `totals` | `HashMap<PathBuf, Totals>` | Conteos de Alt+R por ruta; se descartan al cambiar de carpeta | — | `View::set_totals` |
| `tree` | `Tree` | Carpetas desplegadas (vista Árbol) | — | `View::toggle_open`, `apply_kids` |
| `kids` | `Vec<Entry>` | Contenido de las carpetas desplegadas (o, con Ctrl+E, todas las entradas listadas, que no se vuelven a unir al filtrar u ordenar) | — | `rebuild_rows`, `show_flat`, `merge_own` |
| `depths` | `Vec<usize>` | Profundidad de cada fila; vacío (todo 0) fuera de la vista Árbol | — | `rebuild_rows` |
| `flat`, `flat_found` | `Vec<PathBuf>`, `Vec<Entry>` | Raíces de Ctrl+E y lo que halló el recorrido; ver [Búsqueda](../search/data.md) | — | `set_flat`, `show_flat`, `apply_reread` |
| `last_elapsed` | `Option<Duration>` | Duración del último listado, mostrada en la barra de estado | — | `apply_listing_at`, `apply_refresh` |
| `error` | `Option<String>` | Línea de error roja; se borra a los 4 s (`NOTICE_TIME`) | — | listados fallidos y operaciones |

Código: `src/app/view.rs:View`. `layout_generation` es un contador privado que cambia con cada `rebuild_rows`; sirve para comparar una disposición con otra sin recorrer las filas.

### `Tab` — lo que guarda cada pestaña

| Campo | Tipo | Significado | Lo escribe |
|---|---|---|---|
| `view` | `View` | Ver arriba | — |
| `lister` | `Lister` | Peticiones de listado de la pestaña | `LumenApp::navigate_as` |
| `shown_id` | `u64` | Id del listado en pantalla; `lister.is_pending(shown_id)` indica que hay uno en curso | `LumenApp::apply` |
| `pending_nav` | `NavKind` | Cómo se inició el listado en curso: `New`, `Back`, `Forward`, `Refresh` | `LumenApp::navigate_as` |
| `select_after_load`, `select_path_after_load` | `Option<String>`, `Option<PathBuf>` | Entrada a seleccionar cuando llegue el listado (por nombre o por ruta) | `navigate_as`, `reload` |
| `history` | `History` | Listas atrás/adelante | `History::settle` |
| `view_size` | `ViewSize` | Posición del control deslizante en esta pestaña | acciones de zoom, `view_picker`, `LumenApp::apply` |
| `look_for` | `Option<(PathBuf, Look)>` | Carpeta cuya regla (o predeterminado) se aplicó y la vista tal como se aplicó o guardó | `LumenApp::apply`, `keep_rule` |
| `used` | `Instant` | Última vez en pantalla; alimenta «hace N min» de Buscar pestañas; no se guarda | `LumenApp::leave_tab` |

Otros campos de `Tab` (`flattener`, `refresher`, `flat_*`, `reread_*`, `own_ops`) pertenecen al Ctrl+E y se explican en [Búsqueda](../search/data.md). Código: `src/app/tabs.rs:Tab`.

### `Listing` y `ListError`

| Campo | Tipo | Significado | Lo escribe |
|---|---|---|---|
| `Listing.id` | `u64` | Número de petición; solo el mayor emitido se muestra | `Lister::request` |
| `Listing.path` | `PathBuf` | Carpeta pedida | `Lister::request` |
| `Listing.result` | `Result<Vec<Entry>, ListError>` | Entradas ordenadas, o el error | `lister::read_entries` |
| `Listing.elapsed` | `Duration` | Lo que tardó la lectura | `Lister::request` |
| `ListError` | enum | `NotFound`, `PermissionDenied`, `NotADirectory`, `Other(ruta, mensaje)`; su `Display` es el texto que ve la persona | `ListError::from_io` |

Código: `src/fs/lister.rs`.

### `Totals` — Alt+R

| Campo | Tipo | Significado | Unidades |
|---|---|---|---|
| `folders` | `u64` | Subcarpetas contadas hasta el fondo | cantidad |
| `files` | `u64` | Archivos, enlaces simbólicos y archivos especiales | cantidad |
| `bytes` | `u64` | Suma del tamaño de los archivos regulares | bytes |
| `unreadable` | `u64` | Subcarpetas que no se pudieron leer; su contenido falta | cantidad |

Los enlaces simbólicos cuentan como archivos y nunca se siguen; una carpeta en otro dispositivo (Linux) cuenta como carpeta pero no se recorre, para que `/` no recorra `/proc`. Escribe: `fs::count::count`. Código: `src/fs/count.rs:Totals`.

### `Tree` — vista Árbol

| Campo | Tipo | Significado | Lo escribe |
|---|---|---|---|
| `Open.kids` | `Kids::{Loading, Read(Vec<Entry>), Unreadable}` | Qué se sabe del contenido de una carpeta desplegada | `Tree::unfold`, `Tree::set` |
| `Open.newest` | `u64` | Id de la lectura más nueva pedida; los resultados con id menor se descartan | `Tree::started` |
| `Open.wanted` | `bool` | Hay que iniciar una lectura (recién desplegada, o su carpeta madre se listó otra vez) | `Tree::unfold`, `Tree::refresh`, `Tree::take_wanted` |

Código: `src/ui/tree.rs`.

### `History`

| Campo | Tipo | Significado | Valores | Lo escribe |
|---|---|---|---|---|
| `back` | `Vec<PathBuf>` | Carpetas a las que Atrás vuelve; la última es el destino | sin tope en el código | `History::settle` |
| `forward` | `Vec<PathBuf>` | Ídem para Adelante; se vacía con una navegación nueva | sin tope en el código | `History::settle` |

Código: `src/app/tabs.rs:History`. No se guarda en disco: se pierde al cerrar.

### Vista por carpeta: `Rule`, `Look`, `Scope`, `ViewSize`

| Campo | Tipo | Significado | Valores válidos | Lo escribe |
|---|---|---|---|---|
| `Rule.folder` | `PathBuf` | Carpeta de la regla (una regla por carpeta) | — | `FolderViews::set` |
| `Rule.scope` | `Scope` | `Folder`: solo ella; `Tree`: ella y sus subcarpetas sin regla propia | `Folder`, `Tree` | `FolderViews::set` |
| `Look.view` | `ViewSize` | Posición del control deslizante | 0–100; por debajo de 30 solo las posiciones 0, 10 y 20 | `ViewSize::new` |
| `Look.sort` | `Sort` | Columna y dirección | ver `View.sort` | — |
| `ViewSize` (cuerpo) | `u8` | Posición. Paradas: 0 Detalles, 10 Árbol, 20 Lista, 30 M Iconos, 65 L Iconos, 100 XL Iconos | 0–100 | `ViewSize::bigger`, `smaller`, `new` |

`ViewSize::new` fija a la parada más cercana cualquier valor menor que `ICONS` (30); desde 30 el valor se conserva y los iconos crecen de forma continua (`ViewSize::growth`). Cada paso de Ctrl+rueda/Ctrl+Más/Ctrl+Menos dentro de la rejilla mueve `STEP` = 5. Código: `src/folder_views.rs`, `src/ui/view_size.rs`.

### Archivo de configuración (lo que toca la navegación)

Formato `clave = valor` por línea en el archivo de configuración. Claves que escribe o lee la navegación (`src/config.rs:Config::parse`, `Config::to_text`):

| Clave | Contenido | Se escribe cuando |
|---|---|---|
| `tab = <ruta>` (repetida) y `active_tab = <n>` | Carpetas de las pestañas y la activa | al cerrar la ventana (`LumenApp::settings(true)`) |
| `view = <0-100>` | Vista predeterminada | al cambiarla («Establecer como predeterminada») |
| `show_hidden = <bool>` | Ctrl+H | al cambiarlo |
| `folder_view = <folder\|tree> <vista> <columna> <asc\|desc> <ruta>` | Una regla de vista por carpeta | al cambiarla; `FolderViews::merge` conserva las reglas que otra ventana escribió |
| `columns`, `hidden_columns`, `column_order` | Anchos, columnas ocultas y orden de las columnas de la tabla | al cambiarlos |

Las claves de Opciones (`load_on_startup`, `new_tab_show`, `character_key_action`, `show_system_files`) las documenta [Opciones](../options/README.md).

## Archivo de diseños

`layouts`, junto a `config`: líneas `clave = valor` en UTF-8, con o sin marca de orden de bytes. Un archivo que no es UTF-8 es un error de lectura y no se sobrescribe (`src/layouts.rs:read`). Las líneas desconocidas y las rotas se ignoran (`parse`).

Si el archivo tenía algo que la lectura no conserva (una línea desconocida o rota, una clave repetida, un diseño sin pestañas), la siguiente escritura copia antes el archivo anterior a `layouts.bak`, y no escribe nada si la copia falla. Las líneas en blanco y las que empiezan por `#` no cuentan.

| Clave | Pertenece a | Valor |
|---|---|---|
| `layout` | inicia un diseño | Nombre: una línea, sin espacios en los extremos, único sin distinguir mayúsculas; uno que repite otro anterior se lee como «NOMBRE (2)», «NOMBRE (3)»… |
| `window` | diseño | `ANCHOxALTO` sin zoom (opcional); no menor que el mínimo de la ventana |
| `maximized` | diseño | `true` o `false` |
| `active_tab` | diseño | Índice de la pestaña en pantalla |
| `tab` | inicia una pestaña | Ruta de la carpeta |
| `filter` | pestaña | Texto del filtro (opcional; se conservan sus espacios finales) |
| `flat` | pestaña | Carpeta aplanada con Ctrl+E (repetible) |

Un diseño sin pestañas no se lee ni se guarda. Una pestaña cuya ruta no cabe en una línea se omite, como en la sesión, y `active_tab` sigue a su pestaña o a la más cercana que quede (`keep_storable`).

## Reglas de dinero

No aplica: Lumen no maneja importes.

## Retención

- Historial atrás/adelante: solo en memoria, hasta cerrar la pestaña o la ventana.
- Pestañas abiertas: se guardan al cerrar la ventana; la última ventana cerrada es la que se reabre (`LumenApp::session`).
- Diseños: en el archivo `layouts` hasta que se borran desde el cuadro de diseños.
- Reglas de vista por carpeta: sin límite ni caducidad en el código. TBD (owner: Angelbyte96): ¿hace falta una poda de reglas de carpetas que ya no existen?

## Preguntas abiertas

- Tope del historial y de las reglas de vista por carpeta: ver arriba. TBD (owner: Angelbyte96).
