---
title: Navegación
owner: Angelbyte96
sources:
  - src/fs/lister.rs
  - src/fs/watch.rs
  - src/fs/entry.rs
  - src/fs/count.rs
  - src/folder_views.rs
  - src/layouts.rs
  - src/ui/layout_box.rs
  - src/input.rs
  - src/ui/file_list.rs
  - src/ui/list_view.rs
  - src/ui/icon_grid.rs
  - src/ui/grid.rs
  - src/ui/tabs.rs
  - src/ui/tree.rs
  - src/ui/path_popup.rs
  - src/ui/view_picker.rs
  - src/ui/view_size.rs
  - src/ui/toolbar.rs
  - src/ui/status_bar.rs
  - src/app.rs
  - src/app/**
verified: db68506
status: current
---

# Navegación

Lo que permite ver y recorrer carpetas: listar la carpeta abierta en segundo plano, moverse entre carpetas (Enter, Retroceso, Alt+Izquierda/Derecha/Arriba, migas de pan, cuadro de ruta), tener varias pestañas, elegir la vista (Detalles, Árbol, Lista, Iconos), ordenar, mostrar u ocultar archivos ocultos, recargar sola la carpeta cuando algo cambia en disco y recordar la vista de cada carpeta. Es el esqueleto de la aplicación: casi todas las demás features actúan sobre la carpeta que esta feature muestra.

Quién la usa: cualquier persona que abre Lumen (Linux y Windows). Usos principales, una línea cada uno:

- Abrir una carpeta con Enter, doble clic, una miga de pan, el cuadro de ruta (Ctrl+L) o un lugar del panel lateral.
- Subir (Retroceso con el filtro vacío, Alt+Arriba o el botón ↑) y moverse por el historial (Alt+Izquierda/Derecha, botones, botones laterales del ratón).
- Abrir, cerrar y cambiar de pestaña (Ctrl+T, Ctrl+W, Ctrl+Tab) y reabrir la última cerrada (Ctrl+Shift+T).
- Guardar las pestañas con su búsqueda como un diseño con nombre y volver a cargarlo, actualizarlo o borrarlo (☰ ▸ Save Layout / Load Layout).
- Cambiar la vista con el control deslizante (Ctrl+rueda, Ctrl+Más/Menos, Ctrl+0) y guardar la vista por carpeta (candado de la barra).
- Ver los cambios hechos en disco sin pulsar nada (vigilancia de la carpeta) o forzarlos con F5.
- Calcular el tamaño de una carpeta bajo demanda (Alt+R).

Lo que esta feature **no** documenta, y vive en otra carpeta: la búsqueda (salto rápido, filtro, Ctrl+E, Buscar pestañas) en [Búsqueda](../search/README.md); copiar, mover, borrar y renombrar en [Operaciones de archivos](../file-operations/README.md); el panel de vista previa en [Vistas previas](../previews/README.md); arrastrar y soltar en [Arrastrar y soltar](../drag-and-drop/README.md); marcadores, lugares, discos y la vista Este equipo en [Lugares](../places/README.md); y los ajustes en [Opciones](../options/README.md).

## Componentes (C4 nivel 3)

```mermaid
flowchart TB
    subgraph ui["Hilo de UI (eframe/egui, un solo ejecutable)"]
        app["LumenApp (app.rs)"]
        tab["Tab: View + History + Lister"]
        input["input::read_actions"]
        widgets["toolbar, tabs, status_bar, view_picker"]
        popup["PathPopup (cuadro de ruta)"]
        views["file_list, list_view, icon_grid, grid"]
        rules["FolderViews (vista por carpeta)"]
        timer["RefreshTimer"]
    end
    subgraph bg["Hilos de fondo"]
        lister["Lister y Readers"]
        watcher["Watcher (hilo notify + hilo de vigilancia)"]
        count["Count (Alt+R)"]
    end
    fsys[("Sistema de archivos")]
    config[("Archivo de configuracion lumen/config")]

    input --> app
    widgets --> app
    popup --> app
    app --> tab
    app --> views
    app --> rules
    app --> timer
    tab --> lister --> fsys
    app --> watcher --> fsys
    watcher -->|"News"| timer
    timer -->|"recarga"| tab
    app --> count --> fsys
    rules --> config
```

| Componente | Responsabilidad | Código |
|---|---|---|
| `LumenApp` | Dueña de todo el estado de la ventana; cada fotograma sondea los listados, la vigilancia y los conteos, lee las teclas y dibuja (`LumenApp::ui`). Decide cuándo navegar, recargar, cambiar de pestaña. | `src/app.rs:LumenApp`, `LumenApp::navigate_as`, `LumenApp::apply` |
| `Tab` | Lo que cada pestaña guarda por su cuenta: `View`, `History`, `Lister`, `Readers`, tamaño de vista, regla de vista aplicada y estado del Ctrl+E. | `src/app/tabs.rs:Tab` |
| `View` | Datos puros (sin egui ni hilos) de lo que se ve: carpeta actual, entradas, filas visibles, selección, orden, ocultos, árbol desplegado. Se prueba sin interfaz. | `src/app/view.rs:View` |
| `History` | Listas atrás/adelante; solo registra listados exitosos (`NavKind` decide cómo). | `src/app/tabs.rs:History::settle`, `src/app/tabs.rs:NavKind` |
| `Lister` | Lee y ordena una carpeta en un hilo nuevo; cada petición lleva un id creciente y solo cuenta la más reciente. | `src/fs/lister.rs:Lister`, `read_entries`, `sort_entries` |
| `Readers` | Igual que `Lister`, pero entrega todos los resultados: lee las carpetas desplegadas de la vista Árbol. | `src/fs/lister.rs:Readers` |
| `Entry` y filtros | Una fila de la lista (nombre, ruta, tamaño, fecha, oculto, sistema) y la regla de qué entradas se listan (`Filters::allows`). | `src/fs/entry.rs:Entry`, `Filters` |
| `Watcher` | Vigila la carpeta abierta (y, con Ctrl+E, las subcarpetas listadas) y junta las novedades (`News`) para que la UI recargue. | `src/fs/watch.rs:Watcher`, `News` |
| `RefreshTimer` | Retrasa la recarga `REFRESH_DELAY` (200 ms) para agrupar ráfagas de cambios. | `src/app.rs:RefreshTimer` |
| `Count` | Tamaño, carpetas y archivos de una carpeta, calculados bajo demanda (Alt+R) en un hilo, cancelable. | `src/fs/count.rs:Count`, `count`, `Totals` |
| `Tree` | Carpetas desplegadas de la vista Árbol y lo leído de cada una; datos puros. | `src/ui/tree.rs:Tree` |
| `FolderViews` | Reglas de vista y orden por carpeta, solo para ella o con sus subcarpetas. | `src/folder_views.rs:FolderViews`, `Rule`, `Look`, `Scope` |
| `ViewSize` | Posición 0–100 del control deslizante; elige la vista (`Layout`) y el crecimiento de los iconos. | `src/ui/view_size.rs:ViewSize`, `STOPS`, `Zoom` |
| `view_picker` | Botón de la vista en la barra de estado y su panel con el control deslizante. | `src/ui/view_picker.rs:show` |
| Vistas de la lista | Detalles (tabla), Lista (columnas), Iconos (tarjetas); solo se dibujan las filas visibles. | `src/ui/file_list.rs:show`, `src/ui/list_view.rs:show`, `src/ui/icon_grid.rs:show`, `src/ui/grid.rs:GridShape` |
| `toolbar` | Botones atrás/adelante/arriba, candado de vista guardada, estrella de marcador, migas de pan y menú de carpeta (⋮). | `src/ui/toolbar.rs:show`, `crumbs`, `crumbs_with_trail`, `trail_after`, `ToolbarEvent` |
| `tabs` | Barra de pestañas (también barra de título de la ventana). | `src/ui/tabs.rs:show`, `TabEvent` |
| `status_bar` | Islas flotantes: filtro, conteos, posición, avisos, errores, progreso y botón de vista. | `src/ui/status_bar.rs:show`, `Status` |
| `PathPopup` (modo carpeta) | Cuadro de ruta (Ctrl+L): lista lo que hay en la carpeta escrita y la abre. Su modo de salto rápido se documenta en [Búsqueda](../search/README.md). | `src/ui/path_popup.rs:PathPopup::show`, `typed_target` |
| `input` | Todos los atajos de teclado y ratón convertidos en `Action`. | `src/input.rs:read_actions`, `Action` |
| `layouts` | Diseños con nombre (pestañas, búsqueda de cada una y tamaño de ventana) en el archivo `layouts`, junto a `config`. | `src/layouts.rs:load`, `save`, `delete`, `Layout` |
| `LayoutBox` | Cuadro de diseños: cargar, actualizar y borrar, o dar nombre al guardar. | `src/ui/layout_box.rs:LayoutBox`, `LayoutEvent` |

## Depende de / usado por

- Usa: sistema de archivos (`std::fs`), el crate `notify` para vigilar carpetas (`src/fs/watch.rs`), el archivo de configuración para persistir pestañas, orden, vista y reglas por carpeta (`src/config.rs`; ver [Opciones](../options/README.md)), y los marcadores `This PC` y `Recycle Bin` de [Lugares](../places/README.md) (`places::is_marker` se consulta en `read_entries`, `Watcher::watch` y `toggle_flat`).
- Usada por: [Búsqueda](../search/README.md) (el filtro, Ctrl+E y el salto rápido operan sobre `View` y llaman a `navigate`), [Operaciones de archivos](../file-operations/README.md) (tras cada operación `reload`/`reload_changed` vuelve a listar), [Vistas previas](../previews/README.md) (sigue la entrada seleccionada de `View`), [Arrastrar y soltar](../drag-and-drop/README.md) (`ui::tabs::drop_targets` convierte pestañas en destinos) y el panel lateral de [Lugares](../places/README.md) (emite `navigate`).

## Notas de plataforma

- `Watcher` usa una vigilancia por carpeta en Linux (inotify no tiene vigilancia recursiva) y, en Windows, una vigilancia recursiva sobre las carpetas superiores (`Plan::new` con `per_folder = !cfg!(windows)`, `src/fs/watch.rs`).
- Los atributos oculto/sistema de Windows solo se leen en Windows (`own_attributes`, `entry_attributes` en `src/fs/entry.rs`); en Linux solo cuenta el punto inicial del nombre.
- Los marcadores `This PC` y `Recycle Bin` no son carpetas: `read_entries` devuelve una lista vacía y la UI dibuja sus propias vistas (`LumenApp::on_this_pc`, `on_recycle_bin`).

## Preguntas abiertas

- ¿Hay un tope deseado para el historial atrás/adelante? `History` usa dos `Vec` sin límite (`src/app/tabs.rs:History`). TBD (owner: Angelbyte96).
- ¿Hay un tope deseado para el número de pestañas? No hay ninguno en `LumenApp::new_tab_at`. TBD (owner: Angelbyte96).

## Véase también

[Datos](data.md) · [Estados](states.md) · [Flujos](flows.md) · [Búsqueda](../search/README.md) · [Lugares](../places/README.md) · [Operaciones de archivos](../file-operations/README.md) · [Opciones](../options/README.md)
