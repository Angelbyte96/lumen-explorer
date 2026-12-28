---
title: Búsqueda
owner: Angelbyte96
sources:
  - src/fs/search.rs
  - src/fs/index.rs
  - src/fs/flat.rs
  - src/ui/tab_search.rs
  - src/ui/path_popup.rs
  - src/places.rs
  - src/app.rs
  - src/app/**
verified: db68506
status: current
---

# Búsqueda

Las formas que tiene Lumen de encontrar algo sin recorrer carpeta por carpeta. Hay cuatro, cada una con su alcance y su atajo; ninguna usa un servicio de búsqueda del sistema y el índice del salto rápido vive solo en memoria, sin escribirse en disco (`src/fs/index.rs`, comentario del módulo). Se crea al abrir el cuadro de ruta y se libera cinco minutos después de cerrarlo (`src/ui/path_popup.rs`, comentario del módulo).

| Forma | Atajo | Dónde busca | Resultado |
|---|---|---|---|
| Salto rápido | Ctrl+L y una palabra sin ruta (`down`) | Un índice en memoria de la carpeta personal, otros discos y recursos de red (Linux) o de todas las unidades (Windows) | Lista de carpetas y archivos; Enter abre el elegido |
| Filtro de la carpeta | Escribir letras, o Ctrl+F | Solo las filas de la carpeta abierta (y de lo que muestre Ctrl+E) | Deja visibles las filas cuyo nombre contiene todas las palabras |
| Listar subcarpetas | Ctrl+E | Todo lo que hay bajo la carpeta (o las carpetas elegidas), hasta el fondo | Una sola lista con todo; el filtro y el orden se aplican encima |
| Buscar pestañas | Ctrl+Shift+A o el ▾ de la barra de título | Las pestañas abiertas | Cambia a la pestaña elegida |

> Inferred: el Ctrl+E es un modo de listado más que una búsqueda; se documenta aquí porque se usa junto con el filtro para encontrar archivos bajo una carpeta, y porque así se repartió la documentación. Pendiente de confirmar por Angelbyte96 (ver Preguntas abiertas).

El cuadro de ruta (Ctrl+L) en sí, es decir, escribir una ruta y abrirla, es de [Navegación](../navigation/README.md); aquí solo se documenta su modo de salto rápido.

## Componentes (C4 nivel 3)

```mermaid
flowchart TB
    subgraph ui["Hilo de UI (eframe/egui)"]
        popup["PathPopup y Jump (path_popup.rs)"]
        tabsearch["TabSearch (tab_search.rs)"]
        view["View: filter y rows (app.rs)"]
        flatui["LumenApp: toggle_flat, poll_flat, poll_reread"]
        statusbar["status_bar: barra del filtro"]
    end
    subgraph bg["Hilos de fondo"]
        crawler["Crawler (hilo de rastreo, baja prioridad)"]
        shares["crawl_share (un hilo por recurso de red)"]
        searcher["Searcher (un hilo por busqueda)"]
        flattener["Flattener (recorrido de Ctrl+E)"]
        refresher["Refresher (relectura de carpetas)"]
    end
    index[("Index en memoria: Arc RwLock Index")]
    visits[("Visits: carpetas visitadas")]
    fsys[("Sistema de archivos")]
    config[("Archivo de configuracion: visited")]

    popup --> searcher --> index
    popup --> crawler --> index
    crawler --> shares --> index
    crawler --> fsys
    popup -->|"frecent"| visits
    visits --> config
    tabsearch -->|"indice de pestana"| flatui
    view --> statusbar
    flatui --> flattener --> fsys
    flatui --> refresher --> fsys
```

| Componente | Responsabilidad | Código |
|---|---|---|
| `Index` | Todas las entradas bajo las raíces, en una sola cadena de nombres y un registro de pocos números por entrada (inicio, longitud, padre, profundidad, banderas). | `src/fs/index.rs:Index`, `Node` |
| `Scope` y `Rules` | Qué rastrea el índice (raíces locales, recursos de red) y qué deja fuera (carpetas por nombre o ruta, puntos de montaje). | `src/fs/index.rs:scope`, `Scope`, `Rules`, `SKIPPED_NAMES` |
| `Crawler` | Rastreo en amplitud en un hilo de baja prioridad; soltar el `Crawler` lo detiene. Cada recurso de red va en un hilo propio. | `src/fs/index.rs:Crawler::start`, `crawl`, `crawl_share`, `lower_priority` |
| `Searcher` | Corre cada búsqueda en un hilo propio; la más reciente reemplaza a las anteriores, que se detienen al comprobarlo, cada 4096 entradas. | `src/fs/search.rs:Searcher`, `search_unless`, `STOP_EVERY` |
| Reglas de coincidencia | Letras en orden y no necesariamente juntas, sin distinguir mayúsculas, acentos ni espacios; orden de los resultados. | `src/fs/search.rs:letters`, `fold`, `has_letters`, `quality`, `rank`, `Hit` |
| `Jump` | Estado del salto rápido dentro del cuadro de ruta: el rastreo vigente, el que lo renueva, la búsqueda en curso y los resultados. El índice existe solo mientras se usa. | `src/ui/path_popup.rs:Jump`, `Indexed`, `Jump::refresh`, `start_or_renew`, `swap_in_recrawl` |
| `PathPopup` | Dibuja el cuadro, decide si el texto es una palabra suelta (`is_bare_word`), retiene las teclas que usan una fila mientras llega la respuesta. | `src/ui/path_popup.rs:PathPopup::show`, `with_quick_jump`, `mark_stale`, `release_unused_index` |
| `start_index` | Crea un `Crawler` a partir de los discos y recursos de red: al abrir el cuadro sin índice y para renovarlo (la app no lo instala en pruebas). | `src/app.rs:start_index` |
| `Visits` | Puntúa las carpetas visitadas; la puntuación mejora el orden del salto rápido (aquí se llama `frecent`). Definida en [Lugares](../places/README.md). | `src/places.rs:Visits`, `VISIT_HALF_LIFE`, `VISIT_LIMIT` |
| Filtro de la carpeta | Texto del filtro en `View`, palabras en cualquier orden, la coincidencia exacta primero; modo filtro (Ctrl+F); seleccionar por prefijo («Select Typed Item»). | `src/app/view.rs:View::push_filter`, `visible_rows`, `LumenApp::type_to_select`, `src/ui/path_popup.rs:word_ranges`, `is_exact` |
| Recorrido de Ctrl+E | Lee en un hilo todo lo que hay bajo las carpetas elegidas y vuelve a leer solo las carpetas que cambian. | `src/fs/flat.rs:walk`, `Flattener`, `reread`, `Refresher`; `src/app/view.rs:View::set_flat`, `next_flat`, `flat_entries`, `View::merge_own` |
| `TabSearch` | Cuadro modal que lista las pestañas abiertas con su carpeta y cuánto hace que se usaron. | `src/ui/tab_search.rs:TabSearch`, `listed`, `ago`, `compact` |

## Depende de / usado por

- Usa: sistema de archivos; `places::disks()` y `places::network_mounts()` para saber qué rastrear (`src/app.rs:start_index`); `Visits` para ordenar; el filtro de ocultos y del sistema de [Navegación](../navigation/data.md) (`Filters`, `Filters::allows`).
- Usada por: [Navegación](../navigation/README.md) (el resultado del salto rápido se abre con `LumenApp::navigate` o `open_file`; Ctrl+E y el filtro operan sobre `View`); [Operaciones de archivos](../file-operations/README.md) (cada operación llama a `PathPopup::mark_stale`, así el índice se renueva la próxima vez que se abre el cuadro).

## Notas de plataforma

- Linux: el índice cubre la carpeta personal, los otros discos del panel lateral y los recursos de red; en Windows, todas las unidades y unidades de red sin las carpetas del sistema ni de programas (`WINDOWS_SYSTEM`) ni `AppData` (`index::scope`).
- Linux: en el rastreo se entra en otro dispositivo solo si es un punto de montaje listado, o si es el mismo tipo de sistema de archivos (subvolúmenes btrfs; `may_enter`, `same_filesystem`).
- Windows: las banderas de oculto y de sistema se leen de los atributos del archivo; en Linux solo cuenta el punto inicial (`entry::entry_attributes`).

## Preguntas abiertas

- ¿El Ctrl+E (`flat.rs`) pertenece a «Búsqueda» o a «Navegación»? Se documenta aquí por el reparto acordado. TBD (owner: Angelbyte96).
- ¿Hay un tope deseado para la memoria del índice? El código solo documenta mediciones (1,3 millones de entradas, unos 66 MB, 23 s con caché de disco frío y 2 s con caché caliente, en un portátil Linux: comentario de módulo de `src/fs/index.rs`); no hay un límite de entradas. TBD (owner: Angelbyte96).
- ¿Y para el número de entradas que puede devolver Ctrl+E? Solo se limita el número de carpetas vigiladas (`WATCH_LIMIT` = 5000), no el de entradas listadas. TBD (owner: Angelbyte96).

## Véase también

[Datos](data.md) · [Estados](states.md) · [Flujos](flows.md) · [Navegación](../navigation/README.md) · [Lugares](../places/README.md) · [Operaciones de archivos](../file-operations/README.md)
