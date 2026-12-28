---
title: Lugares — estados
owner: Angelbyte96
sources:
  - Cargo.toml
  - src/places.rs
  - src/app.rs
  - src/app/**
  - src/ui/sidebar.rs
  - src/ui/recycle_view.rs
  - src/recycle_bin.rs
verified: db68506
status: current
---

# Estados

Ninguna entidad de los lugares tiene un campo `status` explícito: los estados salen de combinaciones de campos y de hilos. Se documentan los ciclos con transiciones propias: un marcador, la lectura de los discos, la lectura de la Papelera de reciclaje y las secciones del panel. La selección de la Recycle Bin y el orden de las tablas son valores, no ciclos (ver [Datos](data.md)).

## Marcador de una carpeta

Una carpeta está marcada si su ruta está en `Bookmarks.paths`. El estado se lee con `Bookmarks::contains`; la estrella de la barra y el texto del menú («Add to Bookmarks» o «Remove from Bookmarks») salen de ahí.

```mermaid
stateDiagram-v2
    [*] --> NoMarcada
    NoMarcada --> Marcada: toggle
    Marcada --> NoMarcada: toggle
    NoMarcada --> Marcada: otra ventana la anade y se guarda
    Marcada --> NoMarcada: otra ventana la quita y se guarda
    NoMarcada --> NoMarcada: toggle de un marcador de lugar (se ignora)
```

| De | A | Disparador | Guarda | Código |
|---|---|---|---|---|
| NoMarcada | Marcada | Ctrl+D, la estrella de la barra, «Add to Bookmarks» del menú del panel o de la lista | la ruta no es un marcador de lugar (`is_marker`); aviso «Added “…” to bookmarks» | `LumenApp::toggle_bookmark`, `Bookmarks::toggle` (devuelve `true`) |
| Marcada | NoMarcada | los mismos | ídem; aviso «Removed “…” from bookmarks» | `Bookmarks::toggle` (devuelve `false`) |
| NoMarcada | NoMarcada | los mismos, sobre This PC o la Recycle Bin | `toggle_bookmark` sale sin hacer nada ni avisar | `LumenApp::toggle_bookmark` |
| cualquiera | otra | la otra ventana guarda y esta vuelve a guardar | `Config::merge` aplica solo lo que cada ventana cambió; la ventana que guarda adopta la lista mezclada | `LumenApp::save_settings`, `Config::merge` |

Una carpeta marcada que se borra o se mueve **sigue marcada**: ningún código comprueba que el marcador exista (`Bookmarks::from_paths` solo quita repetidos).

## Lectura de los discos (Storage y This PC)

Un solo hilo a la vez (`DiskReader.receiver`); mientras corre, el reloj no se consulta. Los discos de la última lectura siguen en pantalla hasta que llega la nueva (`apply_disks`).

```mermaid
stateDiagram-v2
    [*] --> SinLeer
    SinLeer --> Leyendo: refresh_disks (primera vez)
    Leyendo --> EnReposo: poll recibe los discos
    Leyendo --> EnReposo: hilo terminado sin respuesta
    EnReposo --> Leyendo: pasaron 5 s
    EnReposo --> Leyendo: cambio de letras de unidad (Windows)
```

| De | A | Disparador | Guarda | Código |
|---|---|---|---|---|
| SinLeer | Leyendo | el panel está abierto, o se muestra This PC o la Recycle Bin | `DiskClock::due`: `read` es `None` | `LumenApp::refresh_disks_with`, `DiskClock::due`, `DiskReader::start` |
| EnReposo | Leyendo | cada fotograma con el panel o la vista visibles | `now − última lectura ≥ DISKS_INTERVAL` (5 s); o, en Windows, `drives_changed(old, new)` con la máscara mirada cada `MASK_INTERVAL` (500 ms) | `DiskClock::due`, `places::drive_mask`, `drives_changed` |
| Leyendo | EnReposo | el hilo envía la lista | `poll` devuelve `Some`; `apply_disks` reemplaza `disks` y rehace las filas de This PC (`rebuild_drives`) | `DiskReader::poll`, `LumenApp::apply_disks` |
| Leyendo | EnReposo | el hilo termina sin enviar (`Disconnected`) | no cambia nada; se lee otra vez en la siguiente consulta | `DiskReader::poll` |
| EnReposo | EnReposo | panel cerrado y no se muestra This PC ni la Recycle Bin | no se consulta el reloj: no hay lectura periódica | `LumenApp::show_sidebar` (`if self.sidebar_open`) |

Un cambio de unidades que ocurre mientras se lee se nota después: el reloj no se consulta durante la lectura (comentario de `refresh_disks_with`) pero conserva la máscara anterior, así que la comparación posterior lo detecta. Una unidad de red caída retrasa la lectura entera; mientras tanto las filas anteriores se quedan (mismo comentario).

## Lectura de la Papelera de reciclaje (Windows)

Los campos son `recycle_stale`, `recycle_shown`, `recycle_reader` y `recycled`. La vista dice «Reading the Recycle Bin…» mientras la lista está vacía y la lectura está pendiente (`loading = stale || running`), y «The Recycle Bin is empty» cuando no hay nada.

```mermaid
stateDiagram-v2
    [*] --> NoMostrada
    NoMostrada --> Obsoleta: se muestra la vista
    Obsoleta --> Obsoleta: aun no se conoce ninguna unidad
    Obsoleta --> Leyendo: hay unidades y no hay lectura en curso
    Leyendo --> Leida: poll recibe las entradas
    Leida --> Obsoleta: F5, clic de nuevo en el lugar, restaurar o purgar
    Leida --> NoMostrada: se cambia de carpeta
    Obsoleta --> NoMostrada: se cambia de carpeta
    Leyendo --> NoMostrada: se cambia de carpeta (la lectura termina igual y se toma)
```

| De | A | Disparador | Guarda | Código |
|---|---|---|---|---|
| NoMostrada | Obsoleta | la pestaña pasa a mostrar la Recycle Bin | `shown && !recycle_shown` | `LumenApp::poll_recycle` |
| Obsoleta | Obsoleta | no se ha leído ningún disco aún | `disks.0` es `None`: se pide leer los discos y se vuelve a intentar cuando llegue | `poll_recycle`, `refresh_disks` |
| Obsoleta | Leyendo | el siguiente fotograma | `shown`, `recycle_stale` y ninguna lectura en curso; `recycle_stale = false` y se lanzan `recycle_bin::read_all` sobre las raíces locales (`recycle_roots`: sin unidades de red) | `poll_recycle`, `recycle_bin::Reader::start` |
| Leyendo | Leida | el hilo termina | `Reader::poll`; se ordena por `recycle_sort` y `Picks::keep` descarta lo que ya no está | `poll_recycle` |
| Leida | Obsoleta | F5 (`Command::Refresh`), clic otra vez en el lugar (un listado de la misma ubicación, `apply`), restaurar o purgar (`forget_recycled`) | — | `LumenApp::run_command`, `apply`, `forget_recycled` |

Restaurar o purgar saca de la vista **en el momento** las entradas que ya no existen (`forget_recycled`) y marca la lista como obsoleta para releerla; el resultado (cuántas se restauraron, el primer error) lo da la operación (ver [Operaciones de archivos — estados](../file-operations/states.md)).

## Secciones del panel lateral

Cada sección es un `CollapsingState` de egui con su identificador (`("lumen_section", título)`). El estado vive en la memoria de egui, que no se guarda (`Cargo.toml` activa `eframe` sin su característica `persistence`) ni está en el archivo de ajustes: al reiniciar vuelven al valor por defecto.

| Sección | Abierta al inicio | Código |
|---|---|---|
| Bookmarks | sí (con la ayuda «Ctrl+D or ☆ adds the folder you are in» si está vacía) | `src/ui/sidebar.rs:show` |
| Places | sí | ídem |
| Storage | sí | ídem |
| Recents | **no** | ídem |

| Tecla (con el panel enfocado) | Sobre un título | Sobre un elemento | Código |
|---|---|---|---|
| ↓ / ↑ | mueve el anillo | mueve el anillo | `sidebar::walk` |
| Inicio / Fin | primer / último | primer / último | `walk` |
| → | abre la sección cerrada; si está abierta, baja al primer elemento | — | `walk`, `set_open` |
| ← | cierra la sección abierta | sube al título | `walk` |
| Enter | abre o cierra la sección | abre la carpeta (`SidebarEvent::Open`) | `walk` |

El anillo arranca en la carpeta en pantalla cada vez que el panel recibe el foco (`stop.gained_focus()`); Esc suelta el foco y devuelve las teclas a la lista (comentario de `show`).

## Hallazgos

- **Un marcador no se restaura al reabrir** (una pestaña en This PC o la Recycle Bin vuelve a la carpeta personal): ver [Navegación — estados](../navigation/states.md).
- **El estado abierto o cerrado de las secciones no se guarda.** Recents empieza cerrada y las demás abiertas en cada arranque, aunque la persona las haya plegado. > Inferred: puede ser intencional (no hay clave en `Config` ni persistencia de egui); pendiente de confirmar por Angelbyte96.
