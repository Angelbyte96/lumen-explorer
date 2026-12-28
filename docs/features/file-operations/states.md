---
title: Operaciones de archivos — estados
owner: Angelbyte96
sources:
  - src/fs/transfer.rs
  - src/fs/ops.rs
  - src/recycle_bin.rs
  - src/app.rs
  - src/app/**
  - src/ui/confirm.rs
verified: db68506
status: current
---

# Estados

Ninguna de estas entidades tiene un campo `status` explícito: los estados se deducen de qué campos de `LumenApp` están ocupados (`dialog`, `batch`, `job`, `clipboard`, `rename`). Cada diagrama está marcado así.

## Pegado por lotes (`Batch`)

> Inferred: los estados `Planificando`, `Preguntando`, `Corriendo` y `Terminando` no son un enum; se deducen de `LumenApp.batch`, `LumenApp.job` y `Batch.parked`.

```mermaid
stateDiagram-v2
    [*] --> Inactivo
    Inactivo --> Planificando: start_batch (Ctrl+V o soltar)
    Planificando --> Corriendo: Plan Ready, start_job sin replace
    Planificando --> Planificando: Plan Nothing, entrada ya en su carpeta
    Planificando --> Preguntando: Plan TargetExists, queda aparcada
    Planificando --> Terminando: cola vacia
    Planificando --> Terminando: plan devuelve error, se vacia la cola
    Preguntando --> Corriendo: Enter, start_job con replace
    Preguntando --> Planificando: Esc, Skip
    Corriendo --> Planificando: finish_job Done
    Corriendo --> Planificando: finish_job Cancelled o error, cola vaciada
    Corriendo --> Corriendo: Esc, cancel_job pide parar
    Terminando --> Inactivo: end_paste
    Inactivo --> [*]
```

| De | A | Disparador | Guarda | Código |
|---|---|---|---|---|
| Inactivo | Planificando | Ctrl+V (`Action::Paste`), `Command::Paste`, `Command::PasteInto` o una suelta (`drop_into`) | `paste_into`: destino no es marcador (`places::is_marker`) y `refuse_when_busy` es falso (ni `job` ni `batch`, si no error "Another operation is still running"); hay `Clip` (si no, aviso "Nothing to paste: Ctrl+C or Ctrl+X first"; si la lista de otra app aún se lee, el pegado espera en `waiting_paste`). `drop_into`: destino distinto de This PC, fuera de la papelera (error "Nothing can be dropped into the trash") y no ocupado | `LumenApp::paste_into`, `drop_into`, `start_batch` |
| Planificando | Corriendo | `transfer::plan` devuelve `Plan::Ready(target)` | — | `LumenApp::next_paste`, `start_job` |
| Planificando | Planificando | `Plan::Nothing`: es un corte pegado en la carpeta donde ya vive | modo `Move` y misma carpeta (incluye bind mount e inodo igual, `same_entry`) | `next_paste` (`batch.in_place.push`) |
| Planificando | Preguntando | `Plan::TargetExists` | — | `next_paste` guarda `Dialog::Paste` en `batch.parked`; `raise_parked_question` lo muestra cuando `keys_taken()` es falso |
| Planificando | Terminando | La cola queda vacía | — | `next_paste` → `end_paste` |
| Planificando | Terminando | `plan` devuelve `Err` (origen ya no existe, destino dentro de sí mismo, ruta no canónica) | — | `next_paste` (`batch.queue.clear()`, error en `tab.error_after_load`) |
| Preguntando | Corriendo | Enter en el diálogo (`Confirm::Yes`) | — | `answer_dialog` → `start_job(..., replace = true)` |
| Preguntando | Planificando | Esc (`Confirm::No`, rotulado "Skip") | — | `answer_dialog` → `next_paste` |
| Corriendo | Planificando | El trabajo termina `Ok(Outcome::Done)` | — | `finish_job` (guarda `landed`) → `next_paste` |
| Corriendo | Planificando | `Ok(Outcome::Cancelled)` o `Err(_)` | — | `finish_job` vacía la cola (aviso "Copy cancelled" / "Move cancelled", o el error), y `next_paste` cierra |
| Corriendo | Corriendo | Esc | solo si ni filtro, ni selección múltiple, ni cuenta Alt+R, ni listado plano lo absorben primero | `Action::Cancel` / `CancelHeld` → `cancel_job` (marca la bandera y vacía `batch.queue`) |
| Terminando | Inactivo | — | — | `end_paste`: actualiza el portapapeles si el corte se movió y relista (`reload_changed`) salvo que haya una navegación en vuelo |

## Trabajo de transferencia (`transfer::Job`)

```mermaid
stateDiagram-v2
    [*] --> Iniciado
    Iniciado --> Comprobando: hilo arranca run
    Comprobando --> Fallido: origen no existe o reemplazo contiene al origen
    Comprobando --> Renombrando: Move
    Comprobando --> Copiando: Copy
    Renombrando --> Terminado: rename ok
    Renombrando --> CopiandoYPapelera: CrossesDevices
    Renombrando --> Fallido: otro error de rename
    Copiando --> Terminado: toda la copia hecha
    Copiando --> Cancelado: bandera de cancelacion
    Copiando --> Fallido: error de E/S o archivo especial
    CopiandoYPapelera --> PapeleraDelOrigen: copia hecha
    CopiandoYPapelera --> Cancelado: bandera de cancelacion
    CopiandoYPapelera --> Fallido: error de E/S
    PapeleraDelOrigen --> Terminado: trash del origen ok
    PapeleraDelOrigen --> Fallido: trash falla
    Terminado --> [*]
    Cancelado --> [*]
    Fallido --> [*]
```

| De | A | Disparador | Guarda | Código |
|---|---|---|---|---|
| Iniciado | Comprobando | `Job::start` lanza un hilo que llama `transfer::run` | — | `Job::start_with` |
| Comprobando | Fallido | Antes de copiar o mover | el origen ya no existe (`No longer exists: …`); o con `replace`, el destino contiene al origen o es la misma entrada (`Cannot replace “…”: it contains what is being pasted`); o `Move` sin `replace` y el destino apareció entre `plan` y `run` (`“…” already exists`) | `transfer::run` |
| Comprobando | Renombrando / Copiando | Modo `Move` / `Copy`; con `replace` y destino existente, este va primero a la papelera (`ops::trash`) | — | `transfer::run` |
| Renombrando | Terminado | `std::fs::rename` ok | en Windows reintenta hasta `RENAME_TRIES` si recibe `PermissionDenied` y no se canceló | `transfer::rename` |
| Renombrando | CopiandoYPapelera | `rename` devuelve `ErrorKind::CrossesDevices` (otro disco) | — | `transfer::run` → `move_by_copy` |
| Copiando | Cancelado | `AtomicBool` de cancelación | se revisa antes de cada archivo y entre bloques de 256 KiB; el archivo a medias se borra, los terminados se conservan, y una carpeta que esta copia creó y quedó vacía se elimina | `Copier::copy`, `copy_file` |
| Copiando | Fallido | Error de E/S, o la entrada no es archivo, carpeta ni enlace (pipe, socket, dispositivo) | el mensaje termina en `not a regular file, folder or link` | `Copier::copy` |
| PapeleraDelOrigen | Terminado | `ops::trash(source)` ok | solo si la copia terminó `Done`; con `Cancelled` el origen se queda | `move_by_copy` |

## Diálogo de confirmación (`Dialog`)

```mermaid
stateDiagram-v2
    [*] --> Cerrado
    Cerrado --> Abierto: ask_trash, ask_delete_forever, ask_purge, ask_empty_trash, finish_rename o next_paste
    Abierto --> Cerrado: Enter, la operacion corre
    Abierto --> Cerrado: Esc o clic fuera, no hace nada
    Abierto --> Cerrado: Esc en Paste, se salta la entrada
    Abierto --> Cerrado: Esc en Replace, vuelve la edicion del nombre
    Cerrado --> [*]
```

| Variante | Se abre desde | Texto del botón sí / no | Enter hace | Esc hace | Peligro (rojo) | Código |
|---|---|---|---|---|---|---|
| `Trash` | `ask_trash` (Delete, `Command::Trash`) | "Move to Trash" / "Cancel" | `remove_all(..., ops::trash)` | nada | no | `Dialog::title`, `yes_label`, `no_label`, `danger`; `answer_dialog` |
| `Delete` | `ask_delete_forever` (Shift+Delete, `Command::DeleteForever`) | "Delete" / "Cancel" | `remove_all(..., ops::delete_forever)` | nada | sí | ídem |
| `Replace(RenameEdit)` | `finish_rename` con `Renamed::TargetExists` | "Replace" / "Cancel" | `finish_rename(..., replace = true)` | devuelve el foco a la edición del nombre | no | ídem |
| `Paste { source, target, mode }` | `next_paste` con `Plan::TargetExists` | "Replace" / "Skip" | `start_job(..., replace = true)` | `next_paste` (sigue con la siguiente entrada) | no | ídem |
| `Purge { items }` | `ask_purge` (Papelera de reciclaje, Windows) | "Delete" / "Cancel" | `purge_recycled` | nada | sí | ídem |
| `EmptyTrash { count, bin }` | `ask_empty_trash` (botón Empty Trash) | "Empty Trash" / "Cancel" | `purge_recycled` (Windows) o `ops::empty_trash` (Linux) | nada | sí | ídem |

Reglas comunes: mientras `dialog` está abierto, solo Enter y Escape se leen (`input::read_confirm`) y la lista no reacciona; hacer clic fuera del diálogo equivale a Escape (`confirm::show` → `response.should_close()`). Un diálogo `Paste` hallado mientras otra cosa tiene el teclado (menú, caja de ruta, ventana de opciones, renombrado) espera aparcado en `Batch.parked` (`keys_taken`, `raise_parked_question`).

## Portapapeles de Lumen (`Clip`)

> Inferred: el estado `Vacío` / `Copiado` / `Cortado` se deduce de `LumenApp.clipboard: Option<Clip>` y `Clip.mode`.

```mermaid
stateDiagram-v2
    [*] --> Vacio
    Vacio --> Copiado: Ctrl+C con seleccion
    Vacio --> Cortado: Ctrl+X con seleccion
    Copiado --> Cortado: Ctrl+X con seleccion
    Cortado --> Copiado: Ctrl+C con seleccion
    Copiado --> Copiado: pegado, se conserva
    Vacio --> Leyendo: otra app pone archivos
    Copiado --> Leyendo: otra app pone archivos
    Cortado --> Leyendo: otra app pone archivos
    Leyendo --> Copiado: llega la lista, copia
    Leyendo --> Cortado: llega la lista, corte
    Leyendo --> Vacio: no habia archivos
    Leyendo --> Leyendo: otra seleccion, se descarta el pegado en espera
    Copiado --> Vacio: otra app pone texto u otra cosa
    Cortado --> Vacio: otra app pone texto u otra cosa
    Cortado --> Vacio: Esc (corte de Lumen), aviso Cut cancelled
    Cortado --> Vacio: end_paste, todo lo cortado ya se movio
    Cortado --> Cortado: end_paste, quedan entradas que existen
```

| De | A | Disparador | Guarda | Código |
|---|---|---|---|---|
| Vacío / Copiado / Cortado | Copiado / Cortado | `Action::Copy` / `Action::Cut`, `Command::Copy` / `Command::Cut` | selección no vacía (`set_clipboard` no hace nada con selección vacía) | `LumenApp::set_clipboard` |
| Cortado | Vacío | `Action::Cancel` | el corte es de Lumen (no `clip_outside`); no hay filtro, selección múltiple, cuenta, listado plano ni pegado en espera que absorban primero, y no hay `job` en curso (con un `job`, Esc lo cancela en su lugar); publica `Order::Clear(Whose::Lumen)`, que el backend cumple solo si lo de Lumen sigue puesto | `handle_action` (rama `Action::Cancel`) |
| Cortado | Vacío o Cortado | Fin del pegado | solo si el portapapeles sigue siendo ese corte: mismas rutas y `clip_serial == batch_clip` (un corte de Lumen posterior, aunque igual, queda intacto). Excepción: si el pegado era de un corte de otra app y lo que hay ahora es de otra app con las mismas rutas, cuenta como el mismo (GNOME vuelve a avisar la selección al recibir el foco). Se retiran las rutas que ya no existen (`fs::ops::exists`). Sin ninguna, publica `Order::Clear`; si quedan menos, un corte de Lumen se publica de nuevo (`Order::Rest`) y uno de otra app solo se recorta en Lumen | `LumenApp::end_paste` |
| Vacío | Vacío | Vuelve un corte ya pegado cuyos archivos no existen (un gestor de portapapeles lo repone) | publica `Order::Clear(Whose::Other(id))` como mucho dos veces por pegado (`clears_left`); después solo no hay nada que pegar | `LumenApp::take_news` |

Un corte de Lumen cuyos archivos ya no existen (otra app lo pegó y lo dejó en el portapapeles, como el Explorador) se olvida al volver el foco a la ventana o al leerse la carpeta (`drop_gone_cut`), así unos archivos nuevos con esos nombres no quedan cortados.

Lo que pone otra app llega por `Board::news` una vez por cuadro (`LumenApp::take_news`), sea cual sea el estado, y no toca un lote en curso. Gana lo último copiado. Cada selección de otra app trae un id propio, y el backend avisa `Reading` en cuanto cambia el dueño, antes de pedirle nada. Un pegado pedido mientras se lee solo se ejecuta con la lista de esa selección; si otra ocupa su lugar se descarta con el aviso `Paste cancelled: press Ctrl+V again`. `Order::Put` siempre se cumple; `Order::Rest` y `Order::Clear` solo si aquello sobre lo que actúan sigue puesto cuando el backend actúa.

Una soltada (`drop_into`) deja el portapapeles como estaba (`src/app.rs`, test `a_drop_moves_into_the_folder_and_leaves_the_clipboard_alone`).

## Entrada de la Papelera de reciclaje (Windows)

```mermaid
stateDiagram-v2
    [*] --> Reciclada: Windows crea el par I y R
    Reciclada --> Restaurada: restore, Command::Restore
    Reciclada --> Purgada: purge, Delete o Empty Trash
    Reciclada --> Ignorada: falta el R o el I es ilegible
    Restaurada --> [*]
    Purgada --> [*]
    Ignorada --> [*]
```

| De | A | Disparador | Guarda | Código |
|---|---|---|---|---|
| Reciclada | Restaurada | Restore en el menú o `restore_picked` | crea la carpeta original si no existe; si el nombre está ocupado usa " (restored)", " (restored 2)"… antes de la extensión; hasta 10 intentos si el nombre se ocupa en medio (`AlreadyExists`); error `every free name was taken` si se agotan; luego borra el registro `$I` | `recycle_bin::restore`, `free_name`, `move_without_replacing` |
| Reciclada | Purgada | Delete o Shift+Delete en la vista, o Empty Trash, tras confirmar | borra `$R` con `ops::delete_forever` y luego `$I` (un `NotFound` en `$I` no es error) | `recycle_bin::purge` |
| Reciclada | Ignorada | Lectura de la carpeta | `read_folder` omite un `$I` sin su `$R`, de más de `MAX_RECORD` bytes o que `parse_info` no entiende | `recycle_bin::read_folder` |

## Hallazgos

Transiciones que el código permite pero quizá no deberían, o viceversa:

1. **Pegar (Ctrl+V) dentro de la papelera de Linux no se rechaza.** `LumenApp::paste_into` solo comprueba `places::is_marker` y `refuse_when_busy`; `drop_into` en cambio rechaza destinos dentro de la papelera (`Nothing can be dropped into the trash`) porque "moved in by hand it would have no record to be restored from" (comentario de `drop_into`). Una entrada pegada en `Trash/files` quedaría sin su `.trashinfo`. Verificar si la vista de la papelera de Linux permite el atajo o si hay otra guarda (no se halló en `src/app.rs`). Mismo hueco para `new_folder` y `new_file`, que solo miran `on_marker`.
2. **La protección contra volver a mandar a la papelera solo cubre la papelera freedesktop.** `LumenApp::removable_selection` usa `self.trash`, que es `None` fuera de Unix (`app.trash = cfg!(unix).then_some(trash)`). En Windows, una ruta dentro de `X:\$Recycle.Bin\…` alcanzada por la caja de ruta no se rechaza ahí aunque `drop_into` sí conoce `places::in_recycle_bin`. Falta verificar si esas rutas pueden listarse como carpeta normal en Windows.
3. **Eliminar es síncrono y no cancelable.** `remove_all` corre en el hilo de la interfaz y se detiene en el primer fallo (las entradas anteriores ya fueron a la papelera o se borraron); solo copiar y mover pasan por `Job`. No es un error sino una asimetría con el flujo de pegado.
4. **`transfer::run` con `replace` manda el destino a la papelera antes de saber si la copia o el movimiento tendrá éxito.** Si después falla, el destino viejo queda en la papelera (recuperable) y el nuevo no llegó. Es coherente con "nada se borra de verdad" pero conviene que el usuario lo sepa.
5. **`Command::OpenWith` se ignora en Windows** (`let _ = app;` en `run_command`); no es alcanzable porque el menú de Windows lo da el shell, pero la variante existe en el tipo común.
