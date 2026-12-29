---
title: 0004 - Los atajos se guardan en un archivo propio, una línea por acción
owner: Angelbyte96
sources:
  - src/keymap.rs
  - src/ui/shortcuts_page.rs
verified: 13ea29f
status: current
---

# 0004. Los atajos se guardan en un archivo propio, una línea por acción

- **Status:** accepted
- **Date:** 2026-12-29
- **Deciders:** Angelbyte96
- **Affects:** [atajos de teclado](../features/options/shortcuts.md), [opciones](../features/options/README.md)

## Context

Los atajos estaban fijos en `src/input.rs`. Tenían que poder cambiarse desde Opciones y a mano. La referencia fue gentle-shell-gpui (`1c2d234`), que usa `keymap.json`: JSON con comentarios, entradas de tecla a acción, contextos y `null` para anular una tecla.

`Config::save` reescribe entero el archivo `config` y pierde los comentarios, así que los atajos no caben ahí si se van a editar a mano.

## Decision

Un archivo `keymap` junto a `config`, con el formato de líneas que Lumen ya usa:

```text
new_tab = Ctrl+T Ctrl+J
toggle_hidden = none
```

Una línea sustituye las teclas de esa acción. No hay contextos: cada acción sabe dónde funciona, y una combinación ejecuta una sola acción. El archivo se relee cuando la ventana recupera el foco, porque sin foco no recibe teclas.

## Alternatives considered

| Option | Why not |
|---|---|
| JSON con comentarios, como gentle-shell-gpui | Mover un atajo pide dos entradas, y conservar los comentarios al guardar les cuesta unas 250 líneas. Lumen solo depende de un lector de JSON en Linux |
| TOML | Una dependencia nueva para una lista de pares |
| Claves dentro de `config` | Se perderían los comentarios y las líneas desconocidas al guardar |
| Vigilar la carpeta en lugar de releer al enfocar | Cada guardado de los ajustes despertaría la vigilancia, sin ventaja visible |

## Consequences

- **Good:** cambiar un atajo es cambiar una línea. Opciones reescribe solo esa línea. Un error afecta a su línea y no al archivo. No hay dependencias nuevas.
- **Bad:** la misma tecla no puede hacer cosas distintas según el panel. No hay secuencias de teclas. Las palabras del archivo (`new_tab`) son un contrato: cambiarlas rompe los archivos existentes.
- **Follow-ups:** ninguno.
