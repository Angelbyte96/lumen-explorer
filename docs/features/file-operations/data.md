---
title: Operaciones de archivos — datos
owner: Angelbyte96
sources:
  - src/fs/ops.rs
  - src/fs/transfer.rs
  - src/clipboard.rs
  - src/recycle_bin.rs
  - src/ui/confirm.rs
  - src/menu.rs
  - src/app.rs
  - src/app/**
verified: db68506
status: current
---

# Datos

Las operaciones de archivos no tienen base de datos ni archivo de configuración propio: todo su estado vive en memoria dentro de `LumenApp` (`src/app.rs`) y se pierde al cerrar la ventana. Los únicos datos persistentes que tocan son los del sistema de archivos y de la papelera del sistema, que Lumen lee y modifica pero no define.

> Inferred: el portapapeles de Lumen (`Clip`) no se guarda en disco. No hay ninguna referencia a él en `src/config.rs`. Mientras Lumen corre se comparte con el portapapeles del sistema a través de `clipboard::Board`.

## Modelo

```mermaid
erDiagram
    CLIP ||--o| BATCH : "origina un pegado"
    BATCH ||--o| RUNNING : "tiene en curso"
    RUNNING ||--|| JOB : "contiene"
    JOB ||--|| PROGRESS : "ultimo progreso"
    BATCH ||--o| DIALOG : "pregunta aparcada"
    DIALOG ||--o| SUBJECT : "describe"
    DIALOG ||--o| TRASHBIN : "EmptyTrash usa"
    TRASHBIN ||--o{ RECYCLED : "Recycled lista"
    RECYCLED ||--|| INFO : "registro I"
    CLIP {
        PathBuf_list paths
        Mode mode
    }
    BATCH {
        Mode mode
        PathBuf dest
        PathBuf_list sources
        PathBuf_queue queue
        usize total
        PathBuf landed
        PathBuf_list in_place
    }
    PROGRESS {
        u64 files_done
        u64 files_total
        u64 bytes_done
        u64 bytes_total
    }
    RECYCLED {
        PathBuf info
        PathBuf data
        PathBuf original
        String name
        String location
        u64 size
        SystemTime deleted
        bool is_dir
    }
```

## Diccionario de datos

### Portapapeles y pegado (`src/app.rs`, `src/clipboard.rs`, `src/fs/transfer.rs`)

| Entidad.campo | Tipo | Significado | Valores válidos | Unidades / precisión | Escrito por |
|---|---|---|---|---|---|
| `Clip.paths` | `Vec<PathBuf>` | Entradas copiadas o cortadas | rutas de la selección al pulsar Ctrl+C / Ctrl+X, o los archivos de otra app | — | `LumenApp::set_clipboard`, `take_news` |
| `Clip.mode` | `transfer::Mode` | Si el pegado copia o mueve | `Copy`, `Move` | — | `LumenApp::set_clipboard`, `take_news` |
| `LumenApp.clip_outside` | `bool` | El portapapeles es de otra app: un corte suyo no se atenúa, Esc no lo cancela y Lumen no lo vuelve a publicar | — | — | `set_clipboard`, `take_news` |
| `LumenApp.clip_reading` | `bool` | La lista de archivos de otra app aún se está leyendo | — | — | `take_news`, `set_clipboard` |
| `LumenApp.clip_id` | `u64` | Id de la última selección de otra app que avisó el backend | crece con cada cambio | — | `take_news` |
| `LumenApp.waiting_paste` | `Option<(u64, PathBuf)>` | Pegado pedido mientras se leía la lista: id de la selección y carpeta | carpeta real | — | `paste_into`; lo consumen `run_waiting_paste`, `set_clipboard`, Esc y `take_news` (otra selección) |
| `LumenApp.moved_away` | `Vec<PathBuf>` | Entradas del último pegado que las movió todas, para reconocer su corte si vuelve | — | — | `end_paste` |
| `LumenApp.clears_left` | `u8` | Cuántas veces más se vacía ese corte si vuelve | 0–2 | veces | `end_paste`, `take_news` |
| `LumenApp.batch_outside` | `bool` | `clip_outside` al empezar el lote: un corte de otra app avisado de nuevo cuenta como el mismo | — | — | `start_batch` |
| `clipboard::Order` | enum | Lo que la ventana pide al backend: `Put` (siempre), `Rest` (solo si lo de Lumen sigue puesto), `Clear(Whose)` (solo si eso sigue puesto) | `Whose` = `Lumen` u `Other(id)` | — | `set_clipboard`, `end_paste`, `take_news`, Esc |
| `LumenApp.clip_serial` / `batch_clip` | `u64` | Cuántas veces se fijó el portapapeles, y su valor al empezar el lote: distingue un corte de otro igual posterior | — | — | `set_clipboard`, `take_news` / `start_batch` |
| `Batch.mode` | `Mode` | Modo del pegado en curso | `Copy`, `Move` | — | `LumenApp::start_batch` |
| `Batch.dest` | `PathBuf` | Carpeta que estaba en pantalla al pulsar Ctrl+V; navegar después no la cambia | carpeta real (nunca un marcador, ver `places::is_marker`) | — | `start_batch` |
| `Batch.sources` | `Vec<PathBuf>` | Todas las entradas del pegado; sirve para distinguir su corte de un portapapeles posterior | — | — | `start_batch`, leído en `end_paste` |
| `Batch.queue` | `VecDeque<PathBuf>` | Entradas aún sin empezar, en orden | — | — | `start_batch`, `next_paste` (consume), `cancel_job` y `finish_job` (vacían) |
| `Batch.parked` | `Option<Dialog>` | Pregunta por nombre ocupado hallada mientras otra cosa tenía el teclado | siempre `Dialog::Paste` | — | `next_paste`; la consume `raise_parked_question` |
| `Batch.total` | `usize` | Número de entradas del pegado | ≥ 1 | entradas | `start_batch` |
| `Batch.landed` | `Option<PathBuf>` | Dónde quedó la última entrada terminada, para seleccionarla al final | — | — | `finish_job` |
| `Batch.in_place` | `Vec<PathBuf>` | Entradas cortadas y pegadas en la carpeta donde ya estaban | — | — | `next_paste` (`Plan::Nothing`) |
| `Running.job` | `Job` | Copia o movimiento en un hilo; uno a la vez | — | — | `LumenApp::start_job` |
| `Running.target` | `PathBuf` | Ruta de destino del trabajo | — | — | `start_job` |
| `Job.mode` | `Mode` | Modo del trabajo | `Copy`, `Move` | — | `Job::start` |
| `Job.progress` | `Progress` | Último progreso recibido | ver abajo | — | `Job::poll` |
| `Progress.files_done` / `files_total` | `u64` | Archivos copiados y total medido antes de empezar (los enlaces simbólicos cuentan como archivo) | ≥ 0 | archivos | `Copier::file_done`, `measure` |
| `Progress.bytes_done` / `bytes_total` | `u64` | Bytes copiados y total medido | ≥ 0 | bytes | `Copier::copy_file`, `measure` |
| `Progress::percent()` | `u8` | Porcentaje de bytes, 0 a 100; si `bytes_total` es 0 devuelve 100 (carpetas vacías y archivos vacíos cuentan como completos) | 0–100 | porcentaje entero, truncado | `transfer::Progress::percent` |

### Resultados de `fs::transfer` y `fs::ops`

| Tipo | Variantes | Significado | Código |
|---|---|---|---|
| `Plan` | `Ready(PathBuf)`, `Nothing`, `TargetExists(PathBuf)` | Dónde caería un pegado, decidido sin tocar nada | `transfer::plan` |
| `Outcome` | `Done`, `Cancelled` | Resultado de un trabajo; los archivos terminados se quedan, el que estaba a medias se borra | `transfer::run` |
| `Renamed` | `To(PathBuf)`, `Unchanged`, `TargetExists` | Resultado de renombrar | `ops::rename` |
| `JobEvent` (privado) | `Progress(Progress)`, `Finished(Result<Outcome, String>)` | Mensajes del hilo al UI por un canal `mpsc` | `transfer.rs` |

Constantes: `PROGRESS_INTERVAL` = 50 ms entre mensajes de progreso; búfer de copia de 256 KiB (`copy_all`); en Windows `RENAME_RETRY` = 100 ms y `RENAME_TRIES` = 10 para reintentar un renombrado denegado por un archivo abierto por otro programa (`transfer.rs:rename`). `NOTICE_TIME` = 4 s es cuánto dura en pantalla un aviso o error (`src/app.rs`).

### Diálogos de confirmación (`src/app.rs`, `src/ui/confirm.rs`)

| Entidad.campo | Tipo | Significado | Valores válidos | Escrito por |
|---|---|---|---|---|
| `Dialog` | enum | Operación destructiva a la espera de Enter o Escape | `Trash`, `Delete`, `Replace`, `Paste`, `Purge`, `EmptyTrash` | `ask_trash`, `ask_delete_forever`, `finish_rename`, `next_paste`, `ask_purge`, `ask_empty_trash` |
| `Dialog::Trash/Delete.paths` | `Vec<PathBuf>` | Selección a eliminar | no vacía y fuera de la papelera | `removable_selection` |
| `Dialog::Trash/Delete.select` | `Option<PathBuf>` | Fila donde caer cuando desaparezcan | — | `View::path_after_removal` |
| `Dialog::Paste` | `{ source, target, mode }` | Nombre ocupado en el destino | `target` = ruta ocupada devuelta por `plan` | `next_paste` |
| `Dialog::EmptyTrash` | `{ count, bin }` | Vaciar la papelera en pantalla | `count` > 0 | `ask_empty_trash` |
| `TrashBin` | enum | Qué se vacía | `Trash(PathBuf)` (Linux: una carpeta `Trash/files`), `Recycled(Vec<Recycled>)` (Windows) | `ask_empty_trash` |
| `Subject` | struct | Tarjeta del diálogo: icono, nombre y líneas de hechos | `icon: IconKind`, `name: String`, `facts: Vec<(&str, String)>` | `Subject::of`, `Subject::recycled` |
| `Confirm` | enum | Respuesta | `Yes`, `No` | `input::read_confirm`, `ui::confirm::show` |
| `NAMES_SHOWN` | `usize` | Nombres listados antes de "and N more" | 3 | `src/ui/confirm.rs` |

### Papelera de reciclaje de Windows (`src/recycle_bin.rs`)

| Entidad.campo | Tipo | Significado | Valores válidos | Unidades | Escrito por |
|---|---|---|---|---|---|
| `Info.size` | `u64` | Tamaño guardado en el registro `$I` | ≥ 0 | bytes | `parse_info` |
| `Info.deleted` | `Option<SystemTime>` | Hora de borrado; `None` si el registro no la trae o es anterior a 1970 | — | FILETIME (100 ns desde 1601) convertido por `filetime_to_time` | `parse_info` |
| `Info.original` | `String` | Ruta completa original con los separadores que escribió Windows | no vacía | — | `parse_info` |
| `Recycled` | struct | Una entrada reciclada: registro `$I`, contenido `$R`, y datos derivados (`name`, `location`) | `is_dir` viene de `symlink_metadata` del `$R` | — | `read_folder` |
| `Done` | `{ count, error }` | Resultado de restaurar o purgar varias; `count` = las que pasaron, `error` = el primer fallo (las demás se siguen intentando) | — | entradas | `each`; también `ops::empty_trash` |

Formato del registro `$I`: cabecera de 24 bytes (versión, tamaño, hora de borrado, 8 bytes cada uno, little-endian) y luego la ruta en UTF-16; versión 1 la rellena a 260 caracteres (520 bytes), versión 2 da su longitud en caracteres antes de la ruta (`parse_info`). `MAX_RECORD` = 70 000 bytes: un registro más grande se ignora (`read_folder`).

### Menú contextual (`src/menu.rs`)

| Entidad | Significado | Código |
|---|---|---|
| `menu::Command` | Lo que hace un ítem (`Open`, `OpenWith(App)`, `Cut`, `Copy`, `Paste`, `PasteInto`, `Rename`, `Trash`, `DeleteForever`, `Restore`, `NewFolder`, `NewFile(Option<PathBuf>)`, `OpenTerminal`, `Properties`, `SendTo(Device)`, entre otros) | `src/menu.rs` |
| `menu::App` | Aplicación que puede abrir un archivo: `name` (nombre `.desktop`, en el idioma del usuario) y `desktop` (ruta del `.desktop`) | `src/menu.rs` |
| `menu::Device` | Dispositivo de la tailnet que recibe archivos: `name` (el `HostName`, solo etiqueta), `address` (su IP de Tailscale, el destino) y `online` | `src/menu.rs` |
| `apps::Dirs` | Dónde viven los archivos freedesktop: `config`, `data`, `lang` | `src/apps.rs` |

Un comando del menú de los archivos actúa sobre las entradas con las que se abrió (`LumenApp::menu_entries`), aunque la carpeta se haya releído y el cursor esté en otra: `run_menu_command` vuelve a seleccionar las que siguen ahí y, si no queda ninguna, no hace nada y muestra "No longer exists: {0}". `SendTo` y `Shell` llevan sus propias rutas y no pasan por ahí.

## Reglas de dinero

No aplica: Lumen no maneja importes.

## Retención

Lumen no define retención propia. Lo que se manda a la papelera queda según las reglas del sistema (freedesktop `Trash/` en Linux, Papelera de reciclaje en Windows); Lumen solo la vacía a pedido explícito (`ops::empty_trash`, `recycle_bin::purge_all`). TBD (owner: Angelbyte96): confirmar si se quiere documentar alguna política de retención de la papelera del sistema.

## Preguntas abiertas

- TBD (owner: Angelbyte96): ¿Se desea que `Clip` sobreviva al cierre de la ventana? Hoy no se guarda (ver nota inferida arriba).
