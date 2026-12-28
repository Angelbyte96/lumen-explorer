---
title: Arrastrar y soltar — flujos
owner: Angelbyte96
sources:
  - src/app.rs
  - src/app/**
  - src/drag.rs
  - src/ui/dnd.rs
  - src/wayland_dnd.rs
  - src/windows_drag.rs
  - src/portal.rs
verified: db68506
status: current
---

# Flujos

Todo ocurre fotograma a fotograma en el hilo de la interfaz (`LumenApp::ui`); lo lento (leer la lista de otra app, escribir en tuberías, hablar con el portal) va a hilos de fondo. El orden dentro del fotograma importa y está en `src/app.rs:LumenApp::ui`:

1. `dnd::set_outside(Receiver::poll(..))` (solo Linux) y `dnd::set_trash(..)`, antes de dibujar ningún destino.
2. Se dibujan los destinos: lista, panel lateral, pestañas. Cada uno llama a `dnd::over` y, si acepta, a `dnd::aim`.
3. `dnd::take_drop` → `run_drop` → `drop_into`.
4. `Receiver::carry_out` (Linux) o `windows_drag::carry_out` (Windows).
5. `dnd::finish` (la etiqueta) y `Receiver::answer` (Linux).
6. Al inicio del fotograma siguiente, `raw_input_hook` → `dnd::end_hand_off`.

## Soltar entradas dentro de Lumen

```mermaid
sequenceDiagram
    autonumber
    actor P as Persona
    participant L as Lista (fila de carpeta)
    participant D as ui::dnd
    participant A as LumenApp
    participant F as Pegado (start_batch)
    P->>L: arrastra una fila (boton primario)
    L->>D: start(response, carry): set_payload(Drag)
    loop cada fotograma mientras arrastra
        L->>D: over(ctx, clip, rect, carpeta)
        D->>D: Drag::mode_for(carpeta, teclas)
        alt acepta
            D-->>L: lit = true, guarda Aim
            L->>L: dibuja lit_shape
        else rechaza o es la papelera
            D-->>L: lit = false
        end
        A->>D: finish(ctx): etiqueta "Move {n} to {carpeta}" o "Copy ..."
    end
    P->>L: suelta el boton sobre la carpeta
    L->>D: aim guarda Dropped (let_go)
    A->>D: take_drop(ctx)
    D-->>A: Dropped{drag, target, keys}
    A->>A: run_drop: mode_for(target, keys)
    alt Some(mode)
        A->>A: drop_into: no This PC, no papelera, no hay otra operacion
        A->>F: start_batch(rutas, destino, modo)
    else None
        A->>A: no hace nada
    end
```

Detalles que el diagrama no recoge:

- **Qué se lleva.** Si la fila está resaltada se lleva toda la selección; si no, solo esa entrada (`dnd::carry`). El orden es el de la lista.
- **La suelta sobre algo que no es carpeta** (archivo, hueco, espacio vacío) apunta a la carpeta en pantalla: `dnd::background` llama a `over` con `view.current`, y quien dibuja lo omite mientras el puntero está sobre una carpeta, que toma la suelta o, si la rechaza, sigue rechazada.
- **Etiqueta.** «1 item» o «{0} items»; con carpeta bajo el puntero, «Move {0} to {1}» o «Copy {0} to {1}» (textos de `dnd::finish`). No se dibuja en el fotograma en que se suelta el botón.
- **Desplazamiento en bordes.** `dnd::edge_scroll` desplaza la lista según `band_speed` (hasta 800 puntos/s) cuando el puntero está dentro de la franja de 40 puntos de un borde de la lista, y pide repintar mientras el puntero esté quieto.
- **Modo.** Ctrl copia, Shift mueve (Ctrl gana); sin teclas, mueve si la primera entrada y la carpeta están en el mismo disco y copia si no (`same_disk`; si no se puede saber, se considera otro disco: una copia deja el origen donde estaba). Mover a la carpeta donde ya están todas las entradas se rechaza.
- **Si hay otra operación en curso**, `drop_into` llama a `refuse_when_busy` y no empieza otra (ver [Operaciones de archivos](../file-operations/states.md)).

## Recibir archivos de otra app (Wayland)

```mermaid
sequenceDiagram
    autonumber
    actor P as Persona
    participant X as Otra app
    participant C as Compositor
    participant H as Hilo lumen-wayland-dnd
    participant R as Hilo de lectura
    participant U as LumenApp (fotograma)
    P->>X: arrastra archivos hacia Lumen
    C->>H: wl_data_device Enter(oferta, posicion)
    H->>H: entered: la oferta anuncia text/uri-list
    H->>X: offer.receive(text/uri-list, tuberia)
    H->>R: lanza la lectura (hasta 4 MiB)
    X-->>R: escribe la lista
    R->>H: listed(id, rutas)
    C->>H: Motion(x, y), Action(copy o move)
    H->>U: request_repaint
    U->>U: Receiver::poll devuelve Outside{drag, at, keys, released}
    U->>U: destinos usan Outside en lugar del puntero de egui
    U->>H: answer(veredicto): accept + set_actions
    P->>X: suelta el boton
    C->>H: Drop
    H->>H: dropped: hay accion acordada, released = true
    U->>U: un destino toma la suelta: run_drop con keys de la accion
    U->>H: answer(took): finish y destroy de la oferta
```

Detalles:

- **Mientras el arrastre está sobre la ventana, winit y egui no reciben eventos de puntero**; la posición, las teclas y la suelta salen del compositor (comentario del módulo `src/wayland_dnd.rs`). Por eso `dnd::pointer`, `dnd::keys` y `dnd::let_go` leen `Outside` en lugar de egui.
- **Qué acción se aplica.** Con las teclas «por defecto» se le dice al compositor la acción preferida (`mode_for(carpeta, Keys::default())`: `Move` en el mismo disco, `Copy` en otro). Mientras se está encima solo cuenta una acción acordada de `Copy` o `Move` (`keys_of`); al soltar, `mode_of` da `Move` solo si se acordó `Move`, y `Copy` en cualquier otro caso. Una oferta de versión 1 o 2 no puede acordar nada: se trata como `Copy` (`agreed`).
- **Rechazo definitivo.** Si ya sin ninguna tecla la carpeta rechaza el arrastre externo, se rechaza con cualquier tecla: Ctrl y Shift son de la otra app (`dnd::over`, variable `refused`).
- **Solo un arrastre a la vez.** Un `Enter` nuevo destruye el `Hover` anterior.
- **Si el destino no lo toma** (suelta sobre algo que rechaza), `answer(took = false)` solo destruye la oferta: la app de origen lo ve como cancelado.
- **Fallos**: lista ilegible o de 4 MiB o más → «reading the dragged files failed: the list of files is too long» en stderr y se olvida el arrastre; una URI de otra máquina o de otro esquema se omite sin avisar (`file_path`).

## Entregar entradas a otra app (Wayland)

```mermaid
sequenceDiagram
    autonumber
    actor P as Persona
    participant L as Lista
    participant U as LumenApp (fotograma)
    participant H as Hilo lumen-wayland-dnd
    participant C as Compositor
    participant X as App receptora
    participant W as Hilo de escritura
    participant B as Portal de documentos
    P->>L: arrastra una fila, pulsando el boton izquierdo
    H->>H: Grab.press = serie de la pulsacion
    P->>L: lleva el puntero fuera de la ventana (o pulsa Alt)
    U->>U: carry_out: should_start(...)
    U->>C: begin: create_data_source, offer(OFFERED), start_drag(serie)
    U->>U: hand_off: borra la carga y deja ver la suelta al fotograma siguiente
    C->>X: enter, motion, drop sobre la app receptora
    X->>C: receive(tipo, fd)
    C->>H: wl_data_source Send(tipo, fd)
    H->>W: serve: hilo de escritura
    alt tipo del portal
        W->>B: StartTransfer y AddFiles (lotes de 16)
        B-->>W: clave de la transferencia
        W->>X: clave y NUL final
    else text/uri-list o texto
        W->>X: URI o rutas (write_within, 10 s)
    end
    C->>H: DndFinished o Cancelled
    H->>H: end_source: destruye la fuente
```

Detalles y rutas de fallo:

- **Por qué hace falta la serie.** El compositor solo empieza un arrastre para la serie de la pulsación que mantiene el agarre implícito, y winit no la entrega: el hilo guarda un `wl_pointer` propio en el asiento (comentario del módulo). Sin serie (`Grab.press` vacío) no se empieza.
- **Alt.** `goes_out` devuelve `true` con el puntero fuera **o** con Alt: el cambiador de Alt+Tab de GNOME se lleva el puntero y rompe el agarre, y un `start_drag` posterior se ignora; un arrastre que el compositor ya tiene sobrevive al cambio. Dentro de Lumen las carpetas siguen iluminándose y tomando la suelta (README del repositorio).
- **Orden de tipos** (`OFFERED`): `text/uri-list`, `application/vnd.portal.filetransfer`, `application/vnd.portal.files`, `text/plain;charset=utf-8`, `text/plain`. Los archivos van antes que el texto para que una app que acepte ambos pida los archivos (comentario de `OFFERED`; Nautilus pone el texto primero).
- **Portal.** Cada petición de un tipo del portal abre una transferencia propia (`Transfer::key`) y bloquea en el bus de sesión; por eso el payload se calcula en el hilo de escritura, no en la cola ni en los fotogramas. Los archivos se abren con `O_PATH` antes de empezar, de modo que un archivo desaparecido no deja transferencia a medias (`portal::open_files`). Se piden `writable = false` y `autostop = true`.
- **Fallo del portal**: se imprime «the document portal did not take the dragged files» una sola vez por arrastre y no se vuelve a intentar (`Transfer.failed`); si la conexión al bus se cayó (`CallError.bus_gone`), `BUS` se descarta y el siguiente arrastre abre otra.
- **Receptor lento**: `write_within` desiste a los 10 s (`WRITE_LIMIT`) con «sending the dragged files failed»; una tubería cerrada (`BrokenPipe`) no es error.
- **Nada se borra en Lumen**: la app receptora copia o mueve.
- **Todavía no enlazado**: `Begin::NotYet` → `request_repaint_after(TICK)`; sin superficie conocida o que no es `wl_surface` → `Begin::Never`, y no se vuelve a intentar con esta ventana (`out_failed`).

## Entregar entradas a otra app (Windows)

```mermaid
sequenceDiagram
    autonumber
    actor P as Persona
    participant U as LumenApp
    participant S as Windows (OLE)
    participant X as App receptora
    P->>U: lleva el arrastre fuera de la ventana (o Alt+Tab)
    U->>U: carry_out_with: hand_off y guarda el arrastre pendiente
    U->>P: muestra el fotograma sin la etiqueta de Lumen
    U->>U: fotograma siguiente: carry_out_with pregunta held()
    alt boton aun pulsado
        U->>S: SHDoDragDrop(data_object(rutas))
        S->>X: arrastre modal con la imagen y los datos de File Explorer
        X-->>S: efecto elegido (copiar, mover o enlazar)
        S-->>U: vuelve al soltar o con Escape
    else ya soltado
        U->>U: no arranca el arrastre del sistema
    end
```

Detalles:

- **Dos fotogramas.** `carry_out_with` termina el arrastre propio en un fotograma (se muestra sin la etiqueta) y arranca el del sistema en el siguiente, porque `SHDoDragDrop` es modal y no deja mostrar ningún fotograma mientras dura; ver [estados](states.md#arrastre-hacia-fuera-en-windows).
- **Datos que se ofrecen.** El objeto de datos que ofrece File Explorer para esas rutas (`SHCreateShellItemArrayFromIDLists` + `BHID_DataObject`): suelta de archivos para cargas en navegadores y editores, elementos del shell para Explorer, y su imagen de arrastre. Las rutas pueden estar en carpetas distintas (como en la vista Árbol). Cada ruta se convierte con `SHParseDisplayName`.
- **Quién decide copiar o mover** es la app receptora (Explorer mueve en el mismo disco, un navegador copia); Lumen ofrece los tres efectos.
- **Fallos**: si una ruta no se puede convertir o el objeto no se crea, se imprime «dragging files out failed» y no se reintenta. OLE se inicializa por llamada y se deshace al final (`OleInitialize`/`OleUninitialize`).
- **Sin foco**: una ventana que pierde el foco a mitad de arrastre (Alt+Tab) ya no recibe el puntero; egui lo deja donde estaba, dentro. Por eso se comprueba `!focused` además de `left_window` (`carry_out_with`).
