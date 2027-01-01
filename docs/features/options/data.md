---
title: Opciones — modelo de datos
owner: Angelbyte96
sources:
  - src/config.rs
  - src/appearance.rs
  - src/behavior.rs
  - src/fonts.rs
  - src/ui/theme.rs
  - src/ui/user_themes.rs
  - src/ui/options.rs
  - src/ui/backdrop.rs
  - src/power.rs
  - src/i18n/mod.rs
verified: db68506
status: current
---

# Modelo de datos

Lumen no tiene base de datos: los ajustes son la estructura `Config` en memoria y un archivo de texto `key = value` (ubicación y formato general en [Configuración](../../operations/config.md)). El diagrama resume cómo se relacionan los grupos de la estructura; no es un esquema de tablas.

```mermaid
erDiagram
    CONFIG ||--|| SCHEMES : schemes
    CONFIG ||--|| BEHAVIOR : behavior
    CONFIG ||--|| APPEARANCE : appearance
    CONFIG ||--o{ OTROS_AJUSTES : "sort view columns bookmarks tabs"
    SCHEMES }o--|| SCHEME : "scheme light dark"
    BEHAVIOR ||--|| STARTUP : startup
    BEHAVIOR ||--|| NEWTAB : new_tab
    BEHAVIOR ||--|| CHARKEY : char_key
    BEHAVIOR ||--|| LANGUAGE : language
    APPEARANCE ||--|| FONTS : fonts
    APPEARANCE ||--|| INSPECTORLAYOUT : inspector_layout
    APPEARANCE ||--o{ CUSTOM_FAMILY : "custom_fonts custom_inspector_fonts"
    SCHEMES {
        Scheme scheme
        bool follow_system
        Scheme light
        Scheme dark
    }
    BEHAVIOR {
        bool overscroll
        bool reverse_scroll
        bool show_extensions
        bool show_system
        bool compact_paths
        bool path_breadcrumbs
    }
    APPEARANCE {
        u8 font_size
        u8 spacing
        bool round_corners
        bool animations
        bool animated_backdrop
        BackdropMotion backdrop_motion
        bool tooltips
        u8 inspector_font_size
    }
    FONTS {
        Option_String ui
        Option_String inspector
    }
    STARTUP {
        enum kind "LastSession Home Folder"
        PathBuf folder "solo en Folder"
    }
```

`OTROS_AJUSTES` agrupa los campos de `Config` que no edita la ventana Opciones (`sort`, `show_hidden`, `sidebar`, `preview`, `window`, `maximized`, `view`, `tabs`, `active_tab`, `columns`, `shown_columns`, `column_order`, `visited`, `folder_views`, `bookmarks`); sus claves se documentan en [Navegación](../navigation/data.md) y [Lugares](../places/data.md), salvo `window`, `maximized`, `sidebar` y `preview` (ver abajo).

## Diccionario de datos

«Escribe» es quién cambia el valor en tiempo de ejecución; todos los campos los guarda `Config::to_text`. Un campo de los grupos `schemes`, `behavior` y `appearance` **solo se escribe si difiere del valor por defecto** (`src/config.rs:Config::to_text`), así que un archivo recién creado no los trae.

### Esquemas de color (`Schemes`, `src/ui/theme.rs`)

| Fila de la ventana | Clave | Tipo | Por defecto | Valores válidos | Escribe |
|---|---|---|---|---|---|
| Color Scheme | `color_scheme` | `Scheme` | `Lumen` | `Sirius`, `Pollux`, `Eridanus`, `Lumen`, `Regulus`, `Altair`, `Dracula`, `Gentleman`, `Space`, `Aurora`; en el archivo se compara sin distinguir mayúsculas (`Scheme::named`). Otro nombre es un [tema de usuario](user-themes.md): se conserva aunque su archivo no esté, y entonces se ve como `Lumen` | `Options` (`Opt::choose`) |
| System Light / Dark Scheme | `system_scheme` | `bool` | `false` | `true` o `false` exactos (`parse_bool`) | `Options` (`Opt::flip`) |
| Light Color Scheme | `light_scheme` | `Scheme` | `Lumen` | como `color_scheme`; solo se usa con `system_scheme = true` | `Options` |
| Dark Color Scheme | `dark_scheme` | `Scheme` | `Lumen` | ídem | `Options` |

`Schemes::for_theme(theme)` elige el esquema: `scheme` si `follow_system` es falso; `light` o `dark` según el tema del sistema si es verdadero. El esquema `Lumen` no tiene paleta propia: usa los `Visuals` de egui del tema (`Scheme::palette` devuelve `None`); los otros nueve son paletas fijas, claras u oscuras (`Palette.dark`): `Sirius` y `Altair` son claros, el resto oscuros.

### Apariencia (`Appearance`, `src/appearance.rs`)

| Fila | Clave | Tipo | Por defecto | Rango o valores | Efecto | Escribe |
|---|---|---|---|---|---|---|
| Font | `font` | `Option<String>` | ninguna (fuente de egui) | un nombre de familia en una línea | familia que va primera en `FontFamily::Proportional` | `Options` (`set_family`) |
| Font Size | `font_size` | `u8` | 10 (`DEFAULT_FONT_SIZE`) | 6 a 16 (`FONT_SIZES`) | `zoom = font_size / 10` con `Context::set_zoom_factor` | `Options` (`set_number`) |
| Inspector Font | `inspector_font` | `Option<String>` | ninguna | idem | familia primera en `FontFamily::Monospace` | `Options` |
| Inspector Font Size | `inspector_font_size` | `u8` | 13 (`DEFAULT_INSPECTOR_FONT_SIZE`, el tamaño `Monospace` de egui) | 6 a 24 (`INSPECTOR_FONT_SIZES`) | puntos del texto del inspector | `Options` |
| Spacing | `spacing` | `u8` | 4 (`DEFAULT_SPACING`) | 0 a 10 (`SPACINGS`) | `item_spacing.y = spacing * 0.75` puntos (`GAP_PER_STEP`) | `Options` (control deslizante) |
| Animations | `animations` | `bool` | `true` | `true`/`false` | tiempo de animación de egui, desplazamiento suave y parpadeo del cursor | `Options` |
| Round Corners | `round_corners` | `bool` | `true` | `true`/`false` | con `false`, esquinas de ventana, menú y controles a cero | `Options` |
| Animated Backdrop (solo con un esquema con escena en uso) | `animated_backdrop` | `bool` | `false` | `true`/`false` | con `true` y un esquema con escena en pantalla (`Scheme::scene`; hoy todos los incluidos menos Lumen), escena animada detrás de paneles translúcidos (`src/ui/backdrop.rs:Backdrop::show`) | `Options` |
| Backdrop Motion (solo con Animated Backdrop activado) | `backdrop_motion` | `BackdropMotion` | `Smooth` | `fluid` (60 fps), `smooth` (20), `calm` (12), `still` (quieta) | ritmo de la escena; se mueve solo con la ventana enfocada, visible y `animations` activado, descansa tras 120 s sin entrada (`IDLE`), con batería baja a `calm` y en ahorro de energía queda quieta (`src/power.rs`, leído cada 20 s) | `Options` |
| Show Tooltips | `show_tooltips` | `bool` | `true` | `true`/`false` | con `false`, `tooltip_delay = 1.0e7` (`NO_TOOLTIPS`) | `Options` |
| Inspector Layout | `inspector_layout` | `InspectorLayout` | `Auto` | `auto`, `horizontal`, `vertical` (minúsculas, `from_key`) | lado del panel de vista previa | `Options` |
| (lista de Font) | `custom_font` (repetible) | `Vec<String>` | vacía | una familia por línea; sin repetidas (sin distinguir mayúsculas) | familias añadidas por la persona a la lista de Font | `Options` (`add_family`, `remove_family`) |
| (lista de Inspector Font) | `custom_inspector_font` (repetible) | `Vec<String>` | vacía | ídem | ídem para Inspector Font | `Options` |

Los números se leen con `parse_range`: un entero fuera de rango se recorta al extremo más cercano; un valor que no es entero deja el valor por defecto (`src/config.rs:parse_range`). `InspectorLayout::resolved(room)` decide el lado real de `Auto`: horizontal si el ancho es **estrictamente mayor** que el alto, vertical en otro caso.

### Comportamiento (`Behavior`, `src/behavior.rs`)

| Fila | Clave | Tipo | Por defecto | Valores válidos | Escribe |
|---|---|---|---|---|---|
| Language | `language` | `Language` | `system` | `system`, `english`, `spanish` (`Language::from_key`) | `Options`; se aplica al instante con `Language::apply` |
| Scroll Beyond Last Item | `overscroll` | `bool` | `false` | `true`/`false` | `Options` |
| Reverse Scroll Direction | `reverse_scroll` | `bool` | `false` | `true`/`false` | `Options` |
| Character Key Action | `character_key_action` | `CharKey` | `type_in_filter` | `trigger_hotkey`, `type_in_filter`, `select_typed_item` (`CharKey::from_key`) | `Options` |
| Load On Startup | `load_on_startup` | `Startup` | `last_session` (no se escribe) | `last_session`, `home`, `folder <ruta>` (`Startup::parse`) | `Options` |
| Check for updates on startup | `check_updates` | `bool` | `false` | `true`/`false` | `Options` |
| New Tab Show | `new_tab_show` | `NewTab` | `current` | `root`, `home`, `current` (`NewTab::from_key`) | `Options` |
| Show File Extension | `show_file_extension` | `bool` | `true` | `true`/`false` | `Options` y el menú ⋮ (`FolderMenuEvent::ToggleExtensions`) |
| Show System Files | `show_system_files` | `bool` | `false` | `true`/`false` | `Options` (solo Windows) y el menú ⋮ (`ToggleSystem`) |
| Display Compact Paths | `compact_paths` | `bool` | `true` | `true`/`false` | `Options` |
| Display Path Breadcrumbs | `path_breadcrumbs` | `bool` | `true` | `true`/`false` | `Options` |

Las palabras de `CharKey`, `NewTab`, `InspectorLayout` y `Language` se comparan **tal cual, en minúsculas**; una palabra desconocida deja el valor por defecto (`unwrap_or(config.…)` en `Config::parse`). `Startup::Folder(ruta)` nace de la lista de la fila, que ofrece la carpeta de la pestaña actual y la ya elegida si es otra (`Opt::choices`).

### Ajustes de ventana guardados con los de Opciones

| Clave | Tipo | Significado | Escribe |
|---|---|---|---|
| `window` | `Option<[f32; 2]>` | Tamaño interior en puntos, formato `1200x800`. Se lee solo si cada lado es al menos `MIN_WINDOW` (480×320) y como máximo 16384. Se guarda **sin el zoom** de Font Size, para que la ventana no crezca en cada arranque. | `LumenApp::end_frame` |
| `maximized` | `bool` | Si la ventana estaba maximizada (entonces `window` conserva el tamaño restaurado). | `LumenApp::end_frame` |
| `sidebar` | `bool` | Panel lateral visible (por defecto `true`). | `LumenApp` (Ctrl+B) |
| `preview` | `bool` | Panel de vista previa abierto (por defecto `false`). | `LumenApp` (Espacio) |

## Reglas del archivo

- **Tolerancia**: una línea sin `=`, una clave desconocida o un valor inválido se ignoran (el campo conserva su valor por defecto); una marca de orden de bytes UTF-8 al inicio se salta; bytes que no son UTF-8 solo estropean su propia línea (`Config::parse`, `Config::load`). Las líneas con clave desconocida se vuelven a escribir al guardar, con los valores que tengan en el disco en ese momento y los espacios normalizados (`Config::unknown`, `Config::merge`).
- **Claves repetibles** (`bookmark`, `tab`, `visited`, `folder_view`, `custom_font`, `custom_inspector_font`): cada línea suma; el resto, la última gana.
- **Cabecera**: la primera línea que escribe Lumen es el comentario `# Lumen settings, written by Lumen. Edit them while Lumen is closed.` (`Config::to_text`).
- **Una sola línea por valor**: los valores que son rutas o nombres de familia deben caber en una línea y no empezar ni acabar con espacios; los que no, no se escriben (`one_line`, `one_line_value`).
- **Combinación entre ventanas**: `Config::merge(disk, before, after)` copia sobre lo que hay en disco solo los campos que esta ventana cambió entre su última lectura (`before`) y ahora (`after`); las listas (`bookmarks`, familias añadidas) suman lo añadido y quitan lo quitado conservando lo que otra ventana añadió; `visited` se mezcla con `merge_visits`; `tabs` y `active_tab` se copian juntos.
- **Valores de las opciones y quién los lee**: `overscroll` y `show_extensions` los consume la lista (`LumenApp::ui`, `ui::file_list`); `reverse_scroll` invierte `smooth_scroll_delta` al comienzo de cada fotograma; `char_key` se lee en `LumenApp::handle_action`; `new_tab` en `new_tab_folder`; `show_system` en `sync_show_system`; `startup` solo en `LumenApp::start`; `compact_paths` y `path_breadcrumbs` al armar el `Nav` de la barra (`LumenApp::ui`: sin `home` las migas arrancan en la raíz; sin `trail` no hay rastro). El rastro de cada pestaña (`Tab::trail`) se actualiza al llegar cada listado correcto con `toolbar::trail_after` y no se guarda en la sesión.

## Preguntas abiertas

- ¿Se quiere un tope para la longitud de los nombres de familia o el número de familias añadidas? `custom_font` no tiene límite (`push_family`). TBD (owner: Angelbyte96).

## Véase también

[Opciones](README.md) · [Estados](states.md) · [Flujos](flows.md) · [Configuración](../../operations/config.md) · [Navegación — datos](../navigation/data.md) · [Lugares — datos](../places/data.md)
