---
title: Búsqueda — modelo de datos
owner: Angelbyte96
sources:
  - src/fs/index.rs
  - src/fs/search.rs
  - src/fs/flat.rs
  - src/ui/tab_search.rs
  - src/ui/path_popup.rs
  - src/places.rs
  - src/app.rs
  - src/app/**
verified: db68506
status: current
---

# Modelo de datos

Todo vive en memoria, salvo la lista de carpetas visitadas (`visited`), que se guarda en el archivo de configuración. El índice del salto rápido no se escribe en disco.

```mermaid
erDiagram
    CRAWLER ||--|| INDEX : llena
    INDEX ||--o{ NODE : contiene
    NODE }o--o| NODE : "padre"
    SCOPE ||--|| RULES : incluye
    CRAWLER }o--|| SCOPE : "rastrea"
    SEARCHER ||--o{ HIT : produce
    HIT }o--|| NODE : "apunta a"
    VISIT }o--o{ HIT : "mejora el orden de"
    WALK ||--o{ ENTRY : encuentra
    REREAD ||--o{ ENTRY : "relee"
    TAB_ENTRY }o--|| TAB : "describe"
    NODE {
        u32 start
        u32 len
        u32 parent
        u16 depth
        u8 flags
    }
    HIT {
        u32 id
        PathBuf path
        bool is_dir
        bool hidden
        bool system
        Vec_Range ranges
    }
    VISIT {
        PathBuf path
        f64 score
        u64 at
    }
    RULES {
        Vec_String skip_names
        Vec_PathBuf skip_paths
        Vec_PathBuf mounts
        bool share
        Vec_PathBuf shares
    }
    WALK {
        Vec_Entry found
        Vec_PathBuf folders
    }
    REREAD {
        Vec_folders folders
        Vec_PathBuf gone
        Walk walked
        Vec_PathBuf replaced
    }
    TAB_ENTRY {
        String label
        String path
        Option_Duration idle
    }
```

## Diccionario de datos

### `Index` y `Node` — el índice del salto rápido

| Campo | Tipo | Significado | Valores válidos | Unidades | Lo escribe |
|---|---|---|---|---|---|
| `Index.names` | `String` | Todos los nombres, uno tras otro | — | bytes UTF-8 | `Index::add` |
| `Index.nodes` | `Vec<Node>` | Una entrada por archivo o carpeta; el índice en este vector es el id (`u32`) | — | — | `Index::add` |
| `Node.start`, `Node.len` | `u32` | Dónde está su nombre en `names` | — | bytes | `Index::add` |
| `Node.parent` | `u32` | Id del padre; `u32::MAX` (`ROOT`) en una raíz, cuyo nombre es su ruta completa | — | — | `Index::add` |
| `Node.depth` | `u16` | Carpetas hasta la raíz | satura en `u16::MAX` | niveles | `Index::add` |
| `Node.flags` | `u8` | Bits: `DIR` = 1, `HIDDEN` = 2, `SYSTEM` = 4 | — | — | `Index::add` |

Reglas de `Index::add`: una entrada dentro de una carpeta oculta cuenta como oculta; dentro de una carpeta protegida (oculta y de sistema) cuenta como protegida, para que una búsqueda nunca saque `System Volume Information\...` suelta. Los registros ocupan 16 bytes con o sin `depth` (comentario de `Node`). Código: `src/fs/index.rs`.

### `Scope`, `Rules` — qué se rastrea

| Campo | Tipo | Significado | Valor | Lo escribe |
|---|---|---|---|---|
| `Scope.roots` | `Vec<PathBuf>` | Raíces locales, rastreadas juntas | Linux: la carpeta personal y los otros discos, salvo `/`, los que la contienen y los que están dentro de ella; Windows: todas las unidades (menos las de red, que van aparte) | `index::scope` |
| `Scope.network` | `Vec<PathBuf>` | Recursos de red; cada uno en su propio hilo | de `places::network_mounts()` | `index::scope` |
| `Rules.skip_names` | `Vec<String>` | Carpetas que nunca se rastrean, vayan donde vayan | `node_modules`, `.git`, `target`, `.cache` (`SKIPPED_NAMES`), y en Windows también `AppData` | `index::scope` |
| `Rules.skip_paths` | `Vec<PathBuf>` | Carpetas excluidas por ruta | Linux: los recursos de red; Windows: `Windows`, `Program Files`, `Program Files (x86)`, `ProgramData`, `$Recycle.Bin`, `System Volume Information`, `Recovery`, `PerfLogs` en cada unidad (`WINDOWS_SYSTEM`) | `index::scope` |
| `Rules.mounts` | `Vec<PathBuf>` | Puntos de montaje en los que el rastreo puede entrar | Linux: los discos; Windows: ninguno | `index::scope` |
| `Rules.share` | `bool` | Es el rastreo de un recurso de red: se siguen los enlaces, pues gvfs muestra un enlace a carpeta como carpeta, y se corta a `SHARE_DEPTH` | `true` solo en `Crawler::start` para cada recurso | `Crawler::start` |
| `SHARE_DEPTH` | `usize` | Profundidad máxima de un recurso de red | 16 | constante |
| `Rules.shares` | `Vec<PathBuf>` | Cimas de los recursos de red: un enlace que apunta dentro de uno nunca se consulta con `stat`, para que un recurso colgado no detenga el rastreo | — | `index::scope` |

Código: `src/fs/index.rs:scope`, `Scope`, `Rules`. Un recurso de red cuyo contenido es todo un sistema Linux (`proc`, `etc` y `usr` en la raíz) solo aporta `home` (`read_folder`, `LINUX_ROOT`).

### `Hit` — un resultado

| Campo | Tipo | Significado | Lo escribe |
|---|---|---|---|
| `Hit.id` | `u32` | Id del nodo en el `Index` | `search_unless` |
| `Hit.path` | `PathBuf` | Ruta completa (se reconstruye subiendo por los padres con `Index::path`) | `search_unless` |
| `Hit.is_dir`, `Hit.hidden`, `Hit.system` | `bool` | Tal como los guardó el índice | `search_unless` |
| `Hit.ranges` | `Vec<Range<usize>>` | Rangos de bytes del nombre que coincidieron, para resaltarlos; vacío en las entradas listadas por estar en la primera carpeta encontrada | `search::letters` |

Código: `src/fs/search.rs:Hit`.

### Orden de los resultados (`Found`, `rank`)

La búsqueda recorre todo el índice y se queda con los mejores `limit` (el cuadro pide `RESULTS` = 50). Criterios, en este orden (`src/fs/search.rs:rank`):

| Orden | Criterio | Fuente del valor |
|---|---|---|
| 1 | Primero las carpetas visitadas (puntuación > 0) | `Visits::scores` (`frecent`) |
| 2 | Mejor calidad: 3 el nombre entero, 2 su comienzo, 1 las letras juntas, 0 las letras separadas | `search::quality` |
| 3 | Mayor puntuación de visitas | `frecent` |
| 4 | Con las letras separadas, las más cercanas entre sí: menos letras entre la primera y la última marcadas (0 si están juntas) | `search::spread` |
| 5 | La más superficial (menor `depth`) | `Index::depth` |
| 6 | El id menor (el primero que halló el rastreo) | `Found.id` |

Después de los mejores, si alguno es carpeta, se añaden (hasta completar `limit`) las entradas que contiene la primera carpeta hallada, carpetas primero y luego por nombre, sin marcar letras. Los ocultos solo se incluyen con Ctrl+H activo o si la consulta empieza con punto; los protegidos exigen además «Mostrar archivos del sistema» (`Filters`). Las raíces del rastreo (`/`, `C:\`) no son resultados.

### `Visit` — carpetas visitadas

| Campo | Tipo | Significado | Valores | Lo escribe |
|---|---|---|---|---|
| `Visit.path` | `PathBuf` | Carpeta visitada | — | `Visits::visit` |
| `Visit.score` | `f64` | Puntuación en el momento `at`: cada visita suma 1 a la puntuación decaída | ≥ 1 | `Visits::visit` |
| `Visit.at` | `u64` | Cuándo se visitó | segundos Unix | `Visits::visit` |

La puntuación a un instante dado es `score × 0,5^((ahora − at) / VISIT_HALF_LIFE)`, con `VISIT_HALF_LIFE` = 14 días (`places::faded`). Se conservan como máximo `VISIT_LIMIT` = 200; al pasar el tope se descarta la de menor puntuación decaída. Una visita se anota al terminar un listado que no sea un refresco ni un marcador (`LumenApp::apply`). Se guardan al cerrar la ventana como `visited = <puntuación> <momento> <ruta>` (`src/config.rs`); `merge_visits` reúne las de dos ventanas. Código: `src/places.rs:Visits`.

### `Jump` y `Asked` — estado del salto rápido (solo memoria)

| Campo | Tipo | Significado | Valores | Lo escribe |
|---|---|---|---|---|
| `Jump.index` | `Option<Indexed>` | El índice y lo que lo sirve; `None` hasta que se abre el cuadro y tras liberarse | — | `Jump::start_or_renew`, `PathPopup::release_unused_index` |
| `Jump.closed` | `f64` | Segundo de la sesión en que se cerró el cuadro por última vez | — | `PathPopup::close` |
| `Indexed.started` | `f64` | Segundo de la sesión en que empezó el último rastreo | — | `Indexed::new`, `start_or_renew` |
| `Indexed.changed` | `bool` | Lumen cambió archivos desde que empezó ese rastreo | — | `PathPopup::mark_stale`, `start_or_renew` |
| `Indexed.recrawl` | `Option<Crawler>` | Rastreo que sustituirá al vigente al terminar | — | `start_or_renew`, `swap_in_recrawl` |
| `Indexed.shown` | `u64` | Id de la petición cuya respuesta tiene `hits` | — | `Jump::refresh` |
| `Indexed.items` | `usize` | Entradas indexadas hasta ahora, para la línea «Indexing… N items» | — | `Jump::refresh` |
| `Asked.query`, `Asked.filters` | `String`, `Filters` | Qué se pidió la última vez | — | `Jump::refresh` |
| `Asked.items`, `Asked.done`, `Asked.at` | `usize`, `bool`, `f64` | Entradas indexadas y si el rastreo había terminado cuando se pidió; en qué segundo | — | `Jump::refresh` |

Constantes (`src/ui/path_popup.rs`): `RESULTS` = 50 resultados guardados; `REFRESH_SECS` = 0,5 s entre búsquedas mientras el rastreo avanza; `STALE_SECS` = 600 s (diez minutos) de antigüedad del índice para renovarlo al abrir el cuadro; `KEEP_SECS` = 300 s (cinco minutos) que se conserva el índice tras cerrar el cuadro; `VISIBLE_ROWS` = 10 filas antes de desplazar. `STOP_EVERY` = 4096 entradas entre dos comprobaciones de «ya no me necesitan» (`src/fs/search.rs`).

### Ctrl+E: `Walk`, `Reread`, estado en `Tab` y `View`

| Campo | Tipo | Significado | Lo escribe |
|---|---|---|---|
| `Walk.found` | `Vec<Entry>` | Todo lo que hay dentro de las raíces, hasta el fondo (no las raíces) | `flat::walk` |
| `Walk.folders` | `Vec<PathBuf>` | Las carpetas leídas: las raíces y las de dentro; las que se vigilan | `flat::walk` |
| `Reread.folders` | `Vec<(PathBuf, Vec<Entry>)>` | Cada carpeta releída con lo que tiene ahora | `flat::reread` |
| `Reread.gone` | `Vec<PathBuf>` | Carpetas desaparecidas o ilegibles: lo que tenían sale de la lista | `flat::reread` |
| `Reread.walked` | `Walk` | Lo que contienen las carpetas nuevas, hasta el fondo | `flat::reread` |
| `Reread.replaced` | `Vec<PathBuf>` | Carpetas vistas antes y rehechas con el mismo nombre; cuentan como desaparecidas y nuevas | `flat::reread` |
| `View.flat` | `Vec<PathBuf>` | Carpetas cuyo contenido se lista hasta el fondo, con las propias de la carpeta; vacío: no está activo (`is_flat`) | `View::set_flat`, `clear_flat` |
| `View.flat_found` | `Vec<Entry>` | Lo que halló el recorrido, una vez aterrizó | `show_flat`, `apply_reread` |
| `Tab.flat_folders` | `Vec<PathBuf>` | Las carpetas que el último recorrido (o relectura) listó | `poll_flat`, `poll_reread` |
| `Tab.flat_due` | `bool` | Hace falta un recorrido (Ctrl+E, una recarga): arranca en el fotograma siguiente | `toggle_flat`, `apply` |
| `Tab.flat_refused` | `bool` | Las carpetas no se vigilan (demasiadas o el sistema se negó): la vista no sigue los cambios hasta F5 | `check_refused` |
| `Tab.reread_select` | `Option<PathBuf>` | Entrada a seleccionar cuando aterrice la relectura (renombrar, crear…) | `reload_changed` |
| `Tab.own_ops`, `Tab.reread_gen` | `u64` | Cuántas operaciones propias pidieron relectura y cuántas había cuando empezó la que corre; una relectura que empezó antes de la última operación no la refleja | `reload_changed`, `start_reread` |

Código: `src/fs/flat.rs`, `src/app/view.rs:View`, `src/app/tabs.rs:Tab`. `flat_entries` reordena todo en el orden del listado (carpetas primero, nombre, ruta) y hace que lo que hay dentro de una carpeta oculta (o protegida) herede el atributo, para que Ctrl+H y «Mostrar archivos del sistema» cubran todo el subárbol (`inherited_attributes`, que calcula cada carpeta una sola vez). La unión se guarda en `View.kids` (`View.merged`) hasta que cambian `flat`, `flat_found` o la carpeta; si solo cambian las entradas propias (F5, recarga), `View::merge_own` las sustituye sin unir de nuevo. Las listas de 100 000 entradas o más se liberan en otro hilo (`free_aside`).

### Buscar pestañas: `tab_search::Entry`

| Campo | Tipo | Significado | Lo escribe |
|---|---|---|---|
| `Entry.label` | `String` | El título de la pestaña tal como lo muestra la barra (nombre de la carpeta, o el nombre del marcador) | `LumenApp::tab_entries` |
| `Entry.path` | `String` | Carpeta abreviada (carpeta personal como `~`); vacía para un marcador | `tab_search::compact` |
| `Entry.idle` | `Option<Duration>` | Desde cuándo no se ve; `None` para la activa | `LumenApp::tab_entries` (`Tab.used`) |

`tab_search::ago` convierte `idle` en texto: «Now» para la activa y para menos de un minuto, luego minutos hasta 59, horas hasta 23 y días. `tab_search::listed` ordena lo hallado: primero las pestañas con más palabras escritas en su nombre y no solo en su ruta; entre iguales, el orden de la barra. Solo en memoria. Código: `src/ui/tab_search.rs`.

## Reglas de dinero

No aplica.

## Retención

- Índice: en memoria; se crea al abrir el cuadro de ruta y se libera `KEEP_SECS` después de cerrarlo (o al cerrar Lumen). Se renueva al abrir el cuadro de ruta si tiene más de `STALE_SECS` o si Lumen cambió archivos (ver [Estados](states.md)).
- `visited`: máximo 200 carpetas, con decaimiento de 14 días de vida media.
- Resultados de búsqueda y de Buscar pestañas: solo mientras el cuadro está abierto (`PathPopup::close`, `TabSearch::close`).
