---
title: Lumen Setup — modelo de datos
owner: Angelbyte96
sources:
  - src/setup/mod.rs
  - src/setup/linux.rs
  - src/setup/windows.rs
  - src/ui/setup_view.rs
  - src/file_manager1.rs
  - packaging/windows/installer.iss
  - assets/lumen.desktop
verified: db68506
status: current
---

# Modelo de datos

Setup no tiene base de datos. Hay un único archivo propio (`install`, junto a los ajustes) y el resto de lo que «posee» son archivos y claves del sistema en la máquina de la persona, que escribe Setup en Linux y el instalador en Windows. Las estructuras en memoria son pequeñas; el diagrama resume cómo se relacionan.

```mermaid
erDiagram
    SETUP_SCREEN ||--|| ORIGIN : "lee de System"
    SETUP_SCREEN ||--|| SWITCHES_NOW : "lo que tiene la maquina"
    SETUP_SCREEN ||--|| SWITCHES_WANT : "lo que se muestra"
    SETUP_SCREEN ||--o| NOTE : "ultima nota"
    ORIGIN ||--o| RECORD : "Installed lo trae"
    RECORD ||--|| INSTALL_FILE : "se guarda en"
    SETUP_SCREEN {
        String dir
        bool asking_uninstall
        bool uninstalled
        bool by_installer
        bool has_uninstaller
        Update update
    }
    ORIGIN {
        enum variant
    }
    RECORD {
        PathBuf dir
        String version
    }
    SWITCHES_NOW {
        bool desktop_shortcut
        bool default
        bool right_click
        bool path
    }
    NOTE {
        enum Done_o_Failed
        String texto
    }
```

`SWITCHES_NOW` y `SWITCHES_WANT` son dos valores del mismo tipo `Switches`; se separan en el diagrama para mostrar que `SetupScreen.now` es lo que `System::read` encontró y `SetupScreen.want` es lo que muestran los interruptores. «Modify» solo se habilita si son distintos (`self.want != self.now`).

## Diccionario de datos

| Entidad.campo | Tipo | Significado | Valores válidos | Unidades | Quién lo escribe |
|---|---|---|---|---|---|
| `Switches.desktop_shortcut` | `bool` | Hay un acceso en el escritorio | `true`/`false` | — | UI (`want`); `System::read` (`now`) |
| `Switches.default` | `bool` | Las carpetas se abren en Lumen | `true`/`false` | — | ídem |
| `Switches.right_click` | `bool` | Existe «Open in Lumen» en el menú de clic derecho del gestor del sistema | `true`/`false` | — | ídem |
| `Switches.path` | `bool` | `lumen` se puede ejecutar desde una terminal | `true`/`false` | — | ídem |
| `Switches::INSTALL` | constante | Lo que Install propone: todo activo salvo el acceso en el escritorio | — | — | `src/setup/mod.rs` |
| `Origin::Package { exe }` | variante | Lumen viene del gestor de paquetes (el `.deb`, `/usr/bin/lumen`); Setup no instala ni desinstala | — | — | `origin()` cuando `packaged` es `true` |
| `Origin::Installed { record, running_it }` | variante | Lumen está instalado por Setup en `record.dir`; `running_it` es `true` si el Lumen en marcha es esa copia | — | — | `origin()` cuando el `Record` apunta a una carpeta que aún tiene el binario |
| `Origin::NotInstalled { default_dir }` | variante | No instalado: Setup ofrece instalar, por defecto en `default_dir` | Linux `~/.local/share/lumen` (o `$XDG_DATA_HOME/lumen`); en Windows la pantalla no la muestra (`BY_INSTALLER`) | ruta | `origin()` en cualquier otro caso |
| `Record.dir` | `PathBuf` | Carpeta donde está la copia instalada | no vacía para que `Record::parse` dé algo | ruta | `Record::save` (en `install`, Linux) o `WriteRecord` del instalador (Windows) |
| `Record.version` | `String` | Versión copiada ahí (`CARGO_PKG_VERSION`) | texto libre; vacío si falta la línea | versión | ídem |
| `SetupScreen.dir` | `String` | Carpeta de instalación tal como se escribe; solo editable en Linux cuando no está instalado | texto; Install se deshabilita si queda vacío | ruta | UI; `open` la rellena según el origen |
| `SetupScreen.asking_uninstall` | `bool` | Se está preguntando antes de desinstalar (el texto depende de la instalación, ver [Flujos](flows.md#desinstalar)) | — | — | `SetupEvent::AskUninstall`/`CancelUninstall`/`Uninstall` |
| `SetupScreen.uninstalled` | `bool` | Se desinstaló la copia en marcha: solo queda «Close Lumen» | — | — | `handle(Uninstall)` |
| `SetupScreen.by_installer` | `bool` | Lumen viene de su instalador: sin Install ni Modify, interruptores deshabilitados | `BY_INSTALLER` | — | `SetupScreen::by_installer`, llamado por `LumenApp::open_setup` |
| `SetupScreen.has_uninstaller` | `bool` | La copia instalada la quita el desinstalador del instalador | `true`/`false` | — | `open` y, en Windows, otra vez al pulsar Uninstall, con `System::has_uninstaller` |
| `Note` | `Done(String)` o `Failed(String)` | La línea bajo los botones tras un cambio | — | — | `handle` |
| `Update` | `Idle`, `Busy { since, sent }`, `Done { since }` | Estado del botón de actualizar (ver [Estados](states.md)) | — | segundos del reloj de egui | `press_update`, `tick`, `handle` |
| `Launch.folder`, `Launch.select` | `PathBuf`, `Option<String>` | Una ventana que lanza el servicio FileManager1: carpeta y, opcional, la entrada a seleccionar | — | — | `show_folders`, `show_items` |

### Constantes y límites

| Constante | Valor | Dónde | Efecto |
|---|---|---|---|
| `SPIN_LEAD` | 0,25 s | `src/ui/setup_view.rs` | Cuánto gira el botón de actualizar antes de enviar Install |
| `IDLE` | 10 s | `src/file_manager1.rs` | Inactividad tras la que el servicio empieza a salir (suelta el nombre, espera `DRAIN` y sale si no llegó ninguna llamada) |
| `DRAIN` | 500 ms | `src/file_manager1.rs` | Cuánto sigue escuchando el servicio tras soltar el nombre, por llamadas que el bus ya le había enviado |
| `MAX_WINDOWS` | 8 | `src/file_manager1.rs` | Ventanas que abre como mucho una llamada; el resto se ignora con un aviso en el log |
| `BROADCAST_TIMEOUT_MS` | 1000 ms | `src/setup/windows.rs` | Espera de cada ventana al aviso de cambio de `Path` |

## Archivo `install`

Texto plano, dos líneas, junto al archivo de ajustes (`record_path`: `config_file.parent()/install`): `dir=<carpeta>` y `version=<versión>` (`Record::to_text`). `Record::parse` ignora las líneas desconocidas, exige un `dir` no vacío y deja `version` vacía si falta. En Linux `Record::save` lo escribe con `write_atomic` (archivo temporal `install.lumen-tmp` y renombrado); en Windows lo escribe el instalador en UTF-8, en `%APPDATA%\lumen\install` (`WriteRecord`). Lo crea la instalación; la desinstalación lo borra; los ajustes sobreviven a la desinstalación. La ubicación y las demás claves del archivo de ajustes están en [config.md](../../operations/config.md); no se repiten aquí.

Si el archivo apunta a una carpeta donde ya no hay binario, `origin()` lo ignora y devuelve `NotInstalled` (`record.filter(|r| r.dir.join(binary_name).is_file())`).

Una instalación de Windows es del instalador cuando su clave de desinstalación (la del `AppId` de Lumen, `{3C1D9E52-…}_is1`) nombra un `.exe` que está en `Record.dir` (`has_uninstaller`); sin él, es del antiguo script.

## Lo que se escribe en la máquina

Cada fila es lo que activa un interruptor. «Quién lo lee» es lo que usa `System::read` para saber si está activo.

### Linux (`src/setup/linux.rs`)

| Qué | Ruta | Contenido | Quién lo lee |
|---|---|---|---|
| Binario | `<carpeta de instalación>/lumen` (por defecto `$XDG_DATA_HOME/lumen/lumen`) | copia del Lumen en marcha, modo `0o755` | `origin()` (vía `Record`) |
| Entrada de menú | `$XDG_DATA_HOME/applications/lumen.desktop` | `assets/lumen.desktop` con `Exec="<binario>" --restore %f` (se reescribe solo la línea `Exec=lumen `) | — |
| Iconos | `$XDG_DATA_HOME/icons/hicolor/scalable/apps/lumen.svg` y `…/256x256/apps/lumen.png` | `assets/lumen.svg`, `assets/lumen.png` | — |
| Acceso en el escritorio (`desktop_shortcut`) | `lumen.desktop` en la carpeta que `user-dirs.dirs` llama `DESKTOP`, o `~/Desktop`; ninguna si apunta a la carpeta personal | la misma entrada, ejecutable, y `gio set … metadata::trusted true` | `file.is_file()` |
| Valor por defecto (`default`), parte 1 | `$XDG_CONFIG_HOME/mimeapps.list` | `inode/directory=lumen.desktop;` en `[Default Applications]`; al desactivar solo quita `lumen.desktop` de la lista | `folder_default(texto) == lumen.desktop` |
| Valor por defecto, parte 2 | `$XDG_DATA_HOME/dbus-1/services/org.freedesktop.FileManager1.service` | primera línea `# Added by Lumen Setup: shows files in their folder with Lumen.`, `[D-BUS Service]`, `Name=`, `Exec="<binario>" --file-manager1` | no se lee en `read`; `apply` lo reescribe siempre que `default` quede activo. Si ya había un `.service` que no es de Setup (primera línea distinta de la marca), antes se copia tal cual (bytes y modo) a `org.freedesktop.FileManager1.service.lumen-backup` (D-Bus solo lee `*.service`), de forma atómica: se escribe en `….lumen-backup.lumen-tmp` y se mueve, así un fallo a medias no deja una copia truncada. Si el `.service` ajeno es un enlace simbólico, la copia es otro enlace al mismo destino: Setup nunca lee ni escribe el destino (por ejemplo, un repositorio de dotfiles) y el archivo de Lumen ocupa el lugar del enlace, no el del destino. Al apagar, se quita el de Lumen y la copia (archivo o enlace) vuelve a su sitio, sin cambios; un enlace nunca cuenta como archivo de Setup. Una copia que ya existe nunca se pisa: si hay otro `.service` ajeno distinto, `apply` falla con «Cannot write …lumen-backup» y no toca ninguno de los dos |
| Clic derecho (`right_click`) | `$XDG_DATA_HOME/nautilus/scripts/Open in Lumen` | script `sh` que hace `exec '<binario>' "${1:-$PWD}"`, marcado «# Added by Lumen Setup.» | `script().is_file()` |
| `PATH` (`path`) | `~/.local/bin/lumen` | enlace simbólico al binario | `read_link == binario`; con `apt`, siempre `true` |

Después de instalar o desinstalar se ejecutan, si existen, `update-desktop-database` y `gtk-update-icon-cache` (solo si ya existe `icon-theme.cache`); al cambiar el servicio, `dbus-send … ReloadConfig`. Todas son opcionales y su salida se descarta (`Linux::run`, `refresh`, `set_dbus_service`).

### Windows (`packaging/windows/installer.iss`)

Lo escribe el instalador; Lumen (`src/setup/windows.rs`) lo lee para mostrar los interruptores, y en una instalación del antiguo script lo deshace él mismo. Los interruptores son las tareas del instalador: en una instalación nueva están activas todas salvo el acceso en el escritorio, y sobre una ya hecha parten de lo que la máquina tiene.

| Qué | Dónde | Contenido | Quién lo lee |
|---|---|---|---|
| Binario y licencia | `<carpeta de instalación>\lumen.exe` y `LICENSE` (por defecto `%LOCALAPPDATA%\Programs\Lumen`) | los que trae el instalador | `origin()` (el binario) |
| Desinstalador | `unins000.exe` en la carpeta de instalación | lo pone Inno Setup | `has_uninstaller` |
| Entrada del Menú Inicio | `%APPDATA%\Microsoft\Windows\Start Menu\Programs\Lumen.lnk` | acceso con icono, carpeta de trabajo y comentario «Lumen» | — |
| Entrada de «Aplicaciones y características» | la propia de Inno Setup, por el `AppId` fijo | nombre «Lumen» e icono de `lumen.exe` | — |
| Acceso en el escritorio | `Lumen.lnk` en el escritorio de la persona | acceso | `file.is_file()` |
| Valor por defecto | `HKCU\Software\Classes\Directory\shell` y `…\Drive\shell` con valor predeterminado `open`; subclave `open\command` = `"<exe>" "%1"` | el verbo propio del shell, sin entrada nueva en el menú. De lo que otra app tenía se guardan en `HKCU\Software\LumenSetup\Directory` y `…\Drive` el valor predeterminado, el comando de `open` y `DelegateExecute`, y vuelven al desactivar. Además Win+E: `HKCU\Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow\command` = `"<exe>"` con `DelegateExecute` vacío | `default_is_lumen`: valor predeterminado de `Directory\shell` igual a `open` con un `open\command` de Lumen, o uno anterior (`lumen`, `OpenInLumen`) |
| Clic derecho | verbo `OpenInLumen` en `Directory\shell` (`%1`), `Directory\Background\shell` (`%V`) y `Drive\shell` (`%1`), con `MUIVerb` «Open in Lumen», `Icon` y `command` | verbo visible | existe la clave de `Directory\shell\OpenInLumen` |
| `PATH` | `HKCU\Environment` valor `Path`, conservando su tipo (`REG_SZ` o `REG_EXPAND_SZ`) y sus `%VARIABLES%` | la carpeta de instalación añadida al final; se compara sin distinguir mayúsculas ni barra final | `path_has(valor, carpeta)` |

El instalador avisa de los cambios de entorno y de asociaciones (`ChangesEnvironment`, `ChangesAssociations`) y cierra un Lumen en marcha antes de reemplazarlo (`CloseApplications`). Sobre una instalación del antiguo script borra además su `lumen.exe` (y la carpeta, solo si queda vacía), su línea de `PATH` y su entrada `HKCU\…\Uninstall\Lumen`, y sus accesos pasan a apuntar al binario nuevo, incluidos los anclados a la barra de tareas y las copias en el escritorio y el Menú Inicio (hasta cinco carpetas de profundidad; conservan argumentos e icono propios; de los que OneDrive solo tiene en la nube, los que se llaman como Lumen; si alguno no se puede cambiar, el instalador lo dice). Un `Lumen.lnk` del escritorio que no apunta a una instalación de Lumen se respeta. Su desinstalador deshace lo de la tabla, borra `install` y conserva los ajustes.

Cuando es Lumen quien deshace una instalación del antiguo script, tras cambiar asociaciones llama a `SHChangeNotify(SHCNE_ASSOCCHANGED)`, y tras cambiar `Path`, a un `WM_SETTINGCHANGE` difundido con `SendMessageTimeoutW` (`BROADCAST_TIMEOUT_MS`). Ambas se omiten en las pruebas (`run_tools = false`).

### Actualización (`src/setup/update.rs`)

`<carpeta de instalación>/.lumen-update-<pid>-<n>/` (modo `0o700`, una carpeta por descarga) guarda mientras dura la actualización el `.tar.gz` descargado y el binario preparado (`lumen`, modo `0o755`). Tras el cambio guarda también el binario anterior (`previous`) hasta ver abrir al nuevo, unos 10 s. Se borra al terminar, ante cualquier fallo y al cerrar; lo que dejó un proceso muerto lo borra la siguiente actualización. Desinstalar borra todas, también las de otra ventana.

En Windows la carpeta guarda el `lumen.exe` descargado, sin desempaquetar. Al cambiarlo, el que está en marcha pasa a `lumen.exe.old` (o, si otra ventana aún ejecuta ese, a `lumen.exe.1.old` … `lumen.exe.9.old`); cada arranque borra los que nadie ejecuta, y el instalador y su desinstalador, todos. El Lumen nuevo escribe solo su versión: en el registro `install` y en `DisplayVersion` de la entrada de «Aplicaciones y características» del instalador.

## Retención

El archivo `install` y lo escrito al instalar se conservan hasta que se desinstala (la desinstalación los borra, menos los ajustes). Si la carpeta de instalación guarda otros archivos, `Uninstall` no la borra (`remove_dir` solo vacía).
