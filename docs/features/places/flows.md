---
title: Lugares — flujos
owner: Angelbyte96
sources:
  - src/places.rs
  - src/app.rs
  - src/app/**
  - src/config.rs
  - src/ui/sidebar.rs
  - src/ui/drives_view.rs
  - src/ui/recycle_view.rs
  - src/menu.rs
  - src/shell_menu.rs
verified: db68506
status: current
---

# Flujos

Todo ocurre en el hilo de la interfaz, fotograma a fotograma (`LumenApp::ui`); la lectura de discos y la de la papelera van a hilos que despiertan a la UI con `request_repaint`. Los estados que recorren están en [Estados](states.md).

## Abrir un lugar desde el panel

Cubre un clic o Enter sobre un marcador, un lugar, un disco o un reciente; una unidad de This PC (doble clic o Enter) usa la misma ruta (`DrivesEvent::Open`).

```mermaid
sequenceDiagram
    autonumber
    actor P as Persona
    participant S as sidebar
    participant A as LumenApp
    participant N as Navegacion
    participant L as Lister
    participant R as Recents y Visits
    P->>S: clic en una fila
    S-->>A: SidebarEvent.Open(ruta)
    A->>N: navigate(ruta)
    alt la ruta es This PC o la Recycle Bin
        N->>A: read_entries devuelve vacio (no es carpeta)
        A->>A: on_this_pc o on_recycle_bin dibujan su vista
        A->>A: no se vigila, ni se anota en Recents ni en Visits
    else una carpeta
        N->>L: request(ruta)
        alt listado correcto
            L-->>A: Listing
            A->>R: Recents.visit y Visits.visit(ruta, ahora)
            A->>A: la fila de la carpeta en pantalla se resalta
        else error (ya no existe, sin permiso)
            L-->>A: Listing con error
            A->>A: view.error con el texto, la carpeta anterior sigue en pantalla
        end
    end
```

- La fila de la carpeta en pantalla se resalta con `lit_fill` y el resto con `row_hover` (`item`, `src/ui/sidebar.rs`).
- `Recents` y `Visits` solo se anotan tras un listado **correcto**, y no para un refresco ni para un marcador (`LumenApp::apply`: `pending_nav != Refresh && !on_marker()`).
- Un marcador de Bookmarks o un reciente cuya carpeta ya no existe sigue en el panel y da el error del listado (ver Hallazgos de [Lugares](README.md)).
- La papelera de Linux es una carpeta normal para `navigate` (`Trash/files`); la Recycle Bin de Windows es un marcador.

## Marcar una carpeta (Ctrl+D) con dos ventanas abiertas

```mermaid
sequenceDiagram
    autonumber
    actor P as Persona
    participant A as Ventana A
    participant D as Archivo config
    participant B as Ventana B
    P->>A: Ctrl+D en /srv/datos
    A->>A: toggle_bookmark: ruta no es marcador de lugar
    A->>A: Bookmarks.toggle anade la ruta y deja el aviso Added a bookmarks
    A->>D: end_frame: save_settings lee el archivo, Config.merge y save
    Note over A,D: la mezcla suma el marcador nuevo y conserva los de B
    B->>B: otro Ctrl+D en /srv/otro
    B->>D: save_settings: lee el archivo (ya con el de A), merge y save
    D-->>B: marcadores de A y de B
    B->>B: bookmarks = Bookmarks.from_paths(mezcla)
    Note over A,B: A ve el de B la proxima vez que guarda y adopta la mezcla
```

- Ctrl+D, la estrella de la barra (`ToolbarEvent::ToggleBookmark`) y «Add to Bookmarks» / «Remove from Bookmarks» (`Command::ToggleBookmark`, `ToggleBookmarkOf`) acaban en el mismo `toggle_bookmark`, que ignora los marcadores de lugar.
- Desde el menú de la lista, `Command::ToggleBookmark` solo actúa con **una** entrada seleccionada y que sea carpeta (`Some((path, true))` en `run_command`).
- Guardar es lo mismo que cualquier ajuste (ver [Opciones — flujos](../options/flows.md)); si falla, `view.error` dice «Cannot save settings: …» y el marcador queda solo en memoria.

## Menú de un elemento del panel

```mermaid
sequenceDiagram
    autonumber
    actor P as Persona
    participant S as sidebar
    participant A as LumenApp
    participant M as menu y shell_menu
    participant H as Shell de Windows
    P->>S: clic derecho en una fila
    alt es un marcador de lugar
        S->>S: no emite Menu
    else es una ruta
        S-->>A: SidebarEvent.Menu(ruta)
        A->>A: open_place_menu: marcador no, bookmarked = contains
        alt Linux
            A->>M: place_menu(ruta, bookmarked)
            M-->>A: Open, Open in New Tab, Copy Path, Add o Remove Bookmarks
        else Windows
            A->>H: Loader.entries (hilo): elementos del shell para la ruta
            H-->>A: elementos (menu_pending hasta que lleguen)
            A->>M: shell_menu.place_menu(shell, ruta, bookmarked)
            M-->>A: Open del shell como OpenPlace, mas los de Lumen
        end
    end
    P->>A: elige un elemento
    A->>A: OpenPlace navega, OpenPlaceInNewTab abre pestana y navega, CopyPlacePath copia, ToggleBookmarkOf marca
```

- El menú actúa sobre la ruta del elemento, **no** sobre la selección de la lista: son comandos propios (`Command::OpenPlace(path)`, etc.).
- This PC y la Recycle Bin no tienen menú en el panel, en ninguna plataforma (`open_place_menu` sale con `is_marker`); una unidad de la vista This PC sí lo tiene (`DrivesEvent::Menu` pasa por `handle_sidebar`).
- «Copy Path» deja «Path copied» como aviso.
- Si el menú del shell no trae un «Open», `shell_menu::place_menu` antepone el de Lumen (`Open` más un separador).

## Leer los discos y mostrar Storage o This PC

```mermaid
sequenceDiagram
    autonumber
    participant A as LumenApp
    participant K as DiskClock
    participant R as DiskReader
    participant T as Hilo de lectura
    participant O as Sistema operativo
    A->>K: due(ultima lectura, ahora, drive_mask)
    alt primera vez, 5 s o cambio de letras
        K-->>A: true
        A->>R: start(wake, read_disks)
        R->>T: hilo
        alt Linux
            T->>O: leer /proc/self/mounts y statvfs de cada punto
        else Windows
            T->>O: GetLogicalDrives, GetDriveTypeW, volumen, espacio y nombre remoto
        end
        O-->>T: discos
        T-->>R: Vec de Disk y request_repaint
        A->>R: poll
        R-->>A: discos
        A->>A: apply_disks: disks, disk_infos y rebuild_drives
    else aun no toca
        K-->>A: false (las filas anteriores se quedan)
    end
```

- En Windows se desactivan los diálogos «no hay disco» del sistema mientras se lee (`SetThreadErrorMode(SEM_FAILCRITICALERRORS)`, `windows_disks`).
- Cada fila de Storage lleva como pista de ayuda la ruta de montaje y, si se sabe, «N GB free of M GB» (`disk_hint`, `usage_text`); la barra de uso es la fracción en uso (`used_fraction`).
- La vista This PC toma las filas de `drives_view::rows(disks, info)` y se vuelve a ordenar con la cabecera pulsada (`drives_view::sort`); sus columnas se ajustan al ancho de la vista mientras nadie las haya movido a mano (`fit_this_pc`).

## Abrir la Recycle Bin (Windows)

```mermaid
sequenceDiagram
    autonumber
    actor P as Persona
    participant S as sidebar
    participant A as LumenApp
    participant D as DiskReader
    participant B as recycle_bin Reader
    participant V as recycle_view
    P->>S: clic en Recycle Bin
    S-->>A: SidebarEvent.Open(Recycle Bin)
    A->>A: navigate: recycle_stale pasa a true
    A->>A: poll_recycle: la vista se muestra por primera vez
    alt aun no se leyeron los discos
        A->>D: refresh_disks
        A-->>A: se queda obsoleta, vuelve cuando lleguen
    else discos conocidos
        A->>B: start(read_all(raices locales, SID))
        B-->>A: entradas (hilo)
        A->>A: ordenar por recycle_sort y Picks.keep
    end
    A->>V: show(entradas, Look)
    V-->>P: Reading the Recycle Bin, una tabla o The Recycle Bin is empty
    P->>V: clic, Ctrl+clic o Shift+clic
    V-->>A: RecycleEvent.Select, Toggle o Extend
    A->>A: Picks cambia la seleccion
```

- Se leen solo las raíces locales (las unidades de red se omiten: una unidad de red caída retendría la lectura) y solo la carpeta de la persona (`recycle_bin::bin_folders(roots, sid)`, `current_sid`), según `recycle_roots` y `poll_recycle`.
- Restaurar (`Command::Restore`) y borrar para siempre (`Delete`, `Command::DeleteForever`) las pide el menú de la selección (`menu::recycle_menu`); su efecto se documenta en [Operaciones de archivos — flujos](../file-operations/flows.md). Aquí solo importa que la vista se actualiza al instante y se vuelve a leer después (`forget_recycled`).
- En la vista no se puede pegar, soltar ni crear (`is_marker`); Enter no abre nada (README raíz).
- El botón «Empty Trash» de la barra está activo si hay entradas (`LumenApp::empty_trash_button`).

## Hallazgos

Sin hallazgos propios de los flujos; los de la feature están en [Lugares](README.md) y [Estados](states.md).
