---
title: Arrastrar y soltar
owner: Angelbyte96
sources:
  - src/drag.rs
  - src/ui/dnd.rs
  - src/wayland_dnd.rs
  - src/windows_drag.rs
  - src/portal.rs
  - src/ui/file_list.rs
  - src/ui/list_view.rs
  - src/ui/icon_grid.rs
  - src/ui/sidebar.rs
  - src/ui/tabs.rs
  - src/app.rs
  - src/app/**
verified: db68506
status: current
---

# Arrastrar y soltar

Lo que ocurre al arrastrar entradas con el botón primario del ratón: decidir si soltarlas en una carpeta copia o mueve (o se rechaza), iluminar la carpeta que las recibe, mostrar la etiqueta junto al puntero, desplazar la lista en sus bordes, **recibir** archivos arrastrados desde otras aplicaciones (solo Wayland) y **entregar** las entradas arrastradas a otras aplicaciones cuando el puntero sale de la ventana (Wayland y Windows). La copia o el movimiento en sí no es de esta feature: se ejecuta como un pegado (`LumenApp::drop_into`, ver [Operaciones de archivos](../file-operations/README.md)).

Quién la usa: cualquier persona que use Lumen (Linux y Windows). Usos principales:

- Arrastrar la selección (o una entrada sola, si no está seleccionada) sobre una carpeta de la lista, un marcador, lugar o disco del panel lateral, o una pestaña. En el mismo disco mueve, a otro disco copia; Ctrl fuerza copiar y Shift fuerza mover (`Drag::mode_for`).
- Soltar sobre un archivo, un hueco o el espacio vacío de la lista: va a la carpeta en pantalla (`dnd::background`).
- Mantener el arrastre cerca del borde de la lista para que se desplace (`dnd::edge_scroll`).
- Soltar en Lumen archivos arrastrados desde otro gestor de archivos (Wayland).
- Arrastrar fuera de la ventana hacia un navegador, un editor, una terminal u otro gestor de archivos (Wayland y Windows).

Lo que esta feature **no** documenta: la banda de selección (arrastrar desde el espacio bajo las filas), que es de [Navegación](../navigation/README.md); y el movimiento de la ventana arrastrando la barra de pestañas.

## Componentes (C4 nivel 3)

```mermaid
flowchart TB
    subgraph ui["Hilo de UI (eframe/egui, un solo ejecutable)"]
        app["LumenApp (app.rs)"]
        dnd["ui::dnd (estado temporal de egui)"]
        drag["Drag y Keys (drag.rs)"]
        targets["Destinos: file_list, list_view, icon_grid, sidebar, tabs"]
        recv["wayland_dnd::Receiver (solo Linux)"]
        wdrag["windows_drag::carry_out (solo Windows)"]
    end
    subgraph bg["Hilos de fondo (Linux)"]
        worker["Hilo lumen-wayland-dnd"]
        reader["Hilo lumen-wayland-dnd-read"]
        writer["Hilo lumen-wayland-dnd-write"]
        portal["portal::Transfer (bus de sesion)"]
    end
    fileops["Pegado: drop_into, start_batch"]
    comp[("Compositor Wayland")]
    sys[("Windows: OLE, SHDoDragDrop")]
    bus[("Portal de documentos")]

    targets --> dnd
    dnd --> drag
    app --> dnd
    app --> recv
    app --> wdrag
    app -->|"run_drop"| fileops
    recv --> worker --> comp
    worker --> reader
    worker --> writer --> portal --> bus
    wdrag --> sys
```

| Componente | Responsabilidad | Código |
|---|---|---|
| `Drag` y `Keys` | Lo que se arrastra (rutas en el orden de la lista) y las teclas sostenidas (Ctrl copia, Shift mueve, Ctrl gana). `Drag::mode_for` decide, antes de tocar nada, qué haría soltar sobre una carpeta o `None` si se rechaza. | `src/drag.rs:Drag`, `Keys`, `Drag::mode_for`, `same_disk` |
| `ui::dnd` | Estado temporal del arrastre guardado en `egui::Context::data`: carga (`carry`, `start`), carpeta bajo el puntero (`over`, `over_dir`, `aim`), resaltado (`lit_shape`, `background`), desplazamiento en bordes (`edge_scroll`), la suelta (`take_drop`), la etiqueta (`finish`) y el traspaso a otra app (`hand_off`, `end_hand_off`). | `src/ui/dnd.rs` |
| Destinos de la lista | Filas de Detalles/Árbol, tarjetas de Iconos y celdas de Lista: arrancan el arrastre y se iluminan si son carpetas que lo aceptan. | `src/ui/file_list.rs:show`, `src/ui/list_view.rs:show`, `src/ui/icon_grid.rs:show` |
| Panel lateral | Cada marcador, lugar o disco es un destino (`drop_target`); una ruta que no es carpeta no recibe nada. | `src/ui/sidebar.rs:drop_target` |
| Pestañas | Cada pestaña es un destino que ilumina su carpeta. | `src/ui/tabs.rs:drop_targets`, `src/app.rs` (`ui::tabs::drop_targets(ui, &self.tab_folders())`) |
| `LumenApp` | Ordena el fotograma: publica el arrastre externo y la papelera, dibuja los destinos, ejecuta la suelta, entrega el arrastre a otra app y dibuja la etiqueta. | `src/app.rs:LumenApp::ui`, `run_drop`, `drop_into`, `raw_input_hook`, `on_exit` |
| `Receiver` (Wayland) | Hilo propio sobre la pantalla de winit: lee la lista `text/uri-list` de un arrastre que entra, sigue su posición, responde al compositor si se aceptaría y, al revés, ofrece las entradas como `wl_data_source` cuando el puntero sale. | `src/wayland_dnd.rs:Receiver`, `Worker`, `Shared`, `run` |
| `portal::Transfer` | Abre una transferencia en el portal de documentos para que una app en sandbox (Flatpak) reciba los archivos de un arrastre hacia fuera. | `src/portal.rs:Transfer`, `start`, `add_files` |
| `windows_drag` | Entrega al sistema (OLE, `SHDoDragDrop`) un arrastre cuyo puntero pasó el borde de la ventana. | `src/windows_drag.rs:carry_out`, `drag_out`, `data_object` |

## Depende de / usado por

- Usa: `fs::transfer::Mode` (`Copy`, `Move`) y el pegado por lotes de [Operaciones de archivos](../file-operations/README.md) (`LumenApp::drop_into` → `start_batch`); `places::in_recycle_bin` y `places::in_trash` para no soltar en la papelera (`src/ui/dnd.rs:in_trash`, ver [Lugares](../places/README.md)); `View::selection` y `View::is_highlighted` para saber qué se lleva (`src/ui/dnd.rs:carry`); en Linux, los crates `wayland-client`, `zbus` y `libc`; en Windows, `windows::Win32::UI::Shell` (`SHDoDragDrop`).
- Usada por: [Navegación](../navigation/README.md) (las pestañas son destinos, `ui::tabs::drop_targets`) y el panel lateral de [Lugares](../places/README.md).
- Amenazas relacionadas (URI de otra máquina, listas enormes, receptores lentos, portal): [threat-model.md](../../security/threat-model.md), secciones de arrastre y portal.

## Notas de plataforma

- `src/wayland_dnd.rs` y `src/portal.rs` solo se compilan en Linux (`#[cfg(target_os = "linux")]` en `src/main.rs`); `src/windows_drag.rs` solo en Windows (`#[cfg(windows)]`). El resto (`drag.rs`, `ui/dnd.rs`) es común.
- En X11 y en otras plataformas no hay entrega de arrastre a otras apps: `Receiver::poll` deja el estado en `Setup::Off` si la pantalla de winit no es Wayland. Ver la pregunta abierta de abajo.
- `same_disk` compara el dispositivo (`MetadataExt::dev`) en Unix y el prefijo de unidad o recurso de red, sin distinguir mayúsculas, en Windows (`src/drag.rs`).

## Preguntas abiertas

- ¿Debe haber arrastre desde y hacia otras apps en X11 y recibir archivos soltados en Windows? Hoy `Receiver` solo actúa en Wayland y el campo `wayland_dnd` de `LumenApp` dice «the other platforms deliver them through winit», pero ningún código de `src/` lee `dropped_files` (ver [Estados](states.md), Hallazgos). TBD (owner: Angelbyte96).
- ¿Hay un tope deseado para el número de archivos de un arrastre? Solo la lista que se **recibe** tiene tope (`MAX_LIST`, 4 MiB); lo que se arrastra desde Lumen no tiene ninguno. TBD (owner: Angelbyte96).

## Véase también

[Datos](data.md) · [Estados](states.md) · [Flujos](flows.md) · [Operaciones de archivos](../file-operations/README.md) · [Navegación](../navigation/README.md) · [Lugares](../places/README.md) · [Vistas previas](../previews/README.md) · [Búsqueda](../search/README.md) · [Opciones](../options/README.md)
