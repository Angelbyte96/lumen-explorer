---
title: Navegación — estados
owner: Angelbyte96
sources:
  - src/app.rs
  - src/app/**
  - src/fs/lister.rs
  - src/fs/watch.rs
  - src/ui/tree.rs
  - src/ui/view_size.rs
verified: db68506
status: current
---

# Estados

Ninguna entidad de la navegación tiene un campo `status` explícito: los estados salen de combinaciones de campos y de hilos. Se documentan los cuatro ciclos de vida que tienen transiciones propias. Los del Ctrl+E, el filtro, el índice del salto rápido y Buscar pestañas están en [Búsqueda — estados](../search/states.md).

## Listado de una pestaña

Una pestaña tiene a lo sumo un listado «vigente»: cada petición sube `Lister.latest_id` y solo el resultado con ese id se aplica (`Lister::poll`). El estado se lee con `Lister::is_pending(shown_id)`; la barra de estado lo muestra como «cargando» (`Status.loading`).

```mermaid
stateDiagram-v2
    [*] --> EnReposo
    EnReposo --> Pendiente: navigate_as (id nuevo)
    Pendiente --> Pendiente: otra peticion (el id mayor reemplaza)
    Pendiente --> EnReposo: listado correcto
    Pendiente --> EnReposo: listado con error
    EnReposo --> Pendiente: refresco por cambio en disco
    EnReposo --> Pendiente: select_tab (recarga al volver)
```

| De | A | Disparador | Guarda | Código |
|---|---|---|---|---|
| EnReposo | Pendiente | Enter, clic, miga, cuadro de ruta, Retroceso, Alt+Arriba, historial, F5, pestaña nueva | ninguna; se cancela el conteo (Alt+R) si la carpeta cambia | `LumenApp::navigate_as` |
| Pendiente | Pendiente | otra navegación antes de que llegue el resultado | el resultado anterior se descarta por id menor | `Lister::request`, `Lister::poll` |
| Pendiente | EnReposo | llega el resultado correcto | `listing.id == latest_id`; se aplica con `apply_listing_at` (navegación) o `apply_refresh` (`NavKind::Refresh`); `History::settle` registra el paso | `LumenApp::apply`, `View::apply_listing_at`, `View::apply_refresh` |
| Pendiente | EnReposo | llega un error | la carpeta anterior sigue en pantalla, `View.error` dice por qué; `History::settle` descarta del historial un destino que desapareció (`Back`/`Forward`); si era un refresco, se olvida la vigilancia (`Watcher::forget`) | `LumenApp::apply`, `History::settle` |
| EnReposo | Pendiente | `Watcher` avisa de un cambio y el temporizador vence | solo si no hay listado ni recorrido en curso (`reload_if_idle`) | `LumenApp::refresh_if_changed`, `reload_if_idle` |
| EnReposo | Pendiente | se vuelve a una pestaña | solo si no hay un listado en curso | `LumenApp::select_tab` |

### Efecto sobre el historial (`NavKind`)

| `NavKind` | Listado correcto (carpeta distinta) | Listado con error |
|---|---|---|
| `New` | la carpeta que se deja entra en `back`; `forward` se vacía | el historial no cambia |
| `Back` | se saca de `back` y la carpeta que se deja entra en `forward` | se descarta el último de `back` |
| `Forward` | se saca de `forward` y la carpeta que se deja entra en `back` | se descarta el último de `forward` |
| `Refresh` | no cambia | no cambia |

Si el destino es la misma carpeta que se deja (`from == to`), no se registra nada. Código: `src/app/tabs.rs:History::settle`.

## Carpeta desplegada (vista Árbol)

Cada carpeta desplegada es una entrada de `Tree.open` con su `Kids`. La lectura corre en `Readers` (un hilo por carpeta; todos los resultados cuentan, el filtro por id es por carpeta).

```mermaid
stateDiagram-v2
    [*] --> Cargando: unfold (wanted)
    Cargando --> Leida: set Ok (id al dia)
    Cargando --> Ilegible: set Err
    Leida --> Leida: refresh y nueva lectura
    Ilegible --> Leida: refresh y lectura correcta
    Leida --> [*]: fold o prune
    Cargando --> [*]: fold o prune
    Ilegible --> [*]: fold o prune
```

| De | A | Disparador | Guarda | Código |
|---|---|---|---|---|
| (nada) | Cargando | clic en el chevron, → en el Árbol | la carpeta es un directorio (`View::toggle_open`) | `Tree::unfold` |
| Cargando | Leída | termina la lectura | la carpeta sigue desplegada y `id >= newest` | `Tree::set`, `View::apply_kids` |
| Cargando | Ilegible | la lectura falla | ídem | `Tree::set` |
| Leída o Ilegible | Leída | la carpeta madre se lista otra vez (`apply_listing_at`, `apply_refresh`) marca `wanted`; vuelve a leerse y reemplaza | — | `Tree::refresh`, `LumenApp::read_kids` |
| cualquiera | (nada) | plegar con clic, ← o salir de la vista Árbol | al plegar se olvidan también las carpetas desplegadas dentro | `Tree::fold`, `View::fold_all` |
| cualquiera | (nada) | la carpeta ya no está entre las entradas visibles | recorre desde las entradas superiores | `Tree::prune` |

`View::apply_listing_at` vacía el árbol al entrar en otra carpeta y `View::set_flat` también (Ctrl+E pliega todo).

## Vigilancia de la carpeta abierta

`Watcher` guarda en `Scope` (compartido con el hilo de `notify`) si el último pedido de vigilancia se perdió (`lost`), se rechazó (`refused`) o quedó detenido (`stalled`). El hilo de vigilancia aplica solo la orden más reciente (`Order.generation`).

```mermaid
stateDiagram-v2
    [*] --> SinVigilar
    SinVigilar --> Vigilando: watch (carpeta valida)
    Vigilando --> Vigilando: watch (misma carpeta, mismo plan: no se reordena)
    Vigilando --> Vigilando: watch (otra carpeta o plan nuevo)
    Vigilando --> SinVigilar: forget (carpeta borrada o marcador)
    Vigilando --> Perdida: la carpeta ya no existe o sin permiso
    Perdida --> Vigilando: watch (se reintenta)
    Vigilando --> Rechazada: mas de 5000 carpetas o MaxFilesWatch
    Rechazada --> SinVigilar: take_refused
    Vigilando --> Detenida: MaxFilesWatch mientras corre un recorrido
    Detenida --> Vigilando: watch del recorrido terminado
    Detenida --> Rechazada: watch del recorrido rechazado
```

| De | A | Disparador | Guarda | Código |
|---|---|---|---|---|
| SinVigilar | Vigilando | listado correcto de una carpeta | no es un marcador (`This PC`, `Recycle Bin`) y `notify` arrancó | `Watcher::watch` |
| Vigilando | SinVigilar | `forget` (el refresco encontró la carpeta borrada) o `watch` de un marcador | — | `Watcher::forget`, `Watcher::watch` |
| Vigilando | Perdida | la carpeta pedida no se pudo vigilar (borrada, sin permiso) | `scope.generation == order.generation` | `watch.rs:run` (rama `else`) |
| Perdida | Vigilando | siguiente `watch` de la misma carpeta | `Watcher::watch` ve `lost` y borra `ordered` | `Watcher::watch` |
| Vigilando | Rechazada | más de `WATCH_LIMIT` (5000) carpetas aparte de la abierta, o el sistema agota las vigilancias | — | `Watcher::watch`, `watch.rs:run` |
| Rechazada | SinVigilar | la UI toma el aviso | `Watcher::take_refused` (una sola vez); `LumenApp::check_refused` muestra «Too many folders to watch: press F5 to refresh» y deja la vista sin recargas automáticas hasta F5 | `Watcher::take_refused`, `LumenApp::check_refused` |
| Vigilando | Detenida | las vigilancias se agotan mientras corre un recorrido de Ctrl+E (`keep`) | el recorrido todavía corre | `watch.rs:run` |

Qué se considera un cambio: abrir o leer no es cambio; cerrar tras escribir sí (`is_change`). Las novedades se acumulan en `Pending` y se entregan como `News::Folders` (hasta `NEWS_LIMIT` = 64 carpetas y `TOUCHED_LIMIT` = 10 000 entradas) o `News::All` (error del sistema, cambio en la propia carpeta vigilada, o demasiadas). Código: `src/fs/watch.rs:note`, `News`.

## Posición del control deslizante de vista

No es una máquina de estados con guardas complejas: es un valor 0–100 con un cuerpo de paradas. Las transiciones están en la tabla de [Datos](data.md) (`ViewSize::bigger`/`smaller`). El crecimiento de los iconos se anima hasta el nuevo tamaño en `ZOOM_TIME` (0,12 s; 0 si el tema desactiva las animaciones): `Zoom::drawn`, `zoom_time`. Código: `src/ui/view_size.rs`, `src/app.rs:zoom_time`.

## Hallazgos

- **Un marcador no se restaura al reabrir.** La pestaña de `This PC` o `Recycle Bin` se guarda como `tab = This PC` (la ruta del marcador, `places::this_pc`), pero `restore_tabs` solo acepta rutas que sean absolutas y carpetas (`path.is_absolute() && p.is_dir()`, `src/app/tabs.rs:restore_tabs`). Un marcador es una ruta relativa, así que cae en la carpeta personal. > Inferred: no es intencional; el código tiene pruebas para carpetas desaparecidas (`restored_tabs_fall_back_to_the_nearest_folder_left_then_home`) pero ninguna para marcadores. Pendiente de confirmar por Angelbyte96.
- **Comentario de documentación fuera de lugar.** El comentario «Flattened, opens the folder row `row` is in, with that row selected.» está sobre `ends_open_folder_click` (`src/app.rs`, justo antes de `fn ends_open_folder_click`), y no sobre `open_folder_of`, que es la función que describe. Es solo un comentario: el comportamiento es correcto.
- **El historial no tiene tope** (ver [Datos](data.md)). Podría ser intencional.
