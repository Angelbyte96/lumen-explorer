---
title: Lumen Setup
owner: Angelbyte96
sources:
  - src/setup/mod.rs
  - src/setup/linux.rs
  - src/setup/windows.rs
  - src/setup/update.rs
  - src/ui/setup_view.rs
  - src/file_manager1.rs
  - src/open_here.rs
  - packaging/windows/installer.iss
  - src/app.rs
  - src/app/**
  - src/main.rs
  - scripts/install-desktop.sh
  - assets/lumen.desktop
verified: db68506
status: current
---

# Lumen Setup

La pantalla que instala Lumen en Linux para la persona que lo usa, sin `sudo`, y lo integra en el escritorio con cuatro interruptores. En Windows Lumen se instala con su instalador, sin administrador ([ADR 0006](../../adr/0006-windows-installs-with-inno-setup-installer.md)), y la pantalla solo muestra lo que la máquina tiene, la actualiza, abre la página de descarga y desinstala. También cubre lo que depende de ellos: el servicio D-Bus `org.freedesktop.FileManager1` («Mostrar en carpeta» desde navegadores y editores), el aviso de primer arranque y las órdenes «Open Console» y «Open File Explorer» del menú de carpeta, que nunca deben abrir Lumen mismo cuando Lumen es el gestor por defecto.

Quién la usa: cualquier persona que acaba de descargar Lumen, o que quiere cambiar cómo se integra en su sistema o desinstalarlo. Usos principales:

- Linux: instalar Lumen en una carpeta propia (`~/.local/share/lumen`) y elegir los interruptores iniciales.
- Linux: cambiar los cuatro interruptores de una instalación ya hecha (**Modify**): acceso en el escritorio, valor por defecto para carpetas, entradas de clic derecho y `PATH`.
- Linux: actualizar abriendo una copia más nueva estando otra instalada y pulsando «Install this copy (vX) over vY».
- Linux, copia instalada: **Check for updates** busca un Release más nuevo, **Update to vX** lo descarga, lo verifica y reinicia Lumen. Con el `.deb` solo se ofrece la página de descarga ([ADR 0005](../../adr/0005-linux-self-update-from-github-releases.md)).
- Windows, copia instalada con el instalador: el mismo botón, con el `.exe` del Release ([ADR 0007](../../adr/0007-windows-self-update-renames-the-running-exe.md)).
- Desinstalar (los ajustes —marcadores, pestañas— se conservan).
- Windows: instalar, cambiar los interruptores y actualizar con `lumen-vX.Y.Z-windows-x86_64-setup.exe`, en `%LOCALAPPDATA%\Programs\Lumen`; Setup muestra la carpeta y los interruptores (deshabilitados), ofrece **Open the download page** y desinstala.
- Instalación empaquetada (`.deb`): solo cambia los interruptores; el binario es de `apt`.

Se abre con ☰ (F10) ▸ Lumen Setup, con `lumen --setup` (lo que ejecuta el botón «Uninstall» de «Aplicaciones y características» en una instalación de Windows hecha con el antiguo script) y, solo en la primera ejecución de una compilación de lanzamiento no instalada, por sí sola (`opens_setup_at_start`). Las banderas están en [config.md](../../operations/config.md); no se repiten aquí.

Lo que esta feature **no** documenta: los demás ajustes de Lumen (tema, fuentes, orden) en [Opciones](../options/README.md), y cómo se empaquetan y publican los binarios en [deployment.md](../../architecture/deployment.md).

## Componentes (C4 nivel 3)

```mermaid
flowchart TB
    subgraph ui["Hilo de UI (eframe/egui, un solo ejecutable)"]
        app["LumenApp: open_setup, show_setup, finish_setup"]
        screen["SetupScreen (setup_view.rs)"]
        menu["app_menu: fila Lumen Setup"]
        folder["folder_menu: Open Console y Open File Explorer"]
        here["open_here"]
    end
    subgraph core["Modulo setup"]
        sys["trait System"]
        linux["Linux"]
        win["Windows"]
        rec["Record y origin"]
    end
    subgraph svc["Proceso aparte (Linux)"]
        fm1["file_manager1::serve"]
    end
    fsys[("Archivos del usuario: menu, mimeapps, enlace, script de Nautilus")]
    reg[("Registro HKCU, Menu Inicio, Escritorio")]
    inno["Instalador de Windows (installer.iss)"]
    dbus[("Bus de sesion")]
    rfile[("Archivo install junto a los ajustes")]

    menu --> app --> screen
    screen --> sys
    sys --> linux --> fsys
    sys --> win --> reg
    linux -->|"escribe el .service"| dbus
    sys --> rec --> rfile
    inno --> reg
    inno --> rfile
    dbus -->|"arranca lumen --file-manager1"| fm1
    fm1 -->|"lanza lumen carpeta --select"| app
    folder --> here
```

| Componente | Responsabilidad | Código |
|---|---|---|
| `LumenApp` (parte de Setup) | Guarda `setup: Option<SetupScreen>` y `system: Option<Box<dyn System>>`; abre la pantalla (`open_setup`), la dibuja sola en la ventana (`show_setup`) y atiende su resultado (`finish_setup`: Atrás, abrir carpeta, cerrar). Decide si abrirla sola en el primer arranque. | `src/app.rs:LumenApp::open_setup`, `show_setup`, `finish_setup`, `real_system`, `opens_setup_at_start`, `wants_setup` |
| Fila del menú | La fila «Lumen Setup» del menú ☰ se apaga con la ayuda «Lumen Setup cannot find this user's folders» cuando no hay `System`. | `src/ui/app_menu.rs:show`, `src/app.rs:setup_opens` |
| `SetupScreen` | La pantalla: logo, versión, carpeta, cuatro interruptores, botón Install/Modify (con `BY_INSTALLER`, **Open the download page**), Uninstall y Back, y la nota. Solo muestra lo que la máquina tiene y pide cambios. Su lógica (`handle`) no depende de egui y se prueba con un `System` falso. | `src/ui/setup_view.rs:SetupScreen`, `SetupEvent`, `Outcome`, `Note`, `Update` |
| `System` | El contrato de cada plataforma: `origin`, `read`, `apply`, `install`, `uninstall` y `has_uninstaller` (si la copia instalada la quita el desinstalador del instalador). | `src/setup/mod.rs:System` |
| `Switches`, `Origin`, `Record` | Los cuatro interruptores, de dónde viene el Lumen en marcha y el archivo `install` que recuerda la carpeta y la versión. | `src/setup/mod.rs:Switches`, `Origin`, `Record`, `origin`, `record_path` |
| Utilidades comunes | Escritura atómica que respeta enlaces simbólicos y el modo del archivo, copia del binario por archivo temporal, comprobación de que la carpeta destino es libre. | `src/setup/mod.rs:write_atomic`, `copy_binary`, `check_free`, `remove_file` |
| `Linux` | Todo en la carpeta personal: binario, entrada de menú e iconos, acceso en el escritorio, `mimeapps.list` y servicio D-Bus, script de Nautilus, enlace en `~/.local/bin`. Detecta la instalación de `apt` (`/usr/` pero no `/usr/local/`). | `src/setup/linux.rs:Linux`, `packaged`, `set_desktop_shortcut`, `set_default`, `set_right_click`, `set_path` |
| `Windows` | Lee de HKCU y las carpetas del usuario lo que la máquina tiene y desinstala: con el desinstalador que registró el instalador en esa carpeta (`has_uninstaller`), inicia ese desinstalador; en una instalación del antiguo script, quita él mismo los archivos y las claves. | `src/setup/windows.rs:Windows`, `set_default`, `set_right_click`, `set_path`, `uninstall` |
| `BY_INSTALLER` | Vale `cfg!(windows)`: Lumen viene de su instalador, así que Setup no instala, no copia el `.exe` ni cambia interruptores. | `src/setup/mod.rs:BY_INSTALLER` |
| Instalador de Windows | Instala por usuario: archivos, accesos, `PATH`, valor por defecto, clic derecho y registro `install`; traslada las instalaciones del antiguo script; su desinstalador lo deshace y conserva los ajustes. | `packaging/windows/installer.iss` |
| `update` | Pregunta a GitHub por un Release más nuevo, lo descarga, comprueba su SHA-256, prepara el binario junto al instalado y lo cambia. `Updater` guarda el estado mientras viva la ventana, así que salir de Setup no pierde ni repite nada. | `src/setup/update.rs:check`, `download`, `Staged`, `Updater`, `Status`; `src/app.rs:restart_when_free`, `after_update`, `check_at_start`, `start_updated` |
| `file_manager1` | Servicio `org.freedesktop.FileManager1` (`ShowFolders`, `ShowItems`, `ShowItemProperties`) que lanza una ventana de Lumen por carpeta y sale tras 10 s sin llamadas. | `src/file_manager1.rs:serve`, `FileManager1`, `show_folders`, `show_items`, `Launch` |
| `open_here` | «Open Console» y «Open File Explorer» del menú de carpeta: nunca Lumen. En Linux, el primer gestor para carpetas que no sea `lumen.desktop`; en Windows, el verbo `explore` del shell. `open_web_page` abre la página de descarga. | `src/open_here.rs:open_console`, `open_file_manager`, `file_manager`, `open_web_page` |
| `install-desktop.sh` | Camino de desarrollo en Linux: compila e instala el binario en `~/.local/bin`, la entrada de menú y los iconos. No usa `Setup` ni escribe el archivo `install`. | `scripts/install-desktop.sh`, probado por `scripts/test-install.sh` |

## Depende de / usado por

- Usa: el archivo de ajustes solo para saber dónde poner `install` (`record_path`: la carpeta de `settings.path`); `places::user_dir` para la carpeta de escritorio de Linux (`user-dirs.dirs`); `crate::apps` para localizar el gestor de archivos del sistema (`open_here`); en Linux, `zbus` (servicio) y las herramientas opcionales `gio`, `update-desktop-database`, `gtk-update-icon-cache` y `dbus-send`; en Windows, el registro, COM (`IShellLinkW`), `SHChangeNotify`, `WM_SETTINGCHANGE` y `ShellExecuteExW` (para abrir la página de descarga).
- Usada por: el menú ☰ y la línea de comandos (`--setup`, `--file-manager1`); el menú de carpeta ([Operaciones de archivos](../file-operations/README.md) lo menciona como «Open File Explorer evita elegir Lumen»); [Navegación](../navigation/README.md) recibe las ventanas que lanza el servicio con `--select=NOMBRE`.
- Variables de entorno, banderas y la ubicación del archivo `install`: [config.md](../../operations/config.md). Amenazas (escrituras en HKCU, `mimeapps.list`, PATH, instalador): [threat-model.md](../../security/threat-model.md), sección «Lumen Setup».

## Notas de plataforma

- Linux: todo se escribe en la carpeta personal, sin `sudo`. Un Lumen de `apt` (`Origin::Package`) no se instala ni se desinstala desde Setup («Installed with apt: sudo apt remove lumen»); solo cambian los interruptores y «Add to PATH» siempre está activo.
- Windows: `BY_INSTALLER` es `true`: no hay Install, Modify ni «Install this copy over» (ver [flujos](flows.md)). Desinstalar una instalación del instalador abre su desinstalador. En una instalación del antiguo script, si el Lumen que corre es el instalado, su `.exe` se mueve a `%TEMP%` (`park_running`) porque Windows no deja borrar un `.exe` en marcha.
- El servicio `FileManager1` y el arranque con `--file-manager1` solo existen en Linux (`#[cfg(target_os = "linux")]` en `src/main.rs`; el módulo se compila para todo lo que no es Windows).

## Preguntas abiertas

- ¿Aceptará Defender el instalador? La prueba fue inconclusa ([ADR 0006](../../adr/0006-windows-installs-with-inno-setup-installer.md)). TBD (owner: Angelbyte96).
- ¿Debe Setup reconocer una instalación hecha con `scripts/install-desktop.sh`? Hoy no escribe el archivo `install`, así que Setup la ve como «no instalada» y «Add to PATH» se niega a pisar ese binario (mensaje de `Linux::set_path`). TBD (owner: Angelbyte96).
- ¿Hay un tope o una política de versiones para «Install this copy over» (p. ej. impedir bajar de versión)? El código no compara versiones: solo ofrece el botón si la copia en marcha no es la instalada (`Origin::Installed { running_it: false }`). TBD (owner: Angelbyte96).

## Véase también

[Datos](data.md) · [Estados](states.md) · [Flujos](flows.md) · [ADR 0006](../../adr/0006-windows-installs-with-inno-setup-installer.md) · [Opciones](../options/README.md) · [Lugares](../places/README.md) · [Búsqueda](../search/README.md) · [Vistas previas](../previews/README.md) · [Arrastrar y soltar](../drag-and-drop/README.md)
