---
title: Búsqueda — flujos
owner: Angelbyte96
sources:
  - src/fs/index.rs
  - src/fs/search.rs
  - src/fs/flat.rs
  - src/fs/watch.rs
  - src/ui/path_popup.rs
  - src/ui/tab_search.rs
  - src/app.rs
  - src/app/**
verified: db68506
status: current
---

# Flujos

## Salto rápido: escribir una palabra en el cuadro de ruta

```mermaid
sequenceDiagram
    autonumber
    actor P as Persona
    participant B as PathPopup (UI)
    participant J as Jump
    participant S as Searcher (hilo)
    participant I as Index (RwLock)
    participant A as LumenApp
    P->>B: Ctrl+L, escribe "down"
    B->>B: is_bare_word: sin barra, sin ~, sin unidad, no es "." ni ".."
    B->>J: refresh(texto, filtros, frecent)
    J->>S: request(consulta, filtros, visitas, RESULTS = 50)
    S->>I: read lock, recorre todos los nodos
    Note over S,I: cada 4096 entradas mira si una peticion mas nueva la reemplazo
    alt la reemplazaron
        S-->>S: termina sin respuesta
    else sigue vigente
        S-->>J: Answer{id, hits} y request_repaint
    end
    P->>B: Enter, Tab o Ctrl+Enter antes de que llegue la respuesta
    B->>B: guarda la tecla en held, no la usa todavia
    J-->>B: la respuesta aterriza
    B->>B: reproduce las teclas guardadas sobre las filas nuevas
    alt Enter sobre una carpeta
        B-->>A: PopupEvent::Go
        A->>A: navigate (ver Navegacion, "Abrir una carpeta")
    else Enter sobre un archivo
        B-->>A: PopupEvent::Open
        A->>A: open_file (aplicacion predeterminada)
    else Ctrl+Enter
        B-->>A: Go con new_tab, o Go a su carpeta con el archivo elegido
    end
```

Cómo se compara y se ordena (`src/fs/search.rs`):

- La consulta se pliega (`fold`): minúsculas y sin acentos, así que «videos» encuentra «Vídeos» y «musica» encuentra «Música»; los espacios se ignoran. Un nombre coincide si contiene las letras en orden, no necesariamente juntas («down» encuentra «Windows NT»; `spread`).
- Marcas: las letras juntas, si las hay, o cada letra en su primer lugar posible tras la anterior (`letters`).
- Orden: carpetas visitadas, luego calidad, luego puntuación, luego las letras más cercanas entre sí, luego menor profundidad: ver el diccionario en [Datos](data.md).
- Una consulta que empieza con punto pide los ocultos; los protegidos de Windows nunca salen por eso, hacen falta «Mostrar archivos del sistema» y Ctrl+H (`search_unless`).
- Una palabra con `/`, `\`, `~`, una unidad de Windows (`C:`), `.` o `..`, o el nombre de un marcador, no es una palabra suelta: filtra la carpeta indicada, como [Navegación](../navigation/README.md) documenta para el cuadro de ruta.
- Medidas que anota el código (versión de publicación, un millón de nombres de 35 letras): 25–40 ms por consulta y 76 ms con una sola letra, que coincide con casi todo (comentario de módulo de `src/fs/search.rs`). No son un compromiso de rendimiento: TBD (owner: Angelbyte96).

Abrir una ventana no rastrea nada: el primer rastreo empieza al abrir el cuadro. Mientras ese rastreo corre, el cuadro muestra «Indexing… N items» y repite la búsqueda como máximo dos veces por segundo si el índice creció (`Jump::refresh`, `Jump::indexing`).

## Rastreo del índice, su renovación y su liberación

```mermaid
sequenceDiagram
    autonumber
    participant A as LumenApp
    participant C as Crawler (hilo, baja prioridad)
    participant R as crawl_share (un hilo por recurso)
    participant I as Index (RwLock)
    participant B as PathPopup y Jump
    A->>B: abrir el cuadro de ruta (Ctrl+L)
    B->>C: sin indice: Crawler::start(scope, on_done) (restart)
    C->>C: lower_priority (prioridad de CPU y de disco al minimo)
    C->>C: scope(): discos y recursos de red
    loop por cada recurso de red
        C->>R: crawl_share(job): un solo hilo por recurso
        R->>I: add (en amplitud, con SHARE_DEPTH = 16)
    end
    loop por cada carpeta, en amplitud
        C->>I: write lock, add de cada entrada
        C->>C: salta SKIPPED_NAMES, skip_paths y otros dispositivos
    end
    C-->>A: done y on_done (request_repaint)
    A->>B: PathPopup::mark_stale tras cada cambio de archivos de Lumen
    B->>B: al abrir el cuadro con indice: start_or_renew
    alt el indice cambio o tiene mas de 600 s
        B->>C: Crawler nuevo (restart)
        C-->>B: is_done del nuevo
        B->>B: swap_in_recrawl: nuevo Searcher y nuevo Crawler, el viejo se suelta y se detiene
    end
    A->>B: logic: release_unused_index
    alt 300 s con el cuadro cerrado
        B->>B: suelta indice, Searcher y rastreos en curso
    else antes
        B->>A: request_repaint_after con lo que falta
    end
```

- En amplitud: las carpetas poco profundas (Descargas, Documentos) están disponibles enseguida (comentario de módulo de `src/fs/index.rs`).
- Un enlace simbólico se registra como la carpeta a la que apunta, pero nunca se sigue; en un recurso de red sí se siguen (gvfs los muestra como carpetas) y por eso hay `SHARE_DEPTH` (`read_folder`, `link_into_share`).
- Un recurso de red que se cuelga no frena a los demás ni a un rastreo nuevo: su hilo queda ocupado y el trabajo nuevo del mismo recurso espera, reemplazando al que esperaba (`crawl_share`).
- Un fallo de lectura de una carpeta no se informa: se salta (`read_folder`: `let Ok(items) = std::fs::read_dir(path) else { return Vec::new() }`), y el índice puede quedar incompleto sin aviso. > Inferred: es una elección para no estorbar al usuario con un rastreo en segundo plano; no hay línea que lo diga.
- Cada operación de archivos de Lumen marca el índice como desactualizado; ver [Operaciones de archivos](../file-operations/README.md). Los cambios que haga otro programa solo entran al índice cuando, al abrir el cuadro, este tiene más de 600 s (`STALE_SECS`); no hay un rastreo periódico por sí solo.
- El índice vive solo mientras se usa: 300 s (`KEEP_SECS`) después de cerrar el cuadro se libera, y la siguiente apertura rastrea de nuevo (ver [Estados](states.md)).

## Listar lo que hay en las subcarpetas (Ctrl+E)

```mermaid
sequenceDiagram
    autonumber
    actor P as Persona
    participant A as LumenApp
    participant V as View
    participant F as Flattener (hilo)
    participant W as Watcher
    participant R as Refresher (hilo)
    P->>A: Ctrl+E (con carpetas elegidas o sin ellas)
    A->>V: set_flat(next_flat(raices, actual, elegidas))
    A->>W: watch(carpeta actual, [])
    A->>F: start(raices, flat_order) en el fotograma siguiente (walk_flat)
    loop mientras corre el recorrido
        F->>F: read_folder, ordena, apila las subcarpetas (nunca entra en un enlace)
        A->>W: watch_more(carpetas leidas) para no perder cambios
    end
    F->>F: lay_out: une las entradas propias y las halladas, ordena y filtra
    F-->>A: FlatRows (el Walk y sus filas listas) y request_repaint
    opt cambio el orden, el filtro o los ocultos mientras tanto (fits es falso)
        A->>F: again: lay_out otra vez en un hilo, sin recorrer de nuevo
        F-->>A: FlatRows
    end
    A->>V: show_flat: muestra las filas ya hechas
    A->>W: renew y watch(carpeta, carpetas listadas)
    alt mas de 5000 carpetas, o el sistema se niega
        W-->>A: take_refused
        A->>A: aviso "Too many folders to watch: press F5 to refresh", flat_refused
    end
    W-->>A: News Folders (un cambio dentro de una carpeta listada)
    A->>R: start(carpetas que cambiaron, con las subcarpetas que tenian)
    R->>R: reread: relee, calcula desaparecidas, nuevas y rehechas, recorre las nuevas
    R-->>A: Reread
    A->>V: apply_reread
    A->>W: watch(...) si cambiaron las carpetas
```

- Con carpetas elegidas (Ctrl+clic, Mayús, Ctrl+A), Ctrl+E lista solo lo que contienen, o las quita si ya estaban listadas; con ninguna, lista la carpeta entera, o la deja sola si ya lo estaba (`next_flat`).
- Cada fila que viene de una subcarpeta muestra su carpeta relativa atenuada tras el nombre («src > util»; `View::relative_parent`); un clic en esa carpeta la abre con la entrada seleccionada (`ListEvent::OpenFolder`, `LumenApp::open_folder_of`). El segundo clic de un doble clic sobre esa carpeta no abre nada en la carpeta nueva (`ends_open_folder_click`).
- Las entradas se unen y ordenan en el hilo del recorrido, no en el de la ventana: con más de un millón de entradas tarda segundos (`FlatOrder::lay_out`, `View::show_flat`). El resultado queda en `View.kids`, así que un cambio de filtro, de orden o de ocultos solo vuelve a filtrar y ordenar las filas (`View::rebuild_rows`, `visible_rows`); con muchas entradas el filtrado se reparte entre hilos (`SPLIT_FILTER`, `in_chunks`).
- F5, o una recarga de la carpeta abierta, sustituye en `kids` solo sus entradas propias (`View::merge_own`); lo hallado dentro de las subcarpetas no cambia hasta que aterriza el recorrido nuevo. Una relectura sí vuelve a unirlo todo en el hilo de la ventana.
- El recorrido ignora lo que no puede leer y deja un enlace a una carpeta en la lista sin entrar en él (sin bucles). Una carpeta sin permiso de lectura se salta sin avisar (`walk_telling`).
- Un cambio en una carpeta ya leída mientras el recorrido aún corre espera a que aterrice: no se pierde, pero no se muestra hasta entonces.
- Operaciones propias de Lumen (renombrar, crear, borrar) en la vista plana no recorren de nuevo: piden una relectura de las carpetas implicadas (`reload_changed`, `Tab.reread_select` para aterrizar sobre la entrada nueva) y, si las carpetas no se vigilan (`flat_refused`), vuelven a listar la carpeta de forma normal.
- Fallo de la relectura: si la carpeta abierta ya no se puede leer, se registra `News::All` y una recarga normal explica el motivo (`poll_reread`).

## Filtrar la carpeta mientras se escribe

```mermaid
sequenceDiagram
    autonumber
    actor P as Persona
    participant I as input::read_actions
    participant A as LumenApp
    participant V as View
    P->>I: pulsa una letra (sin Ctrl ni Alt)
    I-->>A: Action::TypeChar(c)
    alt la tecla es Espacio y el filtro esta vacio
        A->>A: abre o cierra el panel de vista previa
    else Character Key Action = Type In Filter, o modo filtro, o Espacio con texto
        A->>V: push_filter(c)
        V->>V: refilter: visible_rows, selecciona la primera coincidencia
    else Select Typed Item
        A->>A: type_to_select(c): prefijo acumulado, 1 s de pausa lo reinicia
        A->>V: select_prefix (el filtro no cambia)
    else Trigger Hotkey
        A->>A: no hace nada (no hay atajos de una letra)
    end
    P->>A: Esc
    A->>A: orden de Cancel: filtro, selecciones multiples, conteo, recorrido Ctrl+E, copia o movimiento, corte pendiente, y por ultimo quitar la seleccion
```

- Cada palabra del filtro debe aparecer en el nombre, en cualquier orden, sin distinguir mayúsculas ni acentos; cada palabra usa sus propios caracteres, así que «a a» necesita dos «a» (`path_popup::word_ranges`, usado por `visible_rows`). El nombre igual a lo escrito va primero (`is_exact`).
- Los ocultos y los protegidos siguen la regla de siempre (`Filters::allows`): no se listan aunque coincidan, salvo Ctrl+H, y para los protegidos «Mostrar archivos del sistema».
- En la vista Árbol, el filtro actúa sobre las entradas de la carpeta de nivel superior, no sobre las desplegadas; una carpeta que el filtro oculta se lleva a sus hijos (`tree_rows`).
- Entre carpetas el filtro se borra: `View::apply_listing_at` lo vacía si la carpeta es otra, y también si ocultaría la entrada que debía quedar seleccionada.
- Mantener pulsado Retroceso o Esc se detiene tras borrar el último carácter del filtro (`hold_absorbed`, `Action::GoParentHeld`, `Action::CancelHeld`).
- Atajos de una letra en «Trigger Hotkey»: no existen todavía (comentario en `LumenApp::handle_action`).

## Cambiar de pestaña con Buscar pestañas

```mermaid
sequenceDiagram
    autonumber
    actor P as Persona
    participant A as LumenApp
    participant T as TabSearch
    P->>A: Ctrl+Shift+A o el ▾ de la barra de titulo
    A->>T: toggle(active)
    loop cada fotograma con el cuadro abierto
        A->>T: show(tab_entries(ahora))
        T->>T: listed: pestañas cuyo nombre o ruta contiene todas las palabras, primero las que las tienen en el nombre
        T->>T: Arriba y Abajo mueven la fila elegida (con vuelta)
    end
    alt Enter o clic en una fila
        T-->>A: indice de la pestana
        A->>A: select_tab(indice) (ver Navegacion, "Cambiar de pestaña")
    else Esc, Ctrl+Shift+A o clic fuera
        T->>T: close, sin cambiar de pestaña
    end
```

- Cada fila muestra el icono de carpeta, el nombre de la pestaña, la ruta abreviada y «hace cuánto» se usó: «Now» para la activa y para menos de un minuto; luego «N min ago», «N h ago», «N d ago» (`tab_search::ago`). `Tab.used` solo se guarda en memoria y se actualiza al dejar la pestaña (`LumenApp::leave_tab`).
- El texto del campo («Search N tabs…») se compara en minúsculas con el nombre y la ruta mostrada; no se pliegan los acentos aquí, a diferencia del salto rápido y del filtro (`tab_search::listed` usa `to_lowercase`; `search::fold` pliega los acentos).
