---
title: Búsqueda — estados
owner: Angelbyte96
sources:
  - src/fs/index.rs
  - src/fs/search.rs
  - src/fs/flat.rs
  - src/ui/path_popup.rs
  - src/ui/tab_search.rs
  - src/app.rs
  - src/app/**
verified: db68506
status: current
---

# Estados

Ninguna de estas entidades tiene un campo `status`; los estados salen de combinaciones de banderas e hilos, igual que en [Navegación — estados](../navigation/states.md). Se documentan cinco ciclos de vida.

## Índice del salto rápido (`Crawler`)

```mermaid
stateDiagram-v2
    [*] --> Rastreando: se abre el cuadro de ruta y no hay indice
    Rastreando --> Completo: termina el rastreo de las raices locales
    Completo --> Renovando: start_or_renew al abrir el cuadro
    Renovando --> Completo: swap_in_recrawl (el nuevo termino)
    Rastreando --> [*]: 300 s con el cuadro cerrado
    Completo --> [*]: 300 s con el cuadro cerrado
    Renovando --> [*]: 300 s con el cuadro cerrado
```

| De | A | Disparador | Guarda | Código |
|---|---|---|---|---|
| (nada) | Rastreando | se abre el cuadro de ruta (`PathPopup::open` activa `check_index`) | no hay índice (nunca se abrió el cuadro, o ya se liberó); en pruebas la app no instala el salto rápido (`if !cfg!(test)`); `scope()` se evalúa dentro del hilo para que leer los montajes no bloquee la ventana | `Jump::start_or_renew`, `start_index`, `Crawler::start` |
| Rastreando | Completo | termina `crawl` de las raíces locales | se marca `done` (`Release`); los recursos de red siguen en sus hilos y **no** cuentan para `done` | `Crawler::start`, `Crawler::is_done` |
| Completo | Renovando | se abre el cuadro de ruta y ya hay índice | no hay otro rastreo de renovación en curso, el actual terminó, y `changed` o han pasado `STALE_SECS` (600 s) desde `started` | `Jump::start_or_renew` |
| Renovando | Completo | el rastreo nuevo termina | se reemplaza el `Searcher` y el `Crawler`; `shown` y `asked` se reinician; los resultados viejos siguen en pantalla hasta que llega la respuesta nueva | `Jump::swap_in_recrawl` |
| cualquiera | (nada) | pasan `KEEP_SECS` (300 s) desde que se cerró el cuadro | el cuadro está cerrado; reabrirlo antes conserva el índice y la cuenta empieza de nuevo al cerrarlo. Se sueltan el índice, su `Searcher`, el rastreo en curso y el de renovación | `PathPopup::release_unused_index`, `LumenApp::logic` |
| cualquiera | (nada) | se suelta el `Crawler` (liberación, cierre de la app, o sustitución por el rastreo nuevo) | `Drop` activa `cancel`; `crawl` lo mira antes de cada carpeta | `impl Drop for Crawler` |

Mientras el primer rastreo no termina no hay renovación (no hay un índice terminado que renovar): `start_or_renew` exige `crawler.is_done()`. Cada recurso de red tiene a lo sumo un hilo; un rastreo nuevo del mismo recurso espera al anterior y reemplaza a uno que aún no empezó (`crawl_share`, `BUSY_SHARES`).

La liberación se comprueba en `LumenApp::logic`, que corre antes de cada fotograma y también cuando la ventana está minimizada o tapada (ahí eframe no llama a `ui` y el tiempo de egui queda en el último fotograma mostrado, así que se usa el de `raw_input_hook`). Mientras el cuadro esté cerrado y haya índice, cada fotograma pide otro para cuando venza el plazo (`request_repaint_after`), de modo que una ventana en reposo despierta a liberarlo.

Sin índice, `mark_stale` no hace nada. `changed` se enciende con `PathPopup::mark_stale`, que llama `LumenApp` tras pegar o mover (`finish_job`), crear archivo o carpeta, renombrar, borrar (`remove_all`), vaciar la papelera de Linux (`Dialog::EmptyTrash` con `TrashBin::Trash`) y restaurar de la papelera de Windows (`restore_picked`). Vaciar la papelera de Windows (`purge_recycled`) no la llama.

## Una búsqueda del salto rápido

```mermaid
stateDiagram-v2
    [*] --> SinPedir
    SinPedir --> Buscando: refresh (texto sin ruta)
    Buscando --> Buscando: texto, filtros o indice cambian
    Buscando --> Mostrada: llega la respuesta mas nueva
    Mostrada --> Buscando: texto cambia, o el rastreo avanzo
    Mostrada --> SinPedir: close del cuadro
    Buscando --> SinPedir: close del cuadro
```

| De | A | Disparador | Guarda | Código |
|---|---|---|---|---|
| SinPedir | Buscando | el texto del cuadro es una palabra suelta (`is_bare_word`) | no hay `asked`, o cambió `query` o `filters` | `Jump::refresh` |
| Mostrada | Buscando | el rastreo siguió | `asked.done` es falso y (el rastreo terminó, o hay más entradas y pasaron `REFRESH_SECS` = 0,5 s) | `Jump::refresh` |
| Buscando | Buscando | llega otra petición antes de la respuesta | la anterior se detiene en la siguiente comprobación (cada `STOP_EVERY` = 4096 entradas) y no envía respuesta | `Searcher::request`, `search_unless` |
| Buscando | Mostrada | llega la respuesta | solo la de la petición más reciente (`answer.id == latest_id`); las otras se descartan | `Searcher::poll`, `Jump::refresh` |
| cualquiera | SinPedir | Escape, clic fuera, Enter o Ctrl+Enter con fila, botón de cerrar | `PathPopup::close` vacía `hits`, `held` y `held_moves` | `PathPopup::close`, `Jump::reset` |

Mientras la respuesta está pendiente (`Searcher::is_pending(shown)`), Tab, Enter y Ctrl+Enter se guardan en `held` y las flechas en `held_moves`; cuando la respuesta aterriza se reproducen sobre ella, para no usar una fila de la palabra anterior (`PathPopup::show`).

## Listado de subcarpetas (Ctrl+E)

El estado se lee de `View.flat` (vacío o no), `Tab.flattener`, `Tab.refresher`, `Tab.flat_due` y `Tab.flat_refused`.

```mermaid
stateDiagram-v2
    [*] --> Normal
    Normal --> Recorriendo: Ctrl+E (next_flat no vacio)
    Recorriendo --> Listada: poll_flat (el recorrido aterriza)
    Recorriendo --> Normal: Esc (cancel_flat)
    Recorriendo --> Normal: Ctrl+E de nuevo o otra carpeta
    Listada --> Releyendo: News Folders y start_reread
    Releyendo --> Listada: poll_reread
    Listada --> Recorriendo: F5, News All, o recarga (flat_due)
    Listada --> SinVigilancia: check_refused
    SinVigilancia --> Recorriendo: F5
    Listada --> Normal: Ctrl+E sin elegidas, otra carpeta
    Releyendo --> Recorriendo: F5 o News All
    Releyendo --> Normal: otra carpeta o Ctrl+E
    SinVigilancia --> Normal: Ctrl+E u otra carpeta
```

| De | A | Disparador | Guarda | Código |
|---|---|---|---|---|
| Normal | Recorriendo | Ctrl+E, o «Toggle Subfolders» del menú ⋮ | no es un marcador (`This PC`, `Recycle Bin`); `next_flat` da raíces: la carpeta entera si no hay carpetas elegidas, o solo las elegidas | `LumenApp::toggle_flat`, `next_flat`, `View::set_flat` |
| Recorriendo | Listada | termina el recorrido | `roots == flat_roots()` (una raíz de un Ctrl+E anterior se descarta); las filas llegan ordenadas y corresponden a la vista de ahora (`View::fits`; si no, se ordenan otra vez en un hilo y sigue en Recorriendo); se vigilan las carpetas leídas | `LumenApp::poll_flat`, `View::show_flat`, `Watcher::watch` |
| Recorriendo | Normal | Esc, con el filtro ya vacío y sin conteo | `Action::Cancel` llama a `cancel_flat` solo si había un recorrido en marcha; muestra «Listing cancelled» | `LumenApp::cancel_flat`, `handle_action` |
| Recorriendo o Listada | Normal | Ctrl+E otra vez | `next_flat` da vacío si ya se lista toda la carpeta, o si no hay carpetas elegidas y hay raíces; con carpetas elegidas ya listadas, solo se quitan esas | `next_flat`, `View::clear_flat` |
| cualquiera | Normal | se abre otra carpeta | `View::apply_listing_at` vacía `flat` si la carpeta es otra | `View::apply_listing_at` |
| Listada | Releyendo | `News::Folders` con cambios en carpetas listadas | `Tab.flat_refused` es falso y no hay listado, recorrido, `flat_due` ni relectura en curso (`refresh_for`) | `LumenApp::refresh_for`, `start_reread`, `fs::flat::reread` |
| Releyendo | Recorriendo | F5 o `News::All` mientras relee | `reload_if_idle` suelta la relectura y la recarga recorre todo de nuevo (`flat_due`) | `LumenApp::reload_if_idle`, `walk_flat` |
| Releyendo | Listada | termina la relectura | la raíz y la carpeta abierta no cambiaron; si la carpeta abierta no se puede leer, se pide una recarga | `LumenApp::poll_reread`, `View::apply_reread` |
| Listada | Recorriendo | F5, `News::All`, demasiadas carpetas, una recarga del mismo listado | `LumenApp::apply` fija `flat_due = is_flat()`; `walk_flat` arranca otro recorrido; F5 antes suelta el recorrido en marcha | `LumenApp::walk_flat`, `handle_action` (`Action::Reload`) |
| Listada | SinVigilancia | más de `WATCH_LIMIT` (5000) carpetas, o el sistema las rechaza | `Watcher::take_refused`; aviso «Too many folders to watch: press F5 to refresh» | `LumenApp::check_refused` |

Mientras corre un recorrido (`Tab.flattener`) la vista no se recarga sola: `reload_if_idle` y `refresh_for` devuelven `false` y las novedades vuelven a esperar (`refresh_if_changed`). Las carpetas que el recorrido ya leyó se vigilan en marcha (`Watcher::watch_more`) para no perder cambios (`LumenApp::poll_flat`).

## Modo filtro (Ctrl+F)

El campo `LumenApp.filter_mode: Option<bool>` guarda el modo: `None` (letras según «Character Key Action»), `Some(false)` (modo filtro sin texto todavía) y `Some(true)` (modo filtro con texto).

```mermaid
stateDiagram-v2
    [*] --> Inactivo
    Inactivo --> ModoVacio: Ctrl+F con el filtro vacio
    Inactivo --> ModoConTexto: Ctrl+F con texto en el filtro
    ModoVacio --> ModoConTexto: se escribe una letra
    ModoConTexto --> Inactivo: el filtro queda vacio
    ModoVacio --> Inactivo: Esc
    ModoConTexto --> Inactivo: Esc
```

| De | A | Disparador | Guarda | Código |
|---|---|---|---|---|
| Inactivo | ModoVacío o ModoConTexto | Ctrl+F | `Some(!filter.is_empty())` | `Action::FilterMode` en `LumenApp::handle_action` |
| ModoVacío | ModoConTexto | una letra | `settle_filter_mode` ve texto en el filtro | `LumenApp::settle_filter_mode` |
| ModoConTexto | Inactivo | el filtro vuelve a estar vacío (Retroceso, Esc, o un cambio de carpeta que lo limpió) | `Some(true)` con filtro vacío pasa a `None`; un Retroceso que borra el último carácter termina el modo sin subir de carpeta (`hold_absorbed`) | `LumenApp::settle_filter_mode`, `filter_mode_shown` |
| ModoVacío o ModoConTexto | Inactivo | Esc | `Action::Cancel` toma el modo; usa la pulsación (el modo es lo más suave que Esc deshace) | `LumenApp::handle_action` (`Action::Cancel`) |

El filtro en sí (`View.filter`) crece con `push_filter`, mengua con `pop_filter` y se vacía con `clear_filter`; cada cambio vuelve a calcular `rows` y selecciona la primera coincidencia (`View::refilter`). Con «Select Typed Item», las letras no tocan el filtro: `LumenApp::type_to_select` acumula un prefijo, que se olvida tras `TYPE_SELECT_RESET` = 1 s sin teclear, y una letra repetida salta a la siguiente entrada con esa inicial.

## Buscar pestañas (`TabSearch`)

```mermaid
stateDiagram-v2
    [*] --> Cerrado
    Cerrado --> Abierto: Ctrl+Shift+A o el boton de la barra
    Abierto --> Cerrado: Ctrl+Shift+A, Esc o clic fuera
    Abierto --> Cerrado: Enter o clic en una fila (devuelve la pestana)
```

| De | A | Disparador | Guarda | Código |
|---|---|---|---|---|
| Cerrado | Abierto | `Action::SearchTabs` o el ▾ de `caption` | `TabSearch::toggle(active)`; la fila elegida empieza en la pestaña activa y el texto, vacío | `TabSearch::open`, `LumenApp::handle_action` |
| Abierto | Cerrado | Esc o Ctrl+Shift+A | `Keys::close` | `TabSearch::show` |
| Abierto | Cerrado | Enter o clic en una fila | hay alguna fila listada; devuelve el índice y `LumenApp::select_tab` lo activa | `TabSearch::show`, `LumenApp::select_tab` |
| Abierto | Cerrado | clic fuera del cuadro | `Modal::should_close` | `TabSearch::show` |

Con el cuadro abierto, la lista no lee teclas (`overlay_open` incluye `tab_search.is_open()`; `LumenApp::overlay_open`). Escribir limpia la fila elegida a la primera coincidencia (`self.picked = 0` si el campo cambió).

## Hallazgos

- **`Crawler::is_done` no espera a los recursos de red.** Cada recurso de red corre en su propio hilo, fuera de `done`, a propósito: «one that hangs only loses its own entries and never holds back the rest or a re-crawl» (comentario en `Crawler::start`, `src/fs/index.rs`). Consecuencia deducida: con el rastreo local terminado, `Jump::refresh` deja de repetir la búsqueda cuando el índice crece (solo repite mientras `!asked.done`), así que lo que aporte un recurso de red tarde no aparece hasta la siguiente consulta, o hasta un rastreo de renovación. > Inferred: es una limitación aceptada, no un error; pendiente de que Angelbyte96 lo confirme.
- **Escape en Ctrl+E.** El diagrama de arriba coincide con la intención del README (Esc detiene el listado y deja la carpeta sola): `cancel_flat` solo actúa si hay un recorrido en marcha; con la vista ya listada, Esc no la deshace (hay que usar Ctrl+E). Coincide con lo documentado, solo se deja constancia.
