---
title: Arrastrar y soltar — estados
owner: Angelbyte96
sources:
  - src/ui/dnd.rs
  - src/drag.rs
  - src/wayland_dnd.rs
  - src/windows_drag.rs
  - src/portal.rs
  - src/app.rs
  - src/app/**
verified: db68506
status: current
---

# Estados

Ninguna entidad tiene un campo `status` explícito: los estados salen de qué valores temporales hay en `egui::Context::data` y de qué `Option` está lleno en las estructuras de Wayland. Cada diagrama dice cuáles son. Se documentan cinco ciclos de vida.

## Arrastre dentro de Lumen

> Inferred: «Sin arrastre», «Llevando», «Sobre una carpeta» y «Entregado» no son un enum; salen de si `egui::DragAndDrop::payload::<Drag>` existe, de si hay un `Aim` este fotograma y de si el traspaso a otra app ya ocurrió.

```mermaid
stateDiagram-v2
    [*] --> SinArrastre
    SinArrastre --> Llevando: arranca con el boton primario sobre una fila
    Llevando --> SobreCarpeta: puntero sobre una carpeta que acepta
    SobreCarpeta --> Llevando: puntero sale de la carpeta o la rechaza
    Llevando --> Llevando: puntero sobre algo que no acepta
    SobreCarpeta --> SinArrastre: se suelta el boton, el destino toma la suelta
    Llevando --> SinArrastre: se suelta sin destino
    Llevando --> SinArrastre: Escape
    Llevando --> Entregado: el puntero pasa el borde (Wayland, Windows)
    Entregado --> SinArrastre: la carga se descarta y el fotograma siguiente ve la suelta
```

| De | A | Disparador | Guarda | Código |
|---|---|---|---|---|
| SinArrastre | Llevando | `drag_started_by(Primary)` en la fila, tarjeta o celda | solo con el botón primario; lleva la selección si la fila está resaltada, si no la entrada sola | `dnd::start`, `dnd::carry` |
| Llevando | SobreCarpeta | el puntero entra en el rectángulo de una carpeta dentro del recorte visible | la carpeta no está en la papelera (`in_trash`) y `Drag::mode_for` da `Some` con las teclas actuales; si el arrastre es externo, tampoco la rechaza con ninguna tecla (`refused`) | `dnd::over` |
| SobreCarpeta | Llevando | el puntero sale, o las teclas cambian a una combinación que se rechaza | — | `dnd::over` (se recalcula cada fotograma) |
| SobreCarpeta | SinArrastre | `primary_released` (o `released` si es externo) | `dnd::aim` guarda un `Dropped` solo si `let_go`; `LumenApp::ui` lo toma con `take_drop` y llama a `run_drop`, que vuelve a pedir `mode_for` | `dnd::aim`, `dnd::take_drop`, `LumenApp::run_drop` |
| Llevando | SinArrastre | se suelta sin carpeta que acepte | no se crea `Dropped` | egui (`DragAndDrop`), comentario de `src/ui/dnd.rs` |
| Llevando | SinArrastre | Escape | egui descarta la carga (dice el comentario del módulo) | egui |
| Llevando | Entregado | puntero fuera de la ventana, o ventana sin foco, o Alt (Wayland) | ver los dos ciclos de «Arrastre hacia fuera» | `wayland_dnd::Receiver::carry_out`, `windows_drag::carry_out` |
| Entregado | SinArrastre | siguiente fotograma | `dnd::hand_off` borró la carga y `end_hand_off` inyecta soltar y `PointerGone` en `raw_input_hook` | `dnd::hand_off`, `dnd::end_hand_off`, `LumenApp::raw_input_hook` |

Reglas de rechazo de `Drag::mode_for` (`src/drag.rs`): una carpeta que es una de las entradas arrastradas o está debajo de una (comparación por componentes: `/x/sub2` no está debajo de `/x/sub`), y un **mover** hacia la carpeta donde ya están todas las entradas. Copiar en la misma carpeta se permite (duplica). Las pruebas de `src/drag.rs` fijan estos casos.

Esta tabla vale también para el arrastre **externo** (Wayland): `dnd::carried` devuelve el `Drag` de `Outside` en lugar de la carga de egui, y la posición, las teclas y la suelta salen del compositor (`dnd::pointer`, `dnd::keys`, `dnd::let_go`).

## Receptor de Wayland (`Setup`)

```mermaid
stateDiagram-v2
    [*] --> Waiting
    Waiting --> Running: primer fotograma con pantalla Wayland
    Waiting --> Off: pantalla que no es Wayland
    Waiting --> Off: el hilo no se pudo crear
    Waiting --> Waiting: aun no hay identificador de pantalla
    Running --> Off: stop (al cerrar la ventana)
    Off --> [*]
```

| De | A | Disparador | Guarda | Código |
|---|---|---|---|---|
| Waiting | Running | `Receiver::poll` con `RawDisplayHandle::Wayland` | `Worker::start` crea el hilo `lumen-wayland-dnd` | `Receiver::poll`, `Worker::start` |
| Waiting | Off | `poll` ve otra pantalla, o `Worker::start` falla (`eprintln!` «drag and drop from other apps is off») | — | `Receiver::poll`, `Worker::start` |
| Waiting | Waiting | `frame.display_handle()` da `Err` | se reintenta el fotograma siguiente | `Receiver::poll` |
| Running | Off | `LumenApp::on_exit` → `Receiver::stop` | activa `stop`, espera al hilo, destruye un arrastre hacia fuera que siga vivo y envía lo pendiente (`flush`) | `Receiver::stop` |

Dentro de `Running`, si el hilo no encuentra asiento o gestor de datos (`run`), imprime «the compositor has no seat or data device manager» y termina: el `Receiver` sigue en `Running` pero sin hilo que atienda. > Inferred: no hay transición a `Off` en ese caso; `Shared.wire` nunca se llena y `Shared::begin` devuelve `Begin::NotYet` siempre, de modo que el traspaso hacia fuera reintenta cada `TICK`.

## Arrastre desde otra app sobre la ventana (`Hover`)

`Shared.hover` guarda a lo sumo un `Hover`; que su `Track.paths` sea `None` o `Some` y que `Track.released` sea `true` marcan las fases.

```mermaid
stateDiagram-v2
    [*] --> SinArrastreExterno
    SinArrastreExterno --> LeyendoLista: Enter sobre la ventana con text/uri-list
    SinArrastreExterno --> SinArrastreExterno: Enter sobre decoracion o sin text/uri-list (oferta destruida)
    LeyendoLista --> ConLista: el hilo de lectura termina bien
    LeyendoLista --> SinArrastreExterno: lista ilegible o de 4 MiB o mas
    ConLista --> ConLista: Motion o cambio de accion
    LeyendoLista --> SinArrastreExterno: Leave
    ConLista --> SinArrastreExterno: Leave
    ConLista --> Soltado: Drop con una accion acordada
    LeyendoLista --> Soltado: Drop con una accion acordada
    ConLista --> SinArrastreExterno: Drop sin accion acordada
    Soltado --> SinArrastreExterno: el fotograma siguiente ve la suelta (answer)
```

| De | A | Disparador | Guarda | Código |
|---|---|---|---|---|
| SinArrastreExterno | LeyendoLista | `wl_data_device::Enter` | la superficie es la de la ventana (`is_main`) y la oferta anuncia `text/uri-list`; crea una tubería y un hilo `lumen-wayland-dnd-read`. Un `Enter` sin `Leave` previo destruye el `Hover` anterior | `State::entered`, `Dispatch<WlDataDevice>::event` |
| SinArrastreExterno | SinArrastreExterno | `Enter` sobre una decoración o sin `text/uri-list`; o no se pudo crear la tubería | la oferta se destruye | `State::entered` |
| LeyendoLista | ConLista | termina `read_list` | `Hover.id` igual al del arrastre actual; solo entonces se rellena `Track.paths` | `Shared::listed` |
| LeyendoLista | SinArrastreExterno | `read_list` falla o la lista alcanza `MAX_LIST` («the list of files is too long»); o no se pudo crear el hilo | se olvida el arrastre (`forget`) y se destruye la oferta | `read_list`, `Shared::listed`, `Shared::forget` |
| ConLista / LeyendoLista | SinArrastreExterno | `Leave` | si ya está soltado no se toca: la suelta la termina el fotograma | `State::left` |
| ConLista | ConLista | `Motion`, o `Action` (Ctrl o Shift en la otra app) | pide repintar | `State::moved`, `Dispatch<WlDataOffer>::event` |
| ConLista / LeyendoLista | Soltado | `wl_data_device::Drop` | la oferta tiene acción acordada (`OfferData::accepted`: oferta de versión menor que 3, o acción con `Copy` o `Move`) | `State::dropped` |
| ConLista | SinArrastreExterno | `Drop` sin acción acordada | se destruye la oferta: se cancela | `State::dropped` |
| Soltado | SinArrastreExterno | `Receiver::answer` con `releasing` | `end_drop`: si un destino tomó la suelta y la oferta es de versión 3 o más con acción acordada, `finish`; luego `destroy`. Si no, solo `destroy` (cancela) | `Receiver::answer`, `end_drop` |

Mientras hay `ConLista` sin soltar, `answer` cuenta al compositor el veredicto cuando cambia: aceptar `text/uri-list` con las acciones `Copy | Move` y la preferida (`Move` o `Copy`), o no aceptar ninguna (`answer_of`, `send_verdict`). No se manda una vez soltado: `set_actions` sobre una oferta soltada es un error de protocolo que cerraría la conexión (comentario en `Receiver::answer`).

La acción final, ya soltado: `mode_of` da `Move` solo si el compositor acordó `Move` (Shift en la otra app); en cualquier otro caso `Copy`, que deja los archivos de la otra app donde estaban (`keys_of`).

## Arrastre hacia fuera en Wayland (`Grab` y `Out`)

```mermaid
stateDiagram-v2
    [*] --> SinPulsacion
    SinPulsacion --> Pulsado: boton izquierdo sobre la ventana
    Pulsado --> SinPulsacion: se suelta el boton
    Pulsado --> Entregado: arrastre de Lumen sale del borde, o Alt
    Entregado --> Sirviendo: otra app pide un tipo (Send)
    Sirviendo --> Sirviendo: otra peticion
    Entregado --> Terminado: DndFinished o Cancelled
    Sirviendo --> Terminado: DndFinished o Cancelled
    Entregado --> Terminado: nuevo begin sustituye a uno sin terminar
    Entregado --> Terminado: stop
    Terminado --> [*]
```

| De | A | Disparador | Guarda | Código |
|---|---|---|---|---|
| SinPulsacion | Pulsado | `wl_pointer::Button` pulsado | botón `BTN_LEFT` y el puntero de Lumen está sobre la superficie de la ventana (`Grab.focus`); guarda la serie | `Grab::button`, `Dispatch<WlPointer>::event` |
| Pulsado | SinPulsacion | botón soltado, o la ventana pierde el puntero de asiento | `Grab::button` con `pressed = false`; el asiento sin puntero reinicia `Grab` | `Grab::button`, `Dispatch<WlSeat>::event` |
| Pulsado | Entregado | cada fotograma, después de dibujar la lista | hay un arrastre propio (`carried_inside`), sale (`goes_out`: puntero fuera de la ventana **o** Alt), hay serie y no hay un arrastre ya iniciado con esa serie (`should_start`); `Begin::Started`: se gasta la serie (`Grab::handed_off`) y se llama a `dnd::hand_off` | `Receiver::carry_out`, `should_start`, `Shared::begin` |
| Pulsado | Pulsado | `Begin::NotYet` (el hilo aún no enlazó `Wire`) | egui conserva el arrastre; se reintenta tras `TICK` | `Receiver::carry_out` |
| Pulsado | Pulsado | `Begin::Never(motivo)` | se imprime «dragging files out is off» y `Worker.out_failed` queda en `true`: no se vuelve a intentar con esta ventana | `Receiver::carry_out` |
| Entregado | Sirviendo | `wl_data_source::Send` | el tipo está en `OFFERED` y el arrastre `id` sigue vigente; escribe en un hilo `lumen-wayland-dnd-write` | `Shared::serve`, `payload_for`, `write_within` |
| Entregado / Sirviendo | Terminado | `DndFinished` o `Cancelled` | solo si `Out.id` coincide | `Shared::end_source` |
| Entregado | Terminado | un nuevo `begin` | «a drag that never finished is over»: destruye la fuente anterior | `Shared::begin` |
| Entregado | Terminado | `Receiver::stop` | la fuente se destruye con la ventana | `Receiver::stop` |

Lumen no borra nada en este ciclo: la otra app copia o mueve (comentario del módulo `src/wayland_dnd.rs`). Si el portal no acepta una transferencia, `Transfer.failed` queda en `true` y no se pregunta de nuevo en ese arrastre (`Transfer::key`); el receptor, para ese tipo, recibe un descriptor cerrado.

## Arrastre hacia fuera en Windows

```mermaid
stateDiagram-v2
    [*] --> Interno
    Interno --> Pendiente: puntero fuera o ventana sin foco
    Pendiente --> Sistema: fotograma siguiente, boton aun pulsado
    Pendiente --> Terminado: fotograma siguiente, boton ya soltado
    Sistema --> Terminado: la app receptora suelta, o Escape
    Terminado --> [*]
```

| De | A | Disparador | Guarda | Código |
|---|---|---|---|---|
| Interno | Pendiente | `carry_out_with` ve un arrastre interno con el puntero fuera (`left_window`) o sin foco (`!focused`, p. ej. Alt+Tab) | llama a `dnd::hand_off` (la etiqueta de Lumen deja de dibujarse) y guarda el `Drag` en la memoria temporal de egui (`lumen_windows_drag_pending`); ese fotograma se muestra sin la etiqueta | `carry_out_with` |
| Pendiente | Sistema | el fotograma siguiente (`hand_off` lo pide) | `held()` (el botón físico primario sigue pulsado según `GetAsyncKeyState`, que tiene en cuenta los botones intercambiados) → `drag_out` → `SHDoDragDrop` con `DROPEFFECT_COPY`, `DROPEFFECT_MOVE` y `DROPEFFECT_LINK`, modal hasta soltar o Escape | `carry_out_with`, `button_held`, `drag_out` |
| Pendiente | Terminado | igual | `held()` es falso (se soltó donde Lumen no lo vio): no se arranca, porque soltaría de golpe sobre lo que esté bajo el puntero | `carry_out_with` |

Un fallo de `drag_out` se imprime («dragging files out failed») y no se repite: el arrastre propio ya terminó.

Por qué un fotograma de espera: `SHDoDragDrop` es modal y ningún fotograma de Lumen se muestra hasta que termina. Antes arrancaba en el mismo fotograma que terminaba el arrastre propio, así que ese fotograma sin etiqueta nunca se mostraba y la etiqueta «1 item» quedaba congelada en la ventana durante todo el arrastre del sistema (fase 15, T26; PR #69).

## Hallazgos

- **Los archivos soltados desde otra app no se leen fuera de Wayland.** `LumenApp` documenta el campo `wayland_dnd` con «the other platforms deliver them through winit», y el [modelo de amenazas](../../security/threat-model.md) dice que en las demás plataformas llegan «eventos de soltar de winit». winit sí los entrega a egui (`vendor/egui-winit/src/lib.rs`, `WindowEvent::DroppedFile` → `dropped_files`), pero ningún código de `src/` lee `dropped_files` ni `hovered_files`. El `README.md` solo promete la suelta externa en Wayland («Drop files from another app (Wayland)»), así que el comportamiento coincide con lo prometido y lo que está fuera de lugar es el comentario. Pendiente de confirmar por Angelbyte96.
- **En X11 no hay arrastre hacia fuera ni hacia dentro.** `carried_inside`, `hand_off` y `left_window` se compilan para `linux` y `windows`, pero el único consumidor en Linux es `Receiver`, que se queda en `Setup::Off` si la pantalla no es Wayland. El `README.md` solo promete el arrastre hacia fuera en Wayland y Windows. > Inferred: es una limitación conocida, no un fallo.
- **El mensaje «Nothing can be dropped into the trash» solo se alcanza saltándose los destinos.** `dnd::over` ya no ilumina ni toma carpetas de la papelera (`in_trash`), así que `LumenApp::drop_into` rechaza otra vez por seguridad (la mueve a mano no tendría registro para restaurarse, dice el comentario). Las pruebas de `src/app.rs` llaman a `run_drop` directamente para cubrirlo. > Inferred: defensa en profundidad, no un camino de usuario.
- **Receptor sin hilo útil queda en `Running`.** Ver la nota bajo «Receptor de Wayland»: si el compositor no ofrece asiento o gestor de datos, no hay transición a `Off`.
