---
title: Configuración
owner: Angelbyte96
sources:
  - src/main.rs
  - src/config.rs
  - src/crash.rs
  - src/layouts.rs
  - src/app.rs
  - src/app/**
  - src/apps.rs
  - src/open_here.rs
  - src/i18n/mod.rs
  - src/fs/mod.rs
  - src/places.rs
  - src/setup/**
  - packaging/windows/installer.iss
  - src/ui/file_icons.rs
  - scripts/install-desktop.sh
  - scripts/ui-sandbox.sh
verified: db68506
status: current
---

# Configuración

Lumen no usa servidor ni secretos. Se configura con tres cosas: banderas de línea de comandos, variables de entorno (casi todas estándar de XDG o de Windows) y un archivo de texto de ajustes. Ninguna es secreta; la única que contiene datos personales es el archivo de ajustes (ver [threat-model.md](../security/threat-model.md)).

## Banderas de línea de comandos

| Bandera | Efecto | Se lee en |
|---|---|---|
| `<carpeta>` | Abre esa carpeta sola, sin restaurar pestañas. Se resuelve contra el directorio actual | `src/app.rs:start`, `start_from` |
| `--restore` | Reabre las pestañas de la última ventana cerrada; es la bandera de la entrada de menú (`Exec=lumen --restore %f`) | `src/app.rs:RESTORE`, `assets/lumen.desktop` |
| `--select=NOMBRE` | Abre la carpeta indicada con esa entrada seleccionada; la usa el servicio FileManager1 | `src/app.rs:SELECT`, `selected_at_start` |
| `--setup` | Abre la pantalla de Lumen Setup; es lo que ejecuta el botón "Desinstalar" de Windows en una instalación del antiguo script (la del instalador ejecuta su `unins000.exe`) | `src/app.rs:wants_setup` |
| `--version` | Escribe `lumen <versión>` y sale. La actualización se lo pregunta al binario descargado antes de instalarlo: su salida no puede cambiar | `src/main.rs:VERSION_FLAG`, `src/setup/update.rs:starts` |
| `--updated` | La pone Lumen al reiniciarse tras actualizarse. Reabre todas las pestañas sea cual sea «Load On Startup», rehace la entrada de menú, los iconos y el registro `install` (en Windows, solo la versión anotada), y avisa de la versión | `src/app.rs:UPDATED`, `after_update` |
| `--file-manager1` (solo Linux) | Arranca sin ventana propia como servicio D-Bus `org.freedesktop.FileManager1`; sale tras 10 s sin llamadas | `src/main.rs:main`, `src/file_manager1.rs:FLAG`, `serve` |
| `--lumen-internal-draw-svg <ruta> <lado>` | Uso interno: dibuja un SVG y escribe los píxeles por stdout. No es para uso manual | `src/main.rs:main`, `src/fs/svg.rs:HELPER_FLAG`, `helper` |

Sin carpeta ni bandera, Lumen restaura la sesión en Windows y en Linux sin terminal; en Linux desde una terminal abre el directorio actual (`src/app.rs:start_from`).

## Variables de entorno

| Variable | Por defecto | Efecto | Obligatoria | Secreta | Se lee en |
|---|---|---|---|---|---|
| `LUMEN_LOG` | sin definir (apagado) | Cualquier valor distinto de `0` (incluida la cadena vacía) imprime en stderr cuánto tarda cada listado de carpeta | no | no | `src/main.rs:main` |
| `HOME` (luego `USERPROFILE`) | — | Carpeta personal; sin ella no hay ajustes guardados ni lugares | sí, en la práctica | no | `src/fs/mod.rs:home_dir` |
| `XDG_CONFIG_HOME` | `~/.config` | Base del archivo de ajustes (`lumen/config`), de `user-dirs.dirs` y de `mimeapps.list` | no | no | `src/main.rs:main`, `src/app.rs`, `src/apps.rs:Dirs::from_env`, `src/setup/linux.rs:Linux::from_env` |
| `XDG_DATA_HOME` | `~/.local/share` | Papelera (`Trash/files`), entrada de menú, iconos, servicio D-Bus, script de Nautilus, carpeta de instalación | no | no | `src/app.rs`, `src/places.rs:trash_dir`, `src/apps.rs`, `src/setup/linux.rs`, `scripts/install-desktop.sh` |
| `XDG_CONFIG_DIRS` | `/etc/xdg` | Carpetas adicionales de `mimeapps.list` ("Abrir con") | no | no | `src/apps.rs:Dirs::from_env` |
| `XDG_DATA_DIRS` | `/usr/local/share:/usr/share` | Carpetas de `mime/` y `applications/` ("Abrir con") | no | no | `src/apps.rs:Dirs::from_env` |
| `LANGUAGE`, `LC_ALL`, `LC_MESSAGES`, `LANG` | — | Idioma de la interfaz cuando la opción de idioma es "Sistema", y de los nombres de las apps en "Abrir con". Se aplica la regla de gettext | no | no | `src/i18n/mod.rs:system_tags`, `src/apps.rs:Dirs::from_env` |
| `TERMINAL` | — | Terminal que se prueba primero en "Abrir terminal aquí"; luego una lista fija | no | no | `src/apps.rs:terminals`, `open_terminal` |
| `XDG_CURRENT_DESKTOP` | vacío | Ayuda a elegir el tema de iconos del escritorio | no | no | `src/ui/file_icons.rs` (hilo `lumen-file-icons`) |
| `APPDATA` | — | Windows: carpeta de ajustes (`%APPDATA%\lumen\config`) y Menú Inicio | sí en Windows | no | `src/main.rs:main`, `src/setup/windows.rs:Windows::from_env` |
| `LOCALAPPDATA` | — | Windows: base de la carpeta de instalación del instalador (`%LOCALAPPDATA%\Programs\Lumen`) y ubicación de `wt.exe` | sí en Windows | no | `src/setup/windows.rs:Windows::from_env`, `src/open_here.rs:open_console` |
| `SystemRoot` | — | Windows: ubicación de `powershell.exe` para "Abrir consola" | no | no | `src/open_here.rs:open_console` |
| `SystemDrive` | `C:\` | Solo la leen pruebas de Windows (`#[cfg(windows)]`), no el programa; las pruebas de `src/ui/file_icons.rs` también leen `SystemRoot` | no | no | `src/places.rs` (pruebas), `src/recycle_bin.rs` (pruebas) |
| `LUMEN_BIN_DIR` | `~/.local/bin` | Solo `scripts/install-desktop.sh`: carpeta del binario; no puede contener `"`, `` ` ``, `$` ni `\` | no | no | `scripts/install-desktop.sh` |
| `LUMEN_GENTLE_SHELL` | la versión más reciente en `~/Applications`, o la del `PATH` | Solo `scripts/ui-sandbox.sh`: ruta del binario `gentle-shell-gpui`, que trae `gentle-screen` | no | no | `scripts/ui-sandbox.sh` |

Lumen también *escribe* `DESKTOP_STARTUP_ID` y `XDG_ACTIVATION_TOKEN` en el primer proceso hijo de cada llamada que lanza el servicio FileManager1, para que la ventana nueva reciba el foco (`src/file_manager1.rs:FileManager1::start`). `XDG_CONFIG_HOME` y `XDG_DATA_HOME` se aceptan vacíos como "sin definir"; `src/setup/linux.rs` y `src/open_here.rs` además descartan valores no absolutos, mientras `src/main.rs` y `src/app.rs` no.

## Archivo de ajustes

- **Ubicación**: `$XDG_CONFIG_HOME/lumen/config`, por defecto `~/.config/lumen/config`; en Windows `%APPDATA%\lumen\config` (`src/config.rs:default_path`, `location`). Una versión 0.1 dejaba el archivo en `%USERPROFILE%\.config\lumen\config`; se mueve a la ubicación nueva una vez, y si no se puede mover se sigue usando donde está (`src/config.rs:Location::resolve`).
- **Formato**: texto plano, una línea `clave = valor`; las claves desconocidas y las líneas rotas se ignoran, así que una edición mala nunca impide arrancar. Al guardar, las líneas con clave desconocida se conservan al final del archivo, en su orden, para no perder los ajustes de una versión más nueva al volver a una anterior (`Config::unknown`); los comentarios, las líneas rotas y los valores inválidos de claves conocidas no se conservan. Se tolera una marca de orden de bytes UTF-8 (`src/config.rs:Config::parse`).
- **Lectura**: si el archivo existe pero no se puede leer, Lumen arranca con los valores por defecto, no guarda nada esa sesión y muestra el error (`src/config.rs:open`). Un archivo ausente da los valores por defecto (`Config::load`).
- **Escritura**: por archivo temporal `config.<pid>.tmp` y renombrado, de modo que un fallo a medias deja el archivo anterior entero; si dos ventanas guardan, se fusionan los cambios de cada una sobre lo que haya en disco (`Config::save`, `Config::merge`).
- **Claves reconocidas** (`src/config.rs:Config::parse`): `sort`, `show_hidden`, `sidebar`, `preview`, `window`, `maximized`, `view`, `bookmark` (repetible), `tab` (repetible), `active_tab`, `columns`, `hidden_columns`, `column_order`, `check_updates` (`false` por defecto, [opciones](../features/options/data.md)), `visited` (repetible), `folder_view` (repetible), `color_scheme`, `system_scheme`, `light_scheme`, `dark_scheme`, `overscroll`, `reverse_scroll`, `character_key_action`, `load_on_startup`, `new_tab_show`, `language`, `show_file_extension`, `show_system_files`, `compact_paths`, `path_breadcrumbs`, `font_size`, `spacing`, `round_corners`, `animations`, `show_tooltips`, `font`, `inspector_font`, `custom_font` (repetible), `custom_inspector_font` (repetible), `inspector_font_size`, `inspector_layout`, `animated_backdrop`, `backdrop_motion`. El significado y los valores válidos de las opciones están en [features/options](../features/options/README.md); los de los lugares guardados (`bookmark`, `visited`), en [features/places](../features/places/README.md).
- **Archivo `layouts`**: junto al de ajustes (`<carpeta de ajustes>/layouts`), con los diseños guardados (formato en [Navegación, datos](../features/navigation/data.md#archivo-de-diseños)). Se escribe como `config` (temporal y renombrado) y cada cambio vuelve a leerlo antes, así que dos ventanas no se pisan los diseños; si no se puede leer o no es UTF-8, se muestra el error y no se escribe. Antes de reescribir un archivo que tenía algo que Lumen no conserva, lo copia a `layouts.bak` (`src/layouts.rs:load`, `save`, `delete`, `write`). Sin carpeta de ajustes no hay diseños.
- **Archivo `install`**: junto al de ajustes (`<carpeta de ajustes>/install`), con las líneas `dir=` y `version=`; lo escribe Setup (Linux) o el instalador (Windows) al instalar, y se borra al desinstalar. Los ajustes sobreviven a la desinstalación (`src/setup/mod.rs:Record`, `record_path`).
- **Carpeta `themes`**: junto al archivo de ajustes (`<carpeta de ajustes>/themes`), con los [temas de usuario](../features/options/user-themes.md), uno por archivo `.txt`. Lumen la crea al usar **Create a theme…** u **Open themes folder** en Opciones, no reescribe los archivos y la relee cuando cambia (`src/ui/user_themes.rs`). Sin carpeta de ajustes no hay temas de usuario.
- **Archivo `crash.log`**: junto al de ajustes (`<carpeta de ajustes>/crash.log`). Cada panic añade una entrada con la fecha (UTC), la versión, el hilo, el lugar del código y el mensaje, y después sigue su curso normal. Al pasar de 512 KiB se renombra a `crash.old.log`, en lugar del anterior. No lleva backtrace, porque el binario publicado no tiene nombres de función. No registra los fallos fuera de Rust (un controlador gráfico, una señal) ni los del proceso auxiliar que dibuja SVG (`src/crash.rs`). Sin carpeta de ajustes no hay registro.

## Sin banderas de funcionalidad

El repositorio no contiene feature flags ni archivos `.env`. Las únicas conmutaciones en tiempo de compilación son `cfg(windows)`, `cfg(target_os = "linux")` y `cfg(not(windows))`; `src/setup/mod.rs:BY_INSTALLER` vale `cfg!(windows)` (ver [ADR 0006](../adr/0006-windows-installs-with-inno-setup-installer.md)).

## Open questions

- Si `XDG_CONFIG_HOME` o `XDG_DATA_HOME` relativos deben aceptarse en todo el programa: hoy `src/main.rs` y `src/app.rs` los aceptan y `src/setup/linux.rs` los descarta: TBD (owner: Angelbyte96).
