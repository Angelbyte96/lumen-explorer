---
title: Temas de usuario
owner: Angelbyte96
sources:
  - src/ui/user_themes.rs
  - src/ui/theme.rs
  - src/ui/options.rs
  - src/app.rs
verified: 59b6e0b
status: current
---

# Temas de usuario

Un tema es un archivo de texto con tres colores. Lumen mezcla el resto, corrige lo que no se lee y muestra los cambios al guardar. No hace falta compilar nada ni reiniciar.

## Crear un tema

1. Abre Opciones (Ctrl+,) ▸ **Color Scheme** ▸ **Create a theme…**.
2. Lumen escribe `my-theme.txt` con los colores del esquema en uso, lo elige y abre la carpeta con el archivo seleccionado.
3. Ábrelo con tu editor, cambia los colores y guarda. La ventana cambia al momento.

También puedes copiar un archivo a la carpeta: aparece en la lista, después de los esquemas incluidos. **Open themes folder** la abre.

| Sistema | Carpeta |
|---|---|
| Linux | `~/.config/lumen/themes` |
| Windows | `%APPDATA%\lumen\themes` |

## El archivo

```text
name = Bosque
background = #101a14
text = #e6f0e8
accent = #68c38e

# Opcional: sin esta línea, Lumen mezcla el color.
link = #a5e3bf
```

Se leen los archivos `.txt` de la carpeta en UTF-8, de hasta 64 KiB. Los que empiezan por un punto se ignoran.

- Un color es `#rgb` o `#rrggbb`. Detrás puede haber palabras: `accent = #68c38e menta`.
- Las líneas que empiezan por `#` son comentarios.
- Si una clave se repite, vale la última.

| Clave | Dónde se ve | Sin ella |
|---|---|---|
| `background` (o `bg`) | Paneles y ventana | **Obligatoria** |
| `text` | Texto normal | **Obligatoria** |
| `accent` | Filas elegidas, botón principal | **Obligatoria** |
| `name` | Nombre en la lista | El nombre del archivo |
| `surface` | Menús y ventanas emergentes | Fondo con 5 % de texto |
| `field` | Dentro de los campos de texto | Fondo más oscuro; más claro en un tema claro |
| `button` | Botones en reposo | Fondo con hasta 14 % de acento |
| `frame` | Borde translúcido de botones y ventanas | El acento |
| `border` | Separadores | Fondo con 25 % de texto |
| `strong` | Títulos y texto resaltado | Texto más cerca del blanco; del negro en un tema claro |
| `on_accent` | Texto sobre el acento | El que mejor se lea |
| `link` | Enlaces y letras encontradas al buscar | Acento con 30 % de texto |
| `warning`, `error` | Avisos y errores | Ámbar y rojo |

El tema es claro u oscuro según el fondo. No lleva fondo animado.

## Colores corregidos

El fondo nunca cambia. Si otro color no se lee, Lumen lo aclara u oscurece y lo dice al final de la lista de esquemas, por ejemplo: «Bosque: accent was changed from #… to #… so it can be read». El archivo no se toca. Las reglas son las mismas que cumplen los esquemas incluidos ([La paleta](new-scheme.md#la-paleta)).

Lo más habitual:

- **Un acento muy claro en un tema oscuro** se oscurece, porque el texto blanco va encima.
- **Un texto casi ilegible** se mueve hasta que se lee, y algo más si ningún acento funciona con él.
- **Un fondo de tono medio** puede no admitir ningún texto cómodo. Lumen usa lo mejor que encuentra y avisa: aclara u oscurece el fondo.

## Si algo falla

Los avisos salen al final de la lista de esquemas.

| Caso | Qué hace Lumen |
|---|---|
| Falta un color obligatorio, o no es un color | No usa el archivo; si el tema ya estaba cargado, conserva sus últimos colores |
| Un color opcional no es un color | Usa el mezclado |
| Clave desconocida | La ignora |
| Una línea sin `=` | La ignora y dice su número |
| El nombre es de un esquema incluido o de otro archivo | No usa ese archivo |
| Borras el archivo del tema en uso | Muestra los colores de Lumen y recuerda la elección; si el archivo vuelve, el tema también |
| Cambias `name` del tema en uso | Es otro tema: elígelo otra vez |

## Cómo funciona

- `Scheme::User(ThemeId)` es un índice en un registro del hilo de la interfaz (`src/ui/user_themes.rs`). Los temas de usuario no están en `Scheme::ALL`.
- `parse` lee el archivo; `derive` mezcla los colores que faltan y los corrige. Las mezclas, el corte entre claro y oscuro y la corrección en pasos de 1 % vienen de Gentle Shell.
- `Scheme::named` acepta cualquier nombre, así que el ajuste no se pierde si el archivo no está.
- `LumenApp::reload_themes_if_changed` vigila la carpeta y la relee 200 ms después de un cambio. Abrir Opciones también la relee.
- Un archivo de la carpeta puede ser un enlace simbólico: también se vigila la carpeta donde está el original (`linked_folders`).
- Si borras la carpeta y la vuelves a crear en esos 200 ms, se sigue vigilando. Si tardas más, se vigila al abrir Opciones.

¿Quieres un esquema con escena animada, o que venga con Lumen? Eso va en el código: [Añadir un esquema de color](new-scheme.md).
