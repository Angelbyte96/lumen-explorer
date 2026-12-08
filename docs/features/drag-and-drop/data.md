---
title: Arrastrar y soltar — modelo de datos
owner: Angelbyte96
sources:
  - src/drag.rs
  - src/ui/dnd.rs
  - src/wayland_dnd.rs
  - src/windows_drag.rs
  - src/portal.rs
verified: db68506
status: current
---

# Modelo de datos

Esta feature no guarda nada en disco ni en el archivo de ajustes: todo vive en memoria y dura lo que dura un arrastre. Lo que se arrastra entre fotogramas se guarda en `egui::Context::data` (valores temporales por `egui::Id`) y, en Linux, en estructuras compartidas con el hilo de Wayland. El diagrama resume cómo se relacionan; no es un esquema de tablas.

```mermaid
erDiagram
    DRAG ||--o{ PATH : lleva
    DRAG ||--o| AIM : "apunta a (un fotograma)"
    DRAG ||--o| DROPPED : "termina en"
    OUTSIDE ||--|| DRAG : "es uno externo de"
    OUTSIDE ||--|| KEYS : acuerda
    DROPPED ||--|| KEYS : "con las teclas de"
    HOVER ||--|| TRACK : sigue
    TRACK ||--o{ PATH : "lista leida"
    OUT ||--o{ PATH : ofrece
    OUT ||--|| TRANSFER : "abre en el portal"
    DRAG {
        Vec_PathBuf paths
    }
    KEYS {
        bool ctrl
        bool shift
    }
    AIM {
        PathBuf target
        Mode mode
        Mode preferred
    }
    DROPPED {
        Drag drag
        PathBuf target
        Keys keys
    }
    OUTSIDE {
        Drag drag
        Pos2 at
        Keys keys
        bool released
    }
    TRACK {
        f64_f64 at
        Option_Vec_PathBuf paths
        bool released
    }
    HOVER {
        u64 id
        u32 serial
        Option_Option_Mode answered
    }
    OUT {
        u64 id
        u32 serial
        Arc_Vec_PathBuf paths
    }
```

## Diccionario de datos

| Entidad.campo | Tipo | Significado | Valores válidos | Unidades | Quién lo escribe |
|---|---|---|---|---|---|
| `Drag.paths` | `Vec<PathBuf>` | Entradas arrastradas, en el orden en que la lista las muestra | no vacío para que `mode_for` dé algo (`self.paths.first()?`) | rutas | `dnd::carry` (arrastre interno), `wayland_dnd::outside_of` (externo) |
| `Keys.ctrl`, `Keys.shift` | `bool` | Teclas que actúan sobre el arrastre: Ctrl copia, Shift mueve, Ctrl gana si ambas | `false`/`true`; por defecto ambas `false` | — | `dnd::keys` (del teclado de egui) o `wayland_dnd::keys_of` (acción acordada con la otra app) |
| `Aim.target` | `PathBuf` | Carpeta a la que iría la suelta en este fotograma | carpeta que acepta el arrastre | ruta | `dnd::aim`, llamada por `dnd::over` |
| `Aim.mode` | `Mode` | Lo que haría la suelta con las teclas actuales | `Copy`, `Move` | — | `dnd::aim` |
| `Aim.preferred` | `Mode` | Lo que haría con ninguna tecla (se le dice a la otra app como preferencia) | `Copy`, `Move` | — | `dnd::over` (`mode_for(folder, Keys::default())`) |
| `Dropped.{drag, target, keys}` | `Dropped` | Una suelta que un destino aceptó este fotograma | — | — | `dnd::aim` (solo si `let_go`); la consume `dnd::take_drop` |
| `Outside.drag` | `Drag` | Archivos arrastrados desde otra app sobre la ventana | — | — | `Receiver::poll` → `dnd::set_outside` |
| `Outside.at` | `egui::Pos2` | Posición del arrastre externo | dentro o fuera de la ventana | puntos de egui | `wayland_dnd::to_points` |
| `Outside.keys` | `Keys` | La acción acordada con la otra app expresada como teclas | ver `keys_of` | — | `wayland_dnd::keys_of` |
| `Outside.released` | `bool` | Se soltó sobre la ventana en este fotograma | — | — | `Track.released`, puesto por `State::dropped` |
| `HandedOff.{at, modifiers}` | `HandedOff` | Dónde estaba el puntero y los modificadores cuando el arrastre pasó al compositor o a Windows | — | puntos de egui | `dnd::hand_off`; la consume `dnd::end_hand_off` |
| `Track.at` | `(f64, f64)` | Posición local a la superficie, píxeles lógicos, como la manda el compositor | — | píxeles lógicos | `State::entered`, `State::moved` |
| `Track.paths` | `Option<Vec<PathBuf>>` | Archivos del arrastre externo; `None` hasta leer la lista | — | — | `Shared::listed` |
| `Hover.id` | `u64` | Distingue un arrastre externo del anterior ante el hilo que lee la lista | creciente desde 1 | — | `State::entered` (`last += 1`) |
| `Hover.serial` | `u32` | Serie del evento `enter`, necesaria para `accept` | — | — | `State::entered` |
| `Hover.answered` | `Option<Option<Mode>>` | Último veredicto contado al compositor (`None` aún no contado) | `None`, `Some(None)`, `Some(Some(Mode))` | — | `Receiver::answer` |
| `Grab.focus` | `bool` | El puntero propio de Lumen está sobre la superficie de la ventana (no sus decoraciones) | — | — | `Grab::entered`, `Grab::left` |
| `Grab.press` | `Option<u32>` | Serie de la pulsación del botón izquierdo sobre la ventana, mientras se mantiene | — | serie Wayland | `Grab::button`; se gasta en `Grab::handed_off` |
| `Out.id` | `u64` | Identifica un arrastre hacia fuera | creciente desde 1 | — | `Shared::begin` (`last_out`) |
| `Out.serial` | `u32` | La pulsación que lo inició | — | — | `Shared::begin` |
| `Out.paths` | `Arc<Vec<PathBuf>>` | Lo que se ofrece | — | — | `Shared::begin` |
| `Out.transfer` | `Arc<Transfer>` | Transferencias del portal de este arrastre, una por petición del receptor | — | — | `Shared::begin` (`Transfer::new`) |
| `Transfer.failed` | `AtomicBool` | El portal falló una vez: no se pregunta más en este arrastre | — | — | `Transfer::key` |

Claves temporales de egui que usa `ui::dnd`: `lumen_drag_outside`, `lumen_drag_handed_off`, `lumen_drag_aim`, `lumen_dropped`, `lumen_drag_trash` y el área `lumen_drag_label` (`src/ui/dnd.rs`).

## Formatos que se ofrecen al soltar fuera (Wayland)

`OFFERED` (`src/wayland_dnd.rs`) enumera, en orden de preferencia, los tipos MIME que ofrece un `wl_data_source`. Lo que se escribe para cada uno (`payload_for`):

| Tipo MIME | Contenido | Función |
|---|---|---|
| `text/uri-list` | Una URI `file://` por línea, terminada en `\r\n`; todo byte que no sea letra, dígito o uno de `-._~/` se escapa como `%XX`. Las rutas no absolutas se omiten | `uri_list` |
| `application/vnd.portal.filetransfer` | La clave de una transferencia del portal de documentos más un NUL final | `portal::framed`, `Transfer::key` |
| `application/vnd.portal.files` | Igual que el anterior (nombre que GTK 4.6 dio por error y que Firefox pide primero) | `portal::FILES` |
| `text/plain;charset=utf-8` | Las rutas como texto, una por línea; un byte que no es UTF-8 pasa a U+FFFD | `utf8_list` |
| `text/plain` | Las rutas como texto, bytes crudos, una por línea | `path_list` |

Al **recibir**, solo se pide `text/uri-list` y solo cuentan las URI `file://` con anfitrión vacío o `localhost` (`file_path`); `unescape` decodifica `%XX`.

## Constantes y límites

| Constante | Valor | Dónde | Efecto |
|---|---|---|---|
| `MAX_LIST` | `4 << 20` (4 MiB) | `src/wayland_dnd.rs` | Máximo que se lee de una lista recibida; si se alcanza, se rechaza la lista entera |
| `TICK` | 50 ms | `src/wayland_dnd.rs` | Espera del hilo en el socket, y reintento de un traspaso que aún no puede (`Begin::NotYet`) |
| `WRITE_LIMIT` | 10 s | `src/wayland_dnd.rs` | Tope para escribir en la tubería de un receptor lento |
| `BTN_LEFT` | `0x110` | `src/wayland_dnd.rs` | Botón izquierdo en códigos de entrada de Linux |
| `CALL_LIMIT` | 10 s | `src/portal.rs` | Tope por llamada al portal y para añadir todos los archivos |
| `FDS_PER_CALL` | 16 | `src/portal.rs` | Descriptores por llamada `AddFiles`, como GTK, por el límite del bus |
| `BAND_STRIP` | 40,0 | `src/ui/file_list.rs` | Ancho de la franja del borde donde la lista empieza a desplazarse |
| `BAND_TOP_SPEED` | 800,0 puntos/s | `src/ui/file_list.rs` | Velocidad máxima de desplazamiento en el borde (`band_speed`) |

## Retención

Nada se conserva: la carga de egui se descarta al soltar el botón y con Escape (comentario de `src/ui/dnd.rs`), el arrastre externo termina con `Leave` o `Drop`, y el portal cierra la transferencia cuando se recuperan los archivos (`autostop = true`, `src/portal.rs:add_files`).
