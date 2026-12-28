---
title: Lugares
owner: Angelbyte96
sources:
  - src/places.rs
  - src/ui/sidebar.rs
  - src/ui/drives_view.rs
  - src/ui/recycle_view.rs
  - src/ui/folder_menu.rs
  - src/menu.rs
  - src/shell_menu.rs
  - src/config.rs
  - src/app.rs
  - src/app/**
verified: db68506
status: current
---

# Lugares

Los sitios a los que la persona vuelve y cómo se llega a ellos: el panel lateral con sus cuatro secciones (**Bookmarks**, **Places**, **Storage** y **Recents**), los marcadores que se añaden con Ctrl+D o la estrella de la barra, el menú contextual de cada elemento del panel, la vista **This PC** (unidades, solo Windows), la vista **Recycle Bin** (papelera de reciclaje, solo Windows), la papelera de Linux como un lugar más y las puntuaciones de visita que alimentan el salto rápido del cuadro de ruta.

Quién la usa: cualquier persona que use Lumen (Linux y Windows). Usos principales:

- Abrir una carpeta de uso frecuente con un clic en el panel (o con ↑/↓/Enter si el panel tiene el foco), en una pestaña nueva o copiar su ruta desde su menú.
- Marcar una carpeta con Ctrl+D o la estrella y quitarla desde el menú del marcador.
- Ver cuánto espacio queda en cada disco (barra de uso bajo cada fila de Storage) y, en Windows, la tabla de unidades de This PC.
- Ver, ordenar y restaurar lo reciclado (Windows) en la vista Recycle Bin.
- Soltar archivos sobre una carpeta del panel (lo documenta [Arrastrar y soltar](../drag-and-drop/README.md)).

Lo que esta feature **no** documenta, y vive en otra carpeta: cómo se lista una carpeta y se navega a ella ([Navegación](../navigation/README.md)); restaurar, purgar y vaciar la papelera, que son operaciones sobre archivos ([Operaciones de archivos](../file-operations/README.md)); el salto rápido que consume las visitas ([Búsqueda](../search/README.md)); y el formato general del archivo de ajustes ([Opciones](../options/README.md), [Configuración](../../operations/config.md)).

## Componentes (C4 nivel 3)

```mermaid
flowchart TB
    subgraph ui["Hilo de UI (eframe/egui, un solo ejecutable)"]
        app["LumenApp (app.rs)"]
        sidebar["sidebar: Sidebar y SidebarEvent"]
        drives["drives_view: DriveRow y DrivesEvent"]
        recview["recycle_view: Picks y RecycleEvent"]
        pmenu["menu::place_menu y shell_menu::place_menu"]
        model["places: Bookmarks, Recents, Visits, Place"]
        markers["places: marcadores This PC y Recycle Bin"]
        clock["DiskClock"]
    end
    subgraph bg["Hilos de fondo"]
        diskread["DiskReader: read_disks"]
        binread["recycle_bin::Reader"]
    end
    config[("Archivo lumen/config")]
    fsys[("Sistema de archivos y /proc/self/mounts")]
    win[("API de Windows: unidades y volumenes")]

    sidebar -->|"Open o Menu"| app
    drives -->|"Open Select Menu"| app
    recview -->|"Select Toggle Extend Menu"| app
    app --> model
    app --> markers
    app --> clock --> diskread
    diskread --> fsys
    diskread --> win
    app --> binread --> fsys
    app --> pmenu
    model --> config
    app --> sidebar
    app --> drives
    app --> recview
```

| Componente | Responsabilidad | Código |
|---|---|---|
| `Bookmarks` | Carpetas marcadas, en el orden en que se añadieron; sin repetidas. `toggle` añade o quita y dice cuál de las dos hizo. Se guarda como líneas `bookmark = <ruta>`. | `src/places.rs:Bookmarks`, `Bookmarks::toggle` |
| `LumenApp::toggle_bookmark` | Aplica Ctrl+D, la estrella de la barra y los elementos «Add to Bookmarks» / «Remove from Bookmarks» del menú; ignora los marcadores (This PC, Recycle Bin); avisa con «Added “…” to bookmarks» / «Removed “…” from bookmarks». | `src/app.rs:LumenApp::toggle_bookmark` |
| `Recents` | Las últimas 10 carpetas visitadas, la más reciente primero, sin repetidas. Solo en memoria: no se guarda. | `src/places.rs:Recents`, `RECENT_LIMIT` |
| `Visits`, `Visit` | Carpetas visitadas con una puntuación que decae a la mitad cada dos semanas; hasta 200, se descarta la más débil. Se guarda como `visited = <puntuación> <segundos Unix> <ruta>` al cerrar. | `src/places.rs:Visits`, `Visit`, `faded`, `VISIT_HALF_LIFE`, `VISIT_LIMIT` |
| `Place`, `places` | Los sitios de la sección Places: la carpeta personal, las carpetas XDG que existan (`USER_DIRS`) y, en Linux, la papelera. Las rutas salen de `user-dirs.dirs`, con nombres en inglés por defecto. | `src/places.rs:Place`, `places`, `named_user_dirs`, `USER_DIRS` |
| Marcadores `THIS_PC` y `RECYCLE_BIN` | Rutas relativas que una pestaña guarda como ubicación; no son carpetas. `is_marker` los distingue y `marker_label` los nombra en el idioma activo. | `src/places.rs:THIS_PC`, `RECYCLE_BIN`, `is_marker`, `marker_label`, `named_marker`, `with_this_pc`, `with_recycle_bin` |
| Discos | `Mount` (etiqueta y ruta), `Usage` (total y libre), `DriveInfo`/`DriveKind` (tipo y sistema de archivos), `Disk` (los tres juntos); en Linux salen de `/proc/self/mounts`, en Windows de `GetLogicalDrives`, `GetDriveTypeW` y `GetVolumeInformationW`. | `src/places.rs:Disk`, `Mount`, `Usage`, `DriveKind`, `parse_mounts`, `read_disks`, `disk_of` |
| `DiskReader`, `DiskClock` | Lee los discos en un hilo, de uno en uno; el reloj decide cuándo: cada 5 s por el espacio libre y, en Windows, cuando cambia la máscara de letras (se mira cada 500 ms). | `src/places.rs:DiskReader`, `src/app.rs:DiskClock`, `LumenApp::refresh_disks_with` |
| `Sidebar` | El panel: secciones plegables, filas con icono, barra de uso del disco, resaltado de la carpeta en pantalla, destino de arrastre, un solo punto de Tab y recorrido con flechas (`walk`). | `src/ui/sidebar.rs:show`, `Sidebar`, `SidebarEvent`, `section`, `walk`, `item`, `drop_target`, `usage_bar` |
| `drives_view` | La tabla de This PC: seis columnas (Name, Type, File System, Free Space, Size, Percent Full), orden por cabecera, anchos, barra de porcentaje. | `src/ui/drives_view.rs:show`, `DriveRow`, `rows`, `sort`, `COLUMNS`, `percent_bar` |
| `recycle_view` | La tabla de la Papelera de reciclaje: cinco columnas (Name, Original Location, Type, Date Deleted, Size), selección múltiple (`Picks`), orden y anchos. | `src/ui/recycle_view.rs:show`, `COLUMNS`, `Picks`, `sort`, `Look` |
| Menú de un lugar | Open, Open in New Tab, Copy Path y Add/Remove Bookmarks, sobre la ruta del elemento y no sobre la selección de la lista; en Windows se antepone el menú del shell. | `src/menu.rs:place_menu`, `place_own`, `src/shell_menu.rs:place_menu`, `src/app.rs:LumenApp::open_place_menu`, `Command::OpenPlace`, `OpenPlaceInNewTab`, `CopyPlacePath`, `ToggleBookmarkOf` |
| `folder_menu` (en lugares) | Open Console y Open File Explorer solo corren sobre una carpeta real: se atenúan en This PC, en la Recycle Bin, en la papelera de Linux y dentro de ella. | `src/ui/folder_menu.rs:FolderState.here`, `src/app.rs:LumenApp::can_open_here` |
| `LumenApp` (parte de lugares) | Construye la lista de lugares al arrancar, alimenta el panel, lee los discos y la papelera, registra las visitas y los recientes al terminar un listado, y renombra los marcadores al cambiar de idioma. | `src/app.rs:LumenApp::new`, `show_sidebar`, `handle_sidebar`, `refresh_disks_with`, `poll_recycle`, `handle_drives`, `handle_recycle`, `apply` |

## Depende de / usado por

- Usa: el sistema de archivos (`std::fs`, `/proc/self/mounts`, `statvfs` vía `libc` en Linux; `windows_sys` en Windows para unidades, volúmenes y espacio); el archivo de ajustes para `bookmark` y `visited` (`src/config.rs`; ver [Opciones](../options/README.md)); el tema de iconos del escritorio para los iconos del panel en Linux y los iconos del shell en Windows (`FileIcons`, ver [Vistas previas](../previews/README.md)).
- Usada por: [Navegación](../navigation/README.md) (`places::is_marker` en `read_entries`, `Watcher::watch` y `toggle_flat`; el panel emite `navigate`), [Búsqueda](../search/README.md) (`Visits::scores` alimenta el orden del salto rápido; `places::disks` y `places::network_mounts` dan el alcance del índice, `start_index` en `src/app.rs`), [Operaciones de archivos](../file-operations/README.md) (`in_trash`, `in_recycle_bin`, `is_marker` impiden pegar, soltar o crear en una papelera o un marcador; `templates_dir` y `templates` ofrecen New ▸) y [Arrastrar y soltar](../drag-and-drop/README.md) (`drop_target` hace de destino cada carpeta del panel, nunca la papelera ni los marcadores).

## Notas de plataforma

- **This PC** y la **Recycle Bin** solo existen en Windows: `with_this_pc` y `with_recycle_bin` solo añaden su entrada con `windows = true`, y `names_this_pc`/`named_marker` devuelven falso fuera de Windows (`cfg!(windows)`, `src/places.rs`). En Linux la sección Places termina en la papelera (`$XDG_DATA_HOME/Trash/files`, `places::trash_dir`).
- **Storage** en Linux lista los dispositivos de `/proc/self/mounts` cuyo origen empieza por `/dev/`, sin `/dev/loop*`, sin los montados bajo `/boot` y sin repetir dispositivo (`parse_mounts`); en Windows, las unidades locales, extraíbles y de red, con su etiqueta como la da el Explorador (`disk_of`, `drive_label`, `network_label`). Las unidades de CD y las de tipo desconocido se omiten (`DriveKind::Cd`, `Other`), y una extraíble sin medio se omite también (`disk_of` devuelve `None` sin volumen).
- Los iconos del panel son los del tema de iconos en Linux (iconos simbólicos por nombre freedesktop, p. ej. `folder-download`) y los del shell en Windows (`item`, `src/ui/sidebar.rs`).
- Las rutas de los lugares XDG (`Desktop`, `Downloads`, `Documents`, `Music`, `Pictures`, `Videos`) vienen de `user-dirs.dirs`; en Windows no se lee ese archivo (ver Hallazgos).
- El menú de un lugar en Windows trae primero los elementos del shell y después los de Lumen (`shell_menu::place_menu`); en Linux es solo el menú de Lumen.

## Preguntas abiertas

- ¿Debe `Recents` guardarse entre sesiones? Hoy empieza vacío en cada arranque (`Recents::default()` en `LumenApp::new`), aunque `visited` sí se guarda. TBD (owner: Angelbyte96).
- ¿Hay un tope deseado para el número de marcadores? `Bookmarks` no tiene límite. TBD (owner: Angelbyte96).
- ¿Un marcador cuya carpeta ya no existe debe retirarse, atenuarse o dejarse como está? Hoy sigue en el panel y al abrirlo da el error del listado. TBD (owner: Angelbyte96).
- ¿Qué se espera para unidades de CD en Windows? Se omiten del panel y de This PC (`DriveKind::Cd` en `disk_of`). TBD (owner: Angelbyte96).

## Hallazgos

- **Los nombres de las carpetas del usuario en Windows no vienen del sistema.** El README raíz dice «home, Desktop, Downloads, Documents, Music, Pictures and Videos as named on your system», pero `places()` solo conoce los nombres de `user-dirs.dirs` (un archivo de Linux) y, si no aparece, usa `Desktop`, `Downloads`, `Documents`, `Music`, `Pictures`, `Videos` bajo la carpeta personal y los omite si no existen. En Windows no se lee `user-dirs.dirs` (`src/app.rs:LumenApp::new`) ni se consultan las carpetas conocidas del shell (`SHGetKnownFolderPath` solo aparece en `src/setup/windows.rs`). Una carpeta redirigida o con otro nombre no sale en el panel. > Inferred: la frase del README describe el caso de Linux; no puedo comprobar el de Windows desde Linux. Pendiente de confirmar por Angelbyte96.
- **La lista de lugares se construye una vez.** `app.places` se arma en `LumenApp::new` y solo se renombra al cambiar de idioma (`rename_for_language`); si cambia `user-dirs.dirs` o se crea una carpeta como `~/Music` con Lumen abierto, no aparece hasta reabrir.
- **`Place.trash` no cubre la Papelera de reciclaje de Windows.** `with_recycle_bin` crea su lugar con `trash: false`, mientras que `places()` marca con `trash: true` la papelera de Linux. Cada consumidor debe cubrir los dos casos por su cuenta: `sidebar::show` pregunta `place.trash || places::is_recycle_bin(&place.path)` y `rename_for_language` mira primero `marker_label` y después `place.trash`. Hoy es correcto en ambos sitios; es una asimetría que un tercer consumidor podría pasar por alto.
- **Un marcador de lugar no se restaura al reabrir** (una pestaña en This PC o la Recycle Bin vuelve a la carpeta personal): ver [Navegación — estados](../navigation/states.md).

## Véase también

[Datos](data.md) · [Estados](states.md) · [Flujos](flows.md) · [Navegación](../navigation/README.md) · [Operaciones de archivos](../file-operations/README.md) · [Arrastrar y soltar](../drag-and-drop/README.md) · [Búsqueda](../search/README.md) · [Opciones](../options/README.md) · [Modelo de amenazas](../../security/threat-model.md)
