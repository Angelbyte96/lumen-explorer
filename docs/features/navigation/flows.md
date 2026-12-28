---
title: Navegación — flujos
owner: Angelbyte96
sources:
  - src/app.rs
  - src/app/**
  - src/fs/lister.rs
  - src/fs/watch.rs
  - src/fs/count.rs
  - src/folder_views.rs
  - src/ui/tree.rs
  - src/input.rs
verified: db68506
status: current
---

# Flujos

Todo ocurre en el hilo de la interfaz, fotograma a fotograma (`LumenApp::ui`, `impl eframe::App`); el trabajo lento (leer carpetas, vigilar, contar) va a hilos que despiertan a la UI con `request_repaint`. Los flujos del Ctrl+E, el filtro, el salto rápido y Buscar pestañas están en [Búsqueda — flujos](../search/flows.md).

## Abrir una carpeta

Cubre Enter o doble clic sobre una carpeta, una miga de pan, un lugar del panel lateral o el cuadro de ruta: todos terminan en `LumenApp::navigate`.

```mermaid
sequenceDiagram
    autonumber
    actor P as Persona
    participant A as LumenApp
    participant L as Lister (hilo)
    participant D as Disco
    participant V as View
    participant H as History
    participant W as Watcher
    P->>A: Enter sobre una carpeta (Action::Activate)
    A->>A: navigate_as(New): cancela el conteo si cambia la carpeta
    A->>L: request(ruta), id = latest_id + 1
    L->>D: read_entries(ruta): metadata, read_dir, ordenar
    alt la carpeta se lee
        D-->>L: entradas
        L-->>A: Listing{id, entradas} y request_repaint
        A->>A: apply: keep_rule, aplica regla o vista predeterminada
        A->>V: apply_listing_at (limpia filtro, totales, arbol y Ctrl+E si es otra carpeta)
        A->>H: settle(New): la carpeta anterior va a back, forward se vacia
        A->>W: watch(carpeta)
        A->>A: recents.visit y visits.visit (no en Refresh ni marcadores)
    else error (no existe, sin permiso, no es carpeta)
        D-->>L: error de E/S
        L-->>A: Listing{id, Err} y request_repaint
        A->>V: error = texto del ListError, la carpeta anterior sigue en pantalla
        A->>H: settle con destino None: no se registra el paso
    end
    Note over A,L: si llega otra peticion antes, el resultado del id menor se descarta en Lister::poll
```

Detalles que el diagrama no recoge:

- `read_entries` devuelve una lista vacía para los marcadores `This PC` y `Recycle Bin`: la UI dibuja sus propias vistas (`src/fs/lister.rs:read_entries`, `LumenApp::on_this_pc`).
- Una entrada ilegible no hace fallar la carpeta: `read_folder` salta las entradas que dan error (`let Ok(item) = item else { continue }`). Un enlace se sigue para saber si apunta a una carpeta; un enlace roto se lista como archivo.
- Retroceso sube con `go_parent` y selecciona la carpeta de la que se viene (`came_from`); Atrás/Adelante usan `go_history` con `NavKind::Back`/`Forward`.
- Los filtros, la selección y los totales de la carpeta anterior se pierden solo si la carpeta es otra (`same_folder` en `View::apply_listing_at`); recargar la misma carpeta los conserva.

## Cambio en disco: recarga automática

```mermaid
sequenceDiagram
    autonumber
    participant D as Disco
    participant N as Hilo notify (Watcher)
    participant A as LumenApp
    participant T as RefreshTimer
    participant L as Lister
    D-->>N: evento (crear, borrar, renombrar, cerrar tras escribir)
    N->>N: note: concerns y covers, acumula en Pending
    N-->>A: wake (solo la primera vez tras cada take_news)
    A->>A: refresh_if_changed: take_news
    A->>T: note_news (vence a los 200 ms)
    Note over T: otras novedades en esa ventana se suman
    A->>T: take_due
    alt hay un listado en curso, o un recorrido de Ctrl+E
        A->>T: note_news otra vez: se reintenta cuando aterrice
    else libre
        A->>L: navigate_as(Refresh) de la carpeta abierta
        L-->>A: Listing
        A->>A: apply_refresh: conserva seleccion, filtro, orden y desplazamiento
    end
```

- Las propias operaciones de Lumen (pegar, borrar, renombrar…) no esperan los 200 ms: `RefreshTimer::note_now` vence de inmediato y `reload` / `reload_changed` vuelven a listar (`src/app.rs`). Ver [Operaciones de archivos](../file-operations/README.md).
- Si las novedades son `News::All` (error del sistema, cambio en la propia carpeta vigilada o demasiadas carpetas), la vista de Ctrl+E vuelve a recorrer todo; con `News::Folders` solo relee esas carpetas: ver [Búsqueda — flujos](../search/flows.md).
- Si el listado de refresco falla porque la carpeta desapareció, `LumenApp::apply` llama a `Watcher::forget`: la siguiente vigilancia de la misma ruta empieza de cero.
- F5 (`Action::Reload`) pide el listado ahora; en `This PC` y en la Papelera de Windows relee los discos o las papeleras (`Command::Refresh`).

## Cambiar de pestaña

```mermaid
sequenceDiagram
    autonumber
    actor P as Persona
    participant A as LumenApp
    participant W as Watcher
    participant L as Lister
    P->>A: Ctrl+Tab / clic en una pestaña / Buscar pestañas
    A->>A: select_tab(i): leave_tab (marca used, cancela conteo, descarta renombrado)
    A->>A: intercambia self.tab con tabs[i] y scroll Instant
    A->>W: watch(carpeta de la pestaña, sin subcarpetas)
    alt no hay un listado en curso
        A->>L: navigate_as(Refresh): la carpeta pudo cambiar mientras no se vigilaba
        L-->>A: Listing y apply_refresh
    end
```

- Una pestaña nueva (`new_tab_at`) hereda orden, ocultos, sistema, tamaño de vista y regla aplicada de la pestaña que la abre (`Tab::new(…, like)`), y lista su carpeta enseguida. `Ctrl+T` elige la carpeta según New Tab Show (`new_tab_folder`: la actual, la personal o la raíz / This PC); el comando «Abrir en pestaña nueva» usa la carpeta elegida.
- Las pestañas que no están en pantalla no se vigilan ni listan hasta que se eligen. Al arrancar con varias pestañas, solo se lista la activa (`LumenApp::start`).
- Cerrar la pestaña activa (`close_tab`) muestra la vecina de la derecha, o la izquierda si era la última; la última pestaña que queda no se cierra.
- `Ctrl+Shift+T` (`reopen_tab`) reabre la última cerrada en su lugar de la barra. `close_tab` guarda de cada una un `ClosedTab`, hasta 20 (`CLOSED_TABS`): carpeta, filtro, carpetas aplanadas, orden, ocultos, vista, historial, rastro de la barra de ruta y nombre del elemento seleccionado, pero no sus entradas, para no retener memoria. La carpeta pasa por la regla de los diseños (`layout_tabs`): si ya no existe se abre el padre más cercano, sin filtro, y se avisa. La lista es de la ventana y no se guarda al cerrar. Las pestañas que reemplaza un diseño no entran en ella.
- Los destinos de soltar de la barra de pestañas se documentan en [Arrastrar y soltar](../drag-and-drop/README.md).

## Guardar y cargar un diseño

- **Guardar** (☰ ▸ Save Layout, o el icono de actualizar del diseño activo): `LumenApp::save_layout` toma de cada pestaña, en orden de la barra, la carpeta, el filtro y las carpetas aplanadas (Ctrl+E), más la pestaña activa y el tamaño de ventana sin zoom o maximizada. `layouts::save` vuelve a leer el archivo, sustituye el diseño del mismo nombre (sin distinguir mayúsculas; conserva el nombre y la posición) o lo añade al final, y lo escribe entero por archivo temporal y renombrado. Un archivo que no se puede leer, o que no es UTF-8, es un error y no se sobrescribe. Si el archivo tenía algo que la lectura no conserva, antes se copia a `layouts.bak`; si la copia falla no se escribe nada. Las pestañas cuya ruta no cabe en una línea se omiten y el aviso dice cuántas.
- **Cargar** (☰ ▸ Load Layout): `LumenApp::load_layout` reemplaza todas las pestañas. Cada carpeta pasa por la regla de la sesión restaurada (`layout_tabs`: el padre más cercano que exista, o la carpeta personal; en Windows This PC y Recycle Bin se conservan). Una carpeta sustituida abre sin filtro ni Ctrl+E y se avisa; las carpetas aplanadas que ya no existen se descartan. Solo lista la pestaña activa; las demás al mostrarse por primera vez, con la primera fila seleccionada. Cada carpeta abre con su vista y orden guardados o por defecto, y los ajustes de ocultos y de sistema son los de la pestaña que estaba en pantalla. Una copia o un movimiento en curso continúa.
- **Ventana**: un diseño maximizado envía `Maximized(true)`. Si no lo está y la ventana sí, envía `Maximized(false)` y manda el tamaño cuando la ventana informa que ya no está maximizada (en Wayland winit ignora un tamaño mientras lo está); tras unos 2 s se abandona (`restore_window`, `send_waiting_size`). El tamaño no supera el del monitor ni baja del mínimo de la ventana; la posición no se guarda.
- **Borrar** (icono de papelera): pide confirmación (`Dialog::DeleteLayout`); con cualquiera de las respuestas vuelve a abrirse la lista, también si el borrado falla (con su error en la línea de errores).
- El cuadro ignora un Enter repetido (mantenido desde el menú o desde la pregunta de borrado), y Guardar toma el nombre después de que el campo reciba la entrada del fotograma.
- El **diseño activo** es el último cargado o guardado en la ventana y se olvida al cerrarla: una sesión restaurada no trae las búsquedas, así que actualizar desde ella borraría las guardadas.

## Vista y orden por carpeta

```mermaid
sequenceDiagram
    autonumber
    actor P as Persona
    participant A as LumenApp
    participant F as FolderViews
    participant C as Archivo de configuracion
    P->>A: abre una carpeta
    A->>A: apply: keep_rule (guarda la vista de la carpeta que se deja)
    A->>F: rule_for(carpeta): su regla propia, o la de la carpeta superior mas cercana con alcance Tree
    alt hay regla
        F-->>A: Look de la regla
    else sin regla
        A->>A: usa default_look
    end
    A->>A: view_size y sort de la pestaña = Look, look_for = (carpeta, Look)
    P->>A: cambia la vista o el orden
    A->>F: keep_rule: update(carpeta, Look) si hay regla que la cubre
    P->>A: candado: Esta carpeta / Esta carpeta y subcarpetas
    A->>F: set(carpeta, Scope, Look actual)
    A->>C: save_settings (fusiona con lo que otra ventana haya escrito)
```

- Una carpeta sin regla no recuerda el cambio: la siguiente carpeta sin regla se abre con la vista predeterminada otra vez. `FolderViews::update` devuelve `false` sin crear reglas (`src/folder_views.rs:update`).
- «Establecer como predeterminada» (`ToolbarEvent::SetDefaultView`) copia la vista y el orden mostrados a `default_look`.
- Dos ventanas de Lumen escriben solo lo que cambiaron: `FolderViews::merge` aplica a las reglas del disco las altas, cambios y bajas hechas en esta ventana (`src/config.rs`, `src/folder_views.rs:merge`).

## Calcular el tamaño de una carpeta (Alt+R)

```mermaid
sequenceDiagram
    autonumber
    actor P as Persona
    participant A as LumenApp
    participant C as Count (hilo)
    participant D as Disco
    participant V as View
    P->>A: Alt+R con una carpeta seleccionada
    A->>A: count_selected: cancela un conteo anterior (solo importa el nuevo)
    A->>C: Count::start(ruta)
    loop por cada carpeta leida
        C->>D: read_dir, metadata de cada entrada
        C-->>A: Progress (como maximo cada 100 ms) y wake
    end
    alt termina
        C-->>A: Finished(Ok(Some(Totals)))
        A->>V: set_totals(ruta, Totals): una columna de conteo reordena las filas
        A->>A: aviso si hubo subcarpetas ilegibles
    else Esc o cambio de carpeta o de pestaña
        A->>C: cancel
        C-->>A: Finished(Ok(None)), sin totales
    else la carpeta raiz no se puede leer
        C-->>A: Finished(Err)
        A->>V: error con el motivo
    end
```

- Solo se guarda el resultado si la carpeta sigue en pantalla (`LumenApp::finish_count` comprueba `View::lists`). Los totales se descartan al abrir otra carpeta.
- La barra de estado muestra el avance: `counting_text` («Calculating “nombre”… N folders · M files»).
- Solo hay un conteo a la vez; Esc lo detiene después de borrar el filtro y las selecciones múltiples (`Action::Cancel`).

## Desplegar una carpeta (vista Árbol)

1. Clic en el chevron o → sobre una carpeta (`ListEvent::Unfold`, `View::tree_side`): `View::toggle_open` llama a `Tree::unfold` y reconstruye las filas.
2. En el mismo fotograma `LumenApp::read_kids` toma `Tree::take_wanted` y pide cada lectura a `Readers::request`; `Tree::started` anota el id.
3. `poll_kids` aplica cada resultado con `View::apply_kids` si `Tree::set` lo acepta (la carpeta sigue desplegada y el id no es viejo); las filas se reconstruyen y el cursor se queda en su entrada.
4. Una carpeta que no se puede leer queda desplegada y vacía (`Kids::Unreadable`).

Si una entrada seleccionada por ruta (renombrado, entrada nueva) está dentro de una carpeta desplegada aún sin leer, `View.want` la guarda y se selecciona cuando aterriza la lectura de su carpeta (`View::apply_kids`). Fuera de la vista Árbol, `View::fold_all` pliega todo en cada fotograma (`LumenApp::ui`).
