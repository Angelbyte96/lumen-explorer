---
title: Atajos de teclado
owner: Angelbyte96
sources:
  - src/keymap.rs
  - src/input.rs
  - src/ui/shortcuts_page.rs
  - src/ui/options.rs
  - src/app.rs
verified: 13ea29f
status: current
---

# Atajos de teclado

Casi todos los atajos se pueden cambiar desde Opciones o en un archivo de texto. Los menús y las ayudas emergentes muestran la tecla en uso.

## Cambiarlos desde Opciones

Abre Opciones (Ctrl+,) ▸ **Keyboard Shortcuts**. La búsqueda encuentra una acción por su nombre, en español o en inglés, o por sus teclas.

| Quieres | Haz |
|---|---|
| Cambiar las teclas de una acción | Clic en su fila, o Enter, y pulsa las nuevas |
| Añadir otra combinación | **+** y pulsa las teclas |
| Dejarla sin teclas | **×** |
| Volver a las de fábrica | **↺**, o Ctrl+R en la fila elegida |
| Restablecer todas | **Restore every shortcut**, dos veces |

Escape cancela la grabación. Si otra acción ya usa esa combinación, Lumen lo dice y solo la cambia de dueña si pulsas Enter. **↺** recupera las teclas de fábrica sin preguntar, aunque las tenga otra acción.

## El archivo

| Sistema | Archivo |
|---|---|
| Linux | `~/.config/lumen/keymap` |
| Windows | `%APPDATA%\lumen\keymap` |

**Open the shortcuts file** lo crea, si no existe, con todas las acciones comentadas y abre su carpeta. Lumen lo vuelve a leer cuando su ventana recupera el foco: no hace falta reiniciar.

```text
# Dos combinaciones para la misma acción
new_tab = Ctrl+T Ctrl+J

# Sin teclas
toggle_hidden = none

rename = F4
```

- Una línea **sustituye** las teclas de fábrica de esa acción. Las acciones sin línea conservan las suyas.
- Las combinaciones se separan con espacios. Los modificadores son `Ctrl`, `Alt` y `Shift`, en cualquier orden.
- Solo es comentario la línea que **empieza** por `#`.
- El archivo está en UTF-8 y ocupa como mucho 64 KiB.
- Los cambios hechos en Opciones conservan los comentarios, el orden y las líneas que Lumen no entiende.

## Acciones

| Dónde funcionan | Acciones |
|---|---|
| En cualquier pantalla | `minimize`, `toggle_maximize` |
| También al escribir en un campo de texto | `focus_path`, `options`, `search_tabs` |
| Fuera de los campos de texto | `new_folder`, `toggle_hidden`, `toggle_subfolders`, `reload`, `toggle_bookmark`, `reopen_tab`, `new_tab`, `close_tab`, `toggle_side_panel`, `app_menu`, `previous_tab`, `next_tab`, `back`, `forward`, `up`, `calculate_size`, `zoom_in`, `fit_columns`, `filter`, `zoom_out`, `zoom_reset` |
| Con el teclado en la lista | `select_all`, `properties`, `delete_forever`, `menu`, `trash`, `rename`, `copy`, `copy_path`, `cut`, `paste` |

En un campo de texto, las combinaciones que sirven para editar (Ctrl+C, Supr, las flechas…) siguen siendo del campo.

## Lo que no se puede cambiar

- Las teclas para moverse y seleccionar: flechas, Inicio, Fin, RePág, AvPág, Intro, Tab, Retroceso y Espacio, solas o con Mayús. Con Ctrl o Alt sí se pueden asignar.
- Escape, Alt+F4 y las teclas de copiar y pegar del sistema.
- Una letra o un signo sin Ctrl ni Alt: escriben en el filtro.
- Las teclas propias de los diálogos y las cajas.

En Windows, Ctrl+Insert llega a Lumen como Ctrl+C, y Ctrl+Mayús+Supr como cortar: asignarlas en el archivo no tiene efecto.

## Si algo falla

Los avisos salen al final de la página, con el número de línea, y el primero también en la ventana. El resto del archivo sigue valiendo.

| Caso | Qué hace Lumen |
|---|---|
| Acción desconocida, o línea sin `=` | Ignora la línea |
| Una combinación no se entiende o no se puede usar | Usa las demás de la línea; si no queda ninguna, las de fábrica |
| La acción aparece dos veces | Vale la última línea |
| Dos líneas piden la misma combinación | Se la queda la última |
| Una línea toma una tecla de fábrica de otra acción | La otra la pierde |
| El archivo no se puede leer | Conserva los atajos en uso y Opciones no lo sobrescribe |

## Cómo funciona

- `Shortcut` es la lista de acciones; `Keymap`, las teclas de cada una; `Chord`, una combinación (`src/keymap.rs`). El que está en uso vive en el hilo de la interfaz.
- `Keymap::lookup` busca la combinación exacta. Si no existe, acepta un Mayús o Alt de más, para que Ctrl+Mayús+= acerque en un teclado de EE. UU. Una tecla de fábrica que quitaste nunca ejecuta la acción vecina.
- `input::take_shortcuts` convierte las pulsaciones en acciones. `egui-winit` envía Ctrl+C y Ctrl+X como eventos de copiar y cortar; `chord_of` los devuelve a su combinación.
- `keymap::hint` da el texto que imprimen los menús. No escribas a mano el atajo de una acción de la lista.
- `keymap::save` relee el archivo antes de escribir, así que no pisa lo que guardó otra ventana.

El porqué del formato está en el [ADR 0004](../../adr/0004-keymap-as-action-lines.md).
