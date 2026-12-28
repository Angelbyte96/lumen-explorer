---
title: Lugares — modelo de datos
owner: Angelbyte96
sources:
  - src/places.rs
  - src/config.rs
  - src/ui/sidebar.rs
  - src/ui/drives_view.rs
  - src/ui/recycle_view.rs
  - src/recycle_bin.rs
  - src/app.rs
  - src/app/**
verified: db68506
status: current
---

# Modelo de datos

Lumen no tiene base de datos: los lugares son estructuras en memoria; solo `bookmark` y `visited` llegan al archivo de ajustes (formato general en [Opciones — datos](../options/data.md)). El diagrama resume cómo se relacionan; no es un esquema de tablas.

```mermaid
erDiagram
    CONFIG ||--o{ BOOKMARK : "bookmark"
    CONFIG ||--o{ VISIT : "visited"
    LUMENAPP ||--|| BOOKMARKS : tiene
    LUMENAPP ||--|| RECENTS : tiene
    LUMENAPP ||--|| VISITS : tiene
    LUMENAPP ||--o{ PLACE : places
    LUMENAPP ||--o{ DISK : "disks"
    BOOKMARKS ||--o{ BOOKMARK : contiene
    VISITS ||--o{ VISIT : contiene
    DISK ||--|| MOUNT : es
    DISK ||--o| USAGE : mide
    DISK ||--|| DRIVEINFO : describe
    DISK ||--|| DRIVEROW : "se muestra como"
    LUMENAPP ||--o{ RECYCLED : "recycled (Windows)"
    BOOKMARK {
        PathBuf path
    }
    VISIT {
        PathBuf path
        f64 score
        u64 at
    }
    PLACE {
        String label
        PathBuf path
        bool trash
        str icon
    }
    MOUNT {
        String label
        PathBuf path
    }
    USAGE {
        u64 total
        u64 free
    }
    DRIVEINFO {
        DriveKind kind
        String fs
    }
```

## Diccionario de datos

### Marcadores (`Bookmarks`)

| Campo | Tipo | Significado | Valores válidos | Escribe |
|---|---|---|---|---|
| `paths` | `Vec<PathBuf>` | Carpetas marcadas, en el orden en que se añadieron | sin repetidas (`from_paths`); nunca un marcador de lugar (`toggle_bookmark` lo descarta); sin validar que exista | `Bookmarks::toggle` (Ctrl+D, estrella, menú del panel o de la lista) |

Archivo: una línea `bookmark = <ruta>` por marcador; las líneas vacías se ignoran y una ruta con salto de línea o con espacios al principio o al final no se escribe (`one_line`). Con dos ventanas, `Config::merge` quita los marcadores que esta ventana quitó, suma los que añadió y conserva los que otra ventana añadió entretanto; tras guardar, la ventana adopta la lista mezclada (`LumenApp::save_settings`).

### Recientes (`Recents`)

| Campo | Tipo | Significado | Valores válidos | Escribe |
|---|---|---|---|---|
| `paths` | `Vec<PathBuf>` | Carpetas visitadas, la más reciente primero | como mucho `RECENT_LIMIT` = 10, sin repetidas | `Recents::visit`, tras un listado correcto que no es un refresco ni un marcador (`LumenApp::apply`) |

No se guarda en el archivo.

### Visitas (`Visit`, `Visits`)

| Campo | Tipo | Significado | Valores válidos | Escribe |
|---|---|---|---|---|
| `path` | `PathBuf` | La carpeta | única en `Visits` | `Visits::visit` |
| `score` | `f64` | Puntuación en el momento de `at` | finita y no negativa al leer (`parse_visit`) | `Visits::visit`: la anterior, decaída hasta `now`, más 1 |
| `at` | `u64` | Segundos Unix de la última visita | cualquier `u64` | `Visits::visit` (`unix_now`) |

La puntuación a un instante `now` es `score × 0.5^((now − at) / VISIT_HALF_LIFE)` (`faded`), con `VISIT_HALF_LIFE` = 14 días (1 209 600 s). Al pasar de `VISIT_LIMIT` = 200 entradas se descarta la de menor puntuación decaída. `from_list` conserva la visita más reciente de una ruta repetida.

Archivo: `visited = <puntuación> <segundos> <ruta>` por visita, escrito **solo al cerrar** (`settings(true)`); `merge_visits` junta las de las dos ventanas, deja la última de cada carpeta, recorta a 200 por puntuación decaída y ordena por fecha. El consumidor es el salto rápido del cuadro de ruta (`Visits::scores`, ver [Búsqueda](../search/README.md)).

### Lugares (`Place`)

| Campo | Tipo | Significado | Valores válidos | Escribe |
|---|---|---|---|---|
| `label` | `String` | Texto de la fila | nombre de la carpeta; «Trash», «This PC» o «Recycle Bin» según el idioma | `places()`, `with_this_pc`, `with_recycle_bin`; `rename_for_language` los renombra |
| `path` | `PathBuf` | A dónde lleva | una carpeta, o el marcador `This PC` / `Recycle Bin` | idem |
| `trash` | `bool` | Es la papelera de **Linux** | `true` solo para `Trash/files` | `places()` (no se pone en la Recycle Bin de Windows, ver [README](README.md)) |
| `icon` | `&'static str` | Nombre freedesktop del icono | `user-home`, `user-desktop`, `folder-download`, `folder-documents`, `folder-music`, `folder-pictures`, `folder-videos`, `user-trash`, `computer` | `places()`, `USER_DIR_ICONS` |

Orden fijo: This PC (solo Windows), carpeta personal, `Desktop`, `Downloads`, `Documents`, `Music`, `Pictures`, `Videos` (solo las que existen como carpeta), la papelera de Linux (si `cfg!(unix)`) y, en Windows, la Recycle Bin al final. Las rutas de `USER_DIRS` salen de las líneas `XDG_<CLAVE>_DIR="…"` de `user-dirs.dirs`: `$HOME/…` o ruta absoluta; si el valor es la propia carpeta personal significa «ninguna» y se omite (`named_user_dirs`). `XDG_TEMPLATES_DIR` (por defecto `~/Templates`) da la carpeta de plantillas de New ▸ (`templates_dir`).

### Marcadores de lugar

| Constante | Valor | Qué es | Código |
|---|---|---|---|
| `THIS_PC` | `This PC` | Ubicación de una pestaña que muestra las unidades (Windows). No es una carpeta: es una ruta relativa que ninguna función debe tratar como tal. | `src/places.rs:THIS_PC`, `this_pc`, `is_this_pc` |
| `RECYCLE_BIN` | `Recycle Bin` | Ubicación de una pestaña que muestra lo reciclado (Windows). | `src/places.rs:RECYCLE_BIN`, `recycle_bin`, `is_recycle_bin` |

`is_marker(path)` es verdadero para ambos: nada se crea, pega, suelta, vigila ni lista allí. `marker_label` da el título en el idioma activo; `named_marker(text)` convierte lo escrito en el cuadro de ruta («this pc», «recycle bin» o su traducción, sin distinguir mayúsculas) en el marcador, solo en Windows.

### Discos (Storage y This PC)

| Campo | Tipo | Significado | Valores válidos | Escribe |
|---|---|---|---|---|
| `Mount.label` | `String` | Fila de Storage | Linux: nombre del punto de montaje, o «File System» para `/`; Windows: «Etiqueta (C:)» o «Local Disk (C:)», «USB Drive (E:)», «Network Drive (Z:)» (`drive_label`, `network_label`) | `parse_mounts`, `disk_of` |
| `Mount.path` | `PathBuf` | Punto de montaje o raíz de la unidad | Linux: ruta unescapada (`unescape_mount`); Windows: `C:\` | idem |
| `Usage.total`, `Usage.free` | `u64` | Bytes totales y libres | `free` es lo disponible para el usuario (`f_bavail` en Linux; `GetDiskFreeSpaceExW` en Windows) | `places::usage` |
| `DriveInfo.kind` | `DriveKind` | `Local`, `Removable`, `Network`, `Cd`, `Other` | de `GetDriveTypeW`: 3, 2, 4, 5 y el resto | `DriveKind::from_win`; en Linux siempre `Local` (por defecto) |
| `DriveInfo.fs` | `String` | `NTFS`, `FAT32`…; vacío si se desconoce | de `GetVolumeInformationW`; vacío en Linux | `read_volume` |

`usage` es `None` cuando no se pudo leer el espacio. La lista se lee entera cada vez (`read_disks`) y reemplaza a la anterior (`apply_disks`). En Windows hay dos lecturas: `read_disks` (el panel y This PC) incluye las unidades de red y mide el espacio (`windows_disks(true, true)`), mientras que `disks()` (el alcance del salto rápido) las excluye y no mide nada (`windows_disks(false, false)`); las unidades de red del índice vienen de `network_mounts`.

En Linux, `network_mounts` (usado por el índice del salto rápido y no por el panel) recoge los montajes de tipo `nfs`, `nfs4`, `cifs`, `smb3`, `smbfs`, `fuse.sshfs`, `fuse.rclone`, `davfs`, `fuse.s3fs`, `ceph` y `glusterfs` (`NETWORK_TYPES`), más las carpetas de `fuse.gvfsd-fuse` cuyo nombre empieza por `smb-share:`, `sftp:`, `ftp:`, `dav:`, `davs:`, `nfs:` o `afp-volume:` (`is_gvfs_share`).

### Fila de unidad (`DriveRow`, This PC)

| Campo | Tipo | Significado | Escribe |
|---|---|---|---|
| `path`, `name` | `PathBuf`, `String` | La raíz de la unidad y su etiqueta | `drives_view::rows` |
| `kind` | `&'static str` | «Local Disk», «Removable Disk», «Network Drive», «CD Drive» o «Drive» (`DriveKind::name`) | `rows` |
| `fs` | `String` | Sistema de archivos | `rows` |
| `free`, `size` | `String` | Espacio libre y total, con `format_size`; vacíos si no se conoce el espacio | `rows` |
| `used`, `percent` | `Option<f32>`, `String` | Fracción en uso (0.0 a 1.0) y su texto: un decimal, y un entero pierde el «.0» («0%», «54.3%») | `used_fraction`, `percent_text` |
| `usage` | `Option<Usage>` | Los números detrás, para ordenar | `rows` |

Orden (`drives_view::sort`): sin cabecera pulsada, el de las letras; con una, la columna y la dirección (un clic en la misma columna invierte, en otra empieza ascendente: `DriveSort::clicked`); empata por ruta; una unidad sin espacio conocido va antes que las demás. Anchos iniciales `DEFAULT_WIDTHS` = 260, 130, 100, 110, 110, 140 puntos. Ni el orden ni los anchos se guardan: duran hasta salir.

### Entrada reciclada (`Recycled`, Recycle Bin)

El tipo `Recycled` (`info`, `data`, `original`, `name`, `location`, `size`, `deleted`, `is_dir`) lo define y documenta [Operaciones de archivos — datos](../file-operations/data.md). La vista añade:

| Dato | Significado | Código |
|---|---|---|
| Celdas (`cells`) | Nombre, ubicación original, tipo (el de la lista), fecha de borrado (`format_time`) y tamaño; el tamaño de una carpeta queda en blanco si el registro no lo trae | `src/ui/recycle_view.rs:cells` |
| `Picks` | Entradas elegidas, cursor y ancla, identificadas por la ruta de su contenido (`data`); `keep` descarta lo que ya no está tras releer | `src/ui/recycle_view.rs:Picks` |
| `RecycleSort` | Columna y dirección; por defecto lo más reciente primero (`NEWEST`: `Deleted`, descendente); empata por `data` | `src/ui/recycle_view.rs:RecycleSort`, `sort` |
| `SHOWN`, `ROLES`, `DEFAULT_WIDTHS` | De las seis columnas de la lista se usan las cinco primeras; con poco ancho cede primero Name y después Original Location; anchos iniciales 220, 200, 100, 140, 90 | `src/ui/recycle_view.rs` |

Tampoco se guardan el orden ni los anchos.

### Constantes que gobiernan la lectura

| Constante | Valor | Efecto | Código |
|---|---|---|---|
| `DISKS_INTERVAL` | 5 s | cada cuánto se vuelve a leer el espacio libre | `src/app.rs:DISKS_INTERVAL` |
| `MASK_INTERVAL` | 500 ms | cada cuánto se miran las letras de unidad (solo Windows; en otros sistemas `drive_mask` devuelve `None`) | `src/app.rs:MASK_INTERVAL`, `places::drive_mask` |
| `DISKS_WATCH` | 500 ms en Windows, 5 s en el resto | cada cuánto despierta la aplicación en reposo para preguntar al reloj | `src/app.rs:DISKS_WATCH` |
| Ancho del panel | 200 por defecto, de 140 a 360 | `Panel::left("sidebar")` | `src/app.rs:LumenApp::show_sidebar` |
| Alto de la barra de uso | 4 puntos | `USAGE_BAR_HEIGHT` | `src/ui/sidebar.rs` |

## Preguntas abiertas

- ¿Qué anchura mínima y máxima del panel lateral (140–360) es la decisión de diseño? Está en el código sin comentario. TBD (owner: Angelbyte96).

## Véase también

[Lugares](README.md) · [Estados](states.md) · [Flujos](flows.md) · [Opciones — datos](../options/data.md) · [Operaciones de archivos — datos](../file-operations/data.md)
