---
title: Opciones
owner: Angelbyte96
sources:
  - src/config.rs
  - src/appearance.rs
  - src/behavior.rs
  - src/fonts.rs
  - src/ui/options.rs
  - src/ui/theme.rs
  - src/ui/user_themes.rs
  - src/ui/shortcuts_page.rs
  - src/keymap.rs
  - src/ui/backdrop.rs
  - src/power.rs
  - src/ui/app_menu.rs
  - src/ui/folder_menu.rs
  - src/i18n/**
  - src/icon_theme.rs
  - src/input.rs
  - src/app.rs
  - src/app/**
  - src/main.rs
verified: db68506
status: current
---

# Opciones

Todo lo que la persona puede ajustar y que Lumen recuerda entre ejecuciones: la ventana Opciones (Ctrl+, o ☰ ▸ Options) con sus 24 filas posibles (idioma, esquemas de color, fondo animado y su movimiento, tipografías, escala, espaciado, esquinas, animaciones, ayudas emergentes, disposición del inspector, comportamiento del desplazamiento, de las teclas de carácter, del arranque y de las pestañas nuevas, extensiones y archivos de sistema), el menú de la aplicación (☰, F10) que la abre, el archivo de texto `config` donde se guarda todo y el catálogo de traducciones al español. El archivo guarda también ajustes que no se editan en esta ventana (orden, vista, columnas, marcadores, pestañas, ventana); su formato y su escritura viven aquí porque `Config` es la estructura única, y el significado de las claves que pertenecen a otras features se enlaza, no se repite.

Quién la usa: cualquier persona que use Lumen (Linux y Windows). Usos principales:

- Abrir la ventana (Ctrl+,, ☰ ▸ Options, o F10 y bajar a Options), buscar una fila escribiendo, cambiarla con Enter, clic o ←/→ y devolverla a su valor por defecto (icono ↺ o Ctrl+R).
- Elegir idioma (Sistema, English, Español), esquema de color (diez esquemas incluidos y los [temas de usuario](user-themes.md); uno por tema claro/oscuro del sistema si se activa «System Light / Dark Scheme»), fondo animado y translúcido con los esquemas que tienen escena («Animated Backdrop», apagado por defecto) y su ritmo («Backdrop Motion»), tipografía de la interfaz y del inspector, escala, espaciado, esquinas, animaciones y ayudas.
- Decidir qué se abre al arrancar (última sesión, carpeta personal o una carpeta), qué abre una pestaña nueva y qué hace una tecla de carácter sin modificadores.
- Cambiar las teclas de las acciones («Keyboard Shortcuts»), guardadas en su propio archivo `keymap`: [Atajos de teclado](shortcuts.md).
- Mostrar u ocultar las extensiones de archivo y, en Windows, los archivos de sistema (también desde el menú ⋮ de la barra de herramientas).

Lo que esta feature **no** documenta: las banderas, variables de entorno y la ubicación del archivo, en [Configuración](../../operations/config.md); qué hacen las claves de otras features (`bookmark`, `visited` en [Lugares](../places/README.md); `sort`, `view`, `columns`, `folder_view`, `tab` en [Navegación](../navigation/README.md)); el panel de vista previa que consume `inspector_font`, `inspector_font_size` e `inspector_layout` en [Vistas previas](../previews/README.md). Los iconos de la lista los resuelve el tema de iconos del escritorio (`src/icon_theme.rs`, usado desde `src/ui/file_icons.rs`); no es una opción de Lumen y no hay ninguna clave que lo cambie.

## Componentes (C4 nivel 3)

```mermaid
flowchart TB
    subgraph ui["Hilo de UI (eframe/egui, un solo ejecutable)"]
        app["LumenApp (app.rs)"]
        input["input::read_actions (Ctrl+coma, F10)"]
        appmenu["app_menu (menu de la aplicacion)"]
        foldermenu["folder_menu (menu de carpeta)"]
        options["Options (ventana)"]
        prefs["Prefs: Schemes, Appearance, Behavior"]
        theme["theme: Scheme y Schemes"]
        appearance["Appearance::apply"]
        i18n["i18n: tr y Language"]
        land["fonts::land"]
    end
    subgraph bg["Hilos de fondo"]
        scan["Catalogue: lista de familias instaladas"]
        build["install_in_background: construye las fuentes"]
    end
    config[("Archivo lumen/config")]
    fsys[("Fuentes del sistema")]

    input --> app
    appmenu --> app
    foldermenu --> app
    app --> options
    options --> prefs
    prefs --> theme
    prefs --> appearance
    prefs --> i18n
    options --> scan --> fsys
    app --> build --> fsys
    build --> land
    app --> config
    config --> app
```

| Componente | Responsabilidad | Código |
|---|---|---|
| `Config` | Estructura única de todos los ajustes guardados: `parse` (texto a ajustes, tolerante), `to_text` (escribe solo lo que difiere del valor por defecto en los grupos de opciones), `load`, `merge` (aplica sobre lo que hay en disco solo los cambios de esta ventana) y `save` (archivo temporal y renombrado). | `src/config.rs:Config`, `Config::parse`, `to_text`, `merge`, `save` |
| `Location`, `open`, `Settings` | Dónde está el archivo (`%APPDATA%\lumen\config` en Windows; `$XDG_CONFIG_HOME` o `~/.config` en el resto), la migración única desde la ubicación de Lumen 0.1 y el arranque sin guardar cuando el archivo existe pero no se puede leer. | `src/config.rs:location`, `Location::resolve`, `open`, `Settings` |
| `Options` | La ventana modal: búsqueda, filas, listas de elecciones, lista de fuentes, teclas propias (↑/↓, Enter, ←/→, Esc, Ctrl+R). Edita una copia (`Prefs`) y devuelve los cambios. | `src/ui/options.rs:Options`, `Options::show`, `Options::frame` |
| `Opt` | Una fila: etiqueta, descripción, alias de búsqueda (en inglés y español), tipo de control (interruptor, número, lista), valor por defecto. | `src/ui/options.rs:Opt`, `Opt::label`, `aliases`, `about`, `restore` |
| `Prefs` | Copia de trabajo con los tres grupos que edita la ventana. | `src/ui/options.rs:Prefs` |
| `Schemes`, `Scheme`, `Palette` | Los diez esquemas de color (Lumen sigue al sistema; los demás son paletas fijas), el modo «un esquema por tema del sistema» y la aplicación de los `Visuals` de egui. | `src/ui/theme.rs:Scheme`, `Schemes`, `Palette`, `Schemes::apply` |
| `user_themes` | Los temas que escribe la persona (`themes/*.txt` junto a `config`): lectura, colores mezclados, corrección de contraste, avisos y archivo de partida. `LumenApp` vigila la carpeta. Detalle: [Temas de usuario](user-themes.md). | `src/ui/user_themes.rs:reload`, `derive`, `create`, `notes`; `src/app.rs:LumenApp::reload_themes_if_changed` |
| `Backdrop`, `Scene`, `Watch` | El fondo animado de los esquemas que tienen escena (`Scheme::scene`): la escena y el velo como una sola malla de egui, su reloj (avanza con la ventana enfocada, visible, en uso y con Animations activada, al ritmo de `BackdropMotion`) y los marcos translúcidos de los paneles. `Watch` lee la batería fuera del hilo de la interfaz. Para añadir un esquema o una escena: [guía](new-scheme.md). | `src/ui/backdrop.rs:Backdrop::show`, `Scene`, `panel_frame`; `src/ui/scenes.rs`; `src/power.rs:Watch` |
| `Appearance` | Escala (Font Size), espaciado, esquinas, animaciones, fondo animado, ayudas, familias elegidas, familias añadidas, tamaño y lado del inspector; `apply` los pone en el estilo de egui, después del esquema. | `src/appearance.rs:Appearance`, `Appearance::apply`, `InspectorLayout` |
| `Behavior` | Desplazamiento, tecla de carácter, arranque, pestaña nueva, idioma, extensiones y archivos de sistema. | `src/behavior.rs:Behavior`, `CharKey`, `Startup`, `NewTab` |
| `fonts` | Lista curada de familias, `Catalogue` (lectura única de las familias instaladas, en un hilo), `definitions` (pone la familia elegida primera y deja las de egui detrás) e `install_in_background` / `land` (construye en un hilo y aplica en el hilo de UI, una vez por fotograma). | `src/fonts.rs:Catalogue`, `definitions`, `install_in_background`, `land`, `curated` |
| `i18n` | `tr!` (texto en inglés en el código, traducido al español por catálogo), `Language` (opción) y `Lang` (idioma en uso, global al proceso). Un catálogo por área: `options`, `app`, `ui`, `system`. | `src/i18n/mod.rs:tr`, `translate`, `fill`, `Language`; `src/i18n/es/mod.rs:AREAS`, `get` |
| `app_menu` | El ☰ y el botón del panel lateral; filas Go To, Commands, Load Layout, Save Layout, Options, Lumen Setup y la versión. Cada fila salvo Commands emite su `AppMenuEvent` (`GoTo`, `LoadLayout`, `SaveLayout`, `Options`, `Setup`). | `src/ui/app_menu.rs:show`, `AppMenuEvent`, `groups` |
| `folder_menu` | El menú ⋮ de la carpeta; dos de sus filas (File Extensions, System Files) son el mismo ajuste que las filas de Opciones. | `src/ui/folder_menu.rs:groups`, `FolderMenuEvent::ToggleExtensions`, `ToggleSystem` |
| `LumenApp` (parte de ajustes) | Carga los ajustes al arrancar y los aplica en un orden fijo, guarda al final de cada fotograma (`end_frame`) y al cerrar (`on_exit`), reaplica fuentes e idioma al cambiar y usa `behavior` en teclas, desplazamiento y pestañas. | `src/app.rs:LumenApp::with_config`, `settings`, `save_settings`, `end_frame`, `on_exit`, `new_tab_shown`, `sync_show_system`, `rename_for_language` |

## Depende de / usado por

- Usa: `egui` (`Context::set_zoom_factor`, `set_visuals_of`, `all_styles_mut`, `set_fonts`), el crate `fontdb` (`Database::load_system_fonts`) para leer las fuentes del sistema (`src/fonts.rs`), el sistema de archivos para el archivo `config` y las variables `XDG_CONFIG_HOME`, `APPDATA`, `LANGUAGE`, `LC_ALL`, `LC_MESSAGES`, `LANG` (ver [Configuración](../../operations/config.md)).
- Usada por: [Navegación](../navigation/README.md) (guarda y restaura orden, vista, columnas y reglas por carpeta con la misma `Config`; `show_extensions`, `overscroll`, `show_system` los consume la lista), [Vistas previas](../previews/README.md) (`inspector_layout`, `inspector_font_size`, `inspector_font`), [Búsqueda](../search/README.md) (`char_key` decide si una letra va al filtro), [Lugares](../places/README.md) (`bookmark`, `visited` y el nombre de los marcadores según el idioma), [Setup](../setup/README.md) (comparte la carpeta del archivo `config`: `install` vive junto a él) y todas las features para sus textos (`tr!`).

## Plataformas

- La fila **Show System Files** solo se lista en Windows (`listed(..., windows)`, `src/ui/options.rs`), y la fila «System Files» del menú ⋮ también (`groups(state, windows)`, `src/ui/folder_menu.rs`). La clave `show_system_files` se lee y se escribe en cualquier plataforma (`Config::parse`), pero solo en Windows hay atributos de sistema que filtrar (`src/fs/entry.rs`, ver [Navegación](../navigation/README.md)).
- Las familias que la lista de fuentes ofrece primero cambian por plataforma (`UI_FAMILIES` con `cfg(windows)` y `cfg(not(windows))`, `src/fonts.rs`).
- La fila **Check for updates on startup** no se lista en Windows. Con ella activada, `LumenApp::check_at_start` pregunta una vez al arrancar, solo en la copia instalada o la del `.deb`, y avisa si hay una versión más nueva ([Lumen Setup](../setup/README.md)).
- **New Tab Show ▸ Root** es `/` en Linux y la vista This PC en Windows (`new_tab_folder`, `src/app/tabs.rs`).
- El idioma «Sistema» se lee de `GetUserDefaultUILanguage` en Windows y de `LANGUAGE`, `LC_ALL`, `LC_MESSAGES`, `LANG` (regla de gettext) en el resto (`system_tags`, `src/i18n/mod.rs`).

## Orden de aplicación (invariante)

El esquema fija las esquinas y el parpadeo del cursor; las opciones de apariencia los vuelven a fijar, así que **`Schemes::apply` va siempre antes que `Appearance::apply`**. Lo cumplen el arranque (`LumenApp::with_config`), la ventana (`Options::show`) y la recarga de temas (`LumenApp::reload_themes`), y lo recuerdan los comentarios de ambos. Código: `src/app.rs:LumenApp::with_config`, `src/ui/options.rs:Options::show`, `src/appearance.rs:Appearance::apply`.

## Preguntas abiertas

- ¿Qué rangos definitivos deben tener Font Size (6–16), Inspector Font Size (6–24) y Spacing (0–10)? `src/appearance.rs` los llama «Lumen's own» y dice que los de File Pilot «are not known yet». TBD (owner: Angelbyte96).
- ¿Se quiere dar aviso cuando una familia guardada ya no se puede cargar? `fonts::definitions` devuelve la lista `missing`, pero sus dos llamadores la descartan (`let (defs, _missing) = ...` en `install_in_background` y `install_with`), de modo que hoy cae a las fuentes de egui en silencio. TBD (owner: Angelbyte96).
- ¿Habrá más idiomas aparte de English y Español? `Language`/`Lang` solo tienen esos dos y el catálogo es un mapa inglés a español (`src/i18n/es`). TBD (owner: Angelbyte96).
- ¿Cuándo tendrá función la fila Commands del menú ☰? Hoy está atenuada y sin atajo (`event: None`, `src/ui/app_menu.rs:groups`). TBD (owner: Angelbyte96). Las filas Load Layout y Save Layout abren el cuadro de diseños (ver [Navegación](../navigation/flows.md#guardar-y-cargar-un-diseño)).
- ¿«Trigger Hotkey» debe existir ya, si no hay atajos de una sola tecla? Hoy la letra no hace nada (`Action::TypeChar(_) => {}` en `LumenApp::handle_action`). TBD (owner: Angelbyte96).

## Hallazgos

Ver [Estados](states.md) y [Flujos](flows.md) para los detalles; resumen:

- Una opción o ruta que no cabe en una línea (con salto de línea o con espacios al principio o al final) **se omite al guardar** sin aviso: `font`, `inspector_font`, `custom_font`, `custom_inspector_font`, `load_on_startup = folder …`, `bookmark`, `tab`, `visited` y `folder_view` pasan por `one_line` o `one_line_value` (`src/config.rs:Config::to_text`). En el siguiente arranque esa opción vuelve a su valor por defecto. Es un caso extremo, y el comentario de `to_text` lo cita solo para los marcadores.
- `merge_list` compara las familias añadidas **distinguiendo mayúsculas** (`contains`), mientras que añadirlas (`add_family`) y leerlas (`push_family`) lo hacen **sin distinguirlas**. Dos ventanas que añadan «Inter» e «inter» a la vez dejarían ambas líneas en el archivo; la lectura posterior se queda con la primera. No se pierde nada importante.
- Hay claves de apariencia y comportamiento que se leen en cualquier plataforma pero solo tienen efecto en una (`show_system_files`); es coherente, solo conviene saberlo al editar el archivo a mano.

## Véase también

[Datos](data.md) · [Temas de usuario](user-themes.md) · [Estados](states.md) · [Flujos](flows.md) · [Lugares](../places/README.md) · [Navegación](../navigation/README.md) · [Vistas previas](../previews/README.md) · [Configuración](../../operations/config.md) · [Modelo de amenazas](../../security/threat-model.md)
