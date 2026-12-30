---
title: Lumen Setup — flujos
owner: Angelbyte96
sources:
  - src/setup/mod.rs
  - src/setup/linux.rs
  - src/setup/windows.rs
  - src/ui/setup_view.rs
  - src/file_manager1.rs
  - src/open_here.rs
  - src/app.rs
  - src/app/**
  - src/main.rs
verified: db68506
status: current
---

# Flujos

La pantalla corre en el hilo de la interfaz, fotograma a fotograma (`SetupScreen::show` devuelve un `SetupEvent`; `LumenApp::show_setup` se lo pasa a `SetupScreen::handle`). Lo que hace `System::install`, `apply` o `uninstall` es síncrono y bloquea la ventana mientras dura (por eso el botón de actualizar gira `SPIN_LEAD` antes de enviar Install: «so the spinner is seen before the copy holds the window»).

## Abrir Setup

```mermaid
sequenceDiagram
    autonumber
    actor P as Persona
    participant M as main
    participant A as LumenApp
    participant S as System (Linux o Windows)
    participant V as SetupScreen
    M->>A: start: first_start = el archivo de ajustes no existe
    A->>S: real_system(record_file) (no en pruebas)
    A->>S: origin()
    alt primera ejecucion, compilacion de lanzamiento y NotInstalled
        A->>A: open_setup (opens_setup_at_start)
    else lumen --setup
        M->>A: open_setup
    else menu de la aplicacion (F10), fila Lumen Setup
        P->>A: AppMenuEvent::Setup
        A->>A: open_setup
    end
    A->>V: SetupScreen::open(system).held(INSTALL_HELD)
    V->>S: origin() y read()
    V-->>P: pantalla completa sin barra de pestanas
```

- **Sin `System` no hay Setup.** `Linux::from_env` y `Windows::from_env` devuelven `None` si falta la carpeta personal (o `APPDATA`/`LOCALAPPDATA` en Windows) o `current_exe` falla; entonces `open_setup` no hace nada y la fila del menú se apaga con «Lumen Setup cannot find this user's folders» (`src/ui/app_menu.rs`).
- **Primer arranque**: se decide *antes* de que nada guarde ajustes, porque el archivo de ajustes aún no existe (`first_start`). Una compilación de depuración no abre Setup sola (`!cfg!(debug_assertions)`): es la del desarrollador.
- **Qué muestra según el origen** (`SetupScreen::open`): `NotInstalled` → carpeta por defecto editable (`Install Path:`) y los interruptores de `Switches::INSTALL`; `Installed` → su carpeta y lo que la máquina tiene; `Package` → la carpeta del ejecutable y lo que tiene.
- **Atrás**: Escape (sin foco en un control) o el botón Back cierran la pantalla y devuelven a la lista (`Outcome::Back`).

## Instalar en Linux

```mermaid
sequenceDiagram
    autonumber
    actor P as Persona
    participant V as SetupScreen
    participant L as Linux
    participant FS as Sistema de archivos
    participant T as gio, update-desktop-database, dbus-send
    P->>V: Install (carpeta escrita y interruptores)
    V->>L: install(dir, want)
    L->>L: no es apt, ruta absoluta, hay carpeta de ajustes
    L->>FS: check_free (no pisa otro archivo lumen)
    L->>FS: copy_binary (archivo temporal y renombrado), modo 0755
    L->>FS: entrada de menu e iconos (write_atomic)
    L->>FS: Record (dir y version) en el archivo install
    L->>T: refresh (opcional)
    L->>L: apply(want)
    L->>FS: acceso, mimeapps.list, servicio D-Bus, script, enlace PATH
    L-->>V: Ok o los errores unidos
    V->>V: nota Done o Failed, reload()
    V-->>P: "Lumen X is installed in DIR." o la causa
```

Rutas de fallo, en el orden en que se evalúan (`Linux::install`):

| Causa | Mensaje | Efecto |
|---|---|---|
| Es una instalación de `apt` | «Installed with apt: there is nothing to install» | nada cambia |
| La carpeta no es absoluta | «Choose a full path, not {0}» | nada cambia |
| No hay carpeta de ajustes donde anotar | «Lumen has no settings folder to remember the install in» | nada cambia |
| Ya hay otro archivo `lumen` en la carpeta y no es el registrado ni el ejecutable | «{0} is another file: choose another folder or remove it» | nada cambia |
| La copia falla | «Cannot copy Lumen to {0}: {1}» | el binario anterior se conserva entero (copia por archivo temporal) |
| La ruta del binario contiene `"`, `` ` ``, `$`, `\`, `%` o un salto de línea | «Lumen cannot start from a path holding " ` $ \ or %: {0}» | ya se copió el binario; no se escribe la entrada ni el registro |
| Falla escribir un icono o el registro | «Cannot write {0}: {1}» | los pasos anteriores quedan hechos |
| Falla un interruptor | los errores de cada paso unidos por salto de línea | la instalación y el registro quedan hechos; los demás interruptores se aplican |

> Inferred: Install no es transaccional; un fallo a mitad deja los archivos ya escritos, y `origin()` solo cuenta la instalación como hecha si el archivo `install` quedó escrito con una carpeta que tiene el binario.

Después de un fallo, `SetupScreen` vuelve a leer la máquina; si seguía `NotInstalled`, conserva lo escrito y los interruptores elegidos.

## Actualizar desde GitHub (Linux)

```mermaid
sequenceDiagram
    autonumber
    actor P as Persona
    participant A as LumenApp
    participant U as Updater
    participant G as GitHub
    participant N as Lumen nuevo
    P->>A: Check for updates
    A->>U: check
    U->>G: GET releases/latest (hilo aparte)
    G-->>U: etiqueta, archivo y digest
    U-->>A: Update to vX
    P->>A: Update to vX
    A->>U: download (carpeta instalada)
    U->>G: GET del .tar.gz (hilo aparte)
    U->>U: SHA-256, tar, preparar el binario, comprobar que arranca (--version)
    U-->>A: Ready
    A->>A: esperar a que no haya copias ni movimientos
    A->>U: swap (renombrar sobre el instalado)
    A->>A: cerrar y guardar la sesion
    A->>N: lumen --updated
    N->>N: after_update: install con los interruptores actuales
```

Cualquier fallo de la actualización deja el binario como estaba, borra lo descargado, se muestra como nota en Setup y el botón vuelve a poder pulsarse.

Si lo que falla es una operación con archivos mientras la actualización está en marcha, el reinicio automático se anula (`LumenApp::hold_restart`): el error se muestra como siempre, un aviso dice que la actualización espera en Lumen Setup y el botón pasa a «Restart to update», que sigue esperando a que no quede trabajo. Una pegada que espera la lista de otra aplicación también cuenta como trabajo.

## Modificar los interruptores

```mermaid
sequenceDiagram
    autonumber
    actor P as Persona
    participant V as SetupScreen
    participant S as System
    P->>V: cambia interruptores y pulsa Modify
    V->>S: apply(want)
    S->>S: now = read()
    loop cada interruptor
        alt want distinto de now
            S->>S: set_desktop_shortcut, set_default, set_right_click o set_path
        else igual
            S->>S: no hace nada (Linux: set_default siempre se revisa)
        end
    end
    S-->>V: Ok o errores unidos
    V->>S: read() de nuevo (reload)
    V-->>P: "Changes applied." o la causa, con lo que la maquina tiene
```

- **Modify solo se habilita si `want != now`** (`SetupScreen::actions`).
- **Un paso que falla no detiene a los demás**: `apply` guarda cada error en una lista y sigue (`step`), y devuelve todos unidos con salto de línea.
- **Linux, valor por defecto.** `apply` llama siempre a `set_default`, porque cada mitad (`mimeapps.list` y el servicio D-Bus) solo escribe si difiere: así una instalación anterior al archivo de servicio lo recibe en el siguiente Modify que mantenga el valor por defecto activo (comentario en `Linux::apply`).
- **Linux, desactivar «Set as default»**: quita solo `lumen.desktop` de `inode/directory` (otros gestores de la lista se quedan) y borra el `.service` solo si empieza por la marca `# Added by Lumen Setup…`; así vuelve el gestor del sistema.
- **Linux, «Add to PATH»**: solo toca el enlace `~/.local/bin/lumen` si es de Lumen; si ya hay otro archivo o enlace, falla con «{0} is another file (scripts/install-desktop.sh puts one there): remove it to add Lumen to the PATH». Con `apt`, `path` se ignora (`!self.packaged()`) y el interruptor está desactivado.
- **Windows, valor por defecto**: al activar, guarda en `HKCU\Software\LumenSetup` el valor predeterminado y el verbo `open` que otra app tuviera en `Directory\shell`/`Drive\shell`, y pone los de Lumen (`set_folders`); al desactivar los devuelve, solo donde los actuales siguen siendo de Lumen (`unset_folder`), y borra la clave `CLSID` de Win+E solo si su comando es el de Lumen; si otra app tomó el valor por defecto, `default_leftovers` detecta los restos y limpia igualmente (`apply`). Si el valor por defecto sigue activo pero escrito por una versión anterior (verbo oculto `lumen`) o para otra carpeta, `default_outdated` hace que el siguiente Modify o la actualización lo reescriban, sin tocar Win+E ni la clase (`Directory` o `Drive`) que ya tenga otra app. El valor `Moving` en la copia guardada marca un cambio cortado a la mitad: el siguiente intento conserva esa copia.
- **Windows, `Path`**: conserva el tipo (`REG_SZ` o `REG_EXPAND_SZ`) y las `%VARIABLES%`; una carpeta con `;` en el nombre se rechaza; si Lumen era la única entrada, el valor se borra en vez de dejarlo vacío.

## Windows: copiar el script (retención)

```mermaid
sequenceDiagram
    autonumber
    actor P as Persona
    participant V as SetupScreen (held)
    participant W as Windows
    participant CB as Portapapeles
    participant PS as PowerShell
    P->>V: Copy install script (o Copy script)
    V->>W: install_script(dir, want) o apply_script(want)
    W->>W: valida (ruta absoluta, sin comillas, carpeta libre)
    W->>W: switch_steps(read(), want, dir): solo lo que cambia
    W-->>V: texto del script
    V->>CB: copy_text en el fotograma siguiente
    V-->>P: "Script copied. Paste it into PowerShell ..."
    P->>PS: pega el script
    PS->>PS: un solo bloque: copia, accesos, registro HKCU y Path
    alt todo bien
        PS-->>P: "Lumen: done. Reopen Lumen Setup to see the switches."
    else un paso falla
        PS-->>P: "Lumen: stopped: ..." en rojo, los pasos siguientes no corren
    end
    P->>V: cierra y vuelve a abrir Setup
```

- El script no necesita administrador, solo toca HKCU y carpetas del usuario, y no usa `setx`. Usa el registro por .NET (`CreateSubKey`) porque `New-Item -Force` vaciaría una clave existente (comentario de `SCRIPT_HELPERS`). Ver [ADR 0003](../../adr/0003-windows-setup-emits-powershell-script.md).
- Cada paso va precedido de un comentario («# Desktop shortcut: on», etc.) y todo es un bloque `& { … try { … } catch { … } }`: lo que falla detiene lo que sigue.
- `install_script` además copia el `.exe` (`[IO.File]::Copy`) si no es ya el instalado, crea el acceso del Menú Inicio y la entrada de desinstalación y escribe el `Record`.
- Los textos se pasan por `ps()`, que los encierra entre comillas simples y duplica las comillas (incluidas las tipográficas) para que PowerShell los tome literalmente; un salto de línea se escribe `` `n `` porque un texto de varias líneas pegado en la consola recibe saltos de más.
- **Setup no vuelve a leer tras copiar.** La nota dice «reopen Lumen Setup»: solo en ese momento la pantalla ve la instalación hecha. Mientras tanto, para el botón de actualizar, `Update::Done` vale «Script copied» durante `COPIED_FOR`.

## Desinstalar

```mermaid
sequenceDiagram
    autonumber
    actor P as Persona
    participant V as SetupScreen
    participant S as System
    participant FS as Archivos y registro
    P->>V: Uninstall (icono de papelera)
    V-->>P: "Uninstall Lumen and remove its shortcuts? Your settings stay."
    P->>V: Uninstall
    V->>S: uninstall()
    S->>S: apply(Switches::default()) apaga todos los interruptores
    S->>FS: borra entrada de menu o acceso, iconos, clave de desinstalacion, archivo install
    alt Windows y es la copia en marcha
        S->>FS: park_running: mueve lumen.exe a %TEMP%\lumen-uninstalled-PID.exe
    else otra copia, o Linux
        S->>FS: borra el binario
    end
    S->>FS: remove_dir de la carpeta solo si queda vacia
    S-->>V: Ok
    V-->>P: "Lumen was uninstalled; your settings stay. Close Lumen to finish." y Close Lumen
```

- **Los ajustes (marcadores, pestañas) se conservan**; también el archivo de ajustes, que no está bajo la carpeta de instalación.
- **Por qué se mueve el `.exe` en Windows**: no se puede borrar el `.exe` que corre, pero sí moverlo en la misma unidad; `%TEMP%` lo limpia Windows y no queda ningún proceso auxiliar (un PowerShell oculto que borraba el `.exe` hizo que Defender lo llamara troyano, comentario de `park_running` y [ADR 0003](../../adr/0003-windows-setup-emits-powershell-script.md)). Si el movimiento falla: «Cannot move {0} out of its folder: {1}. Delete it after closing Lumen.»
- **Con `apt`** no hay botón: se muestra «Lumen was installed with apt. To uninstall it, run:» y `sudo apt remove lumen`.
- Si `apply` falla, Uninstall se detiene antes de borrar archivos y la pantalla vuelve a leer la máquina (ver [Estados](states.md), Hallazgos).

## «Mostrar en carpeta» desde un navegador o editor (Linux)

```mermaid
sequenceDiagram
    autonumber
    actor P as Persona
    participant B as Navegador o editor
    participant D as D-Bus de sesion
    participant F as lumen --file-manager1
    participant N as Nueva ventana de Lumen
    P->>B: icono de carpeta de una descarga
    B->>D: FileManager1.ShowItems(uris, startup_id)
    D->>F: arranca el servicio por el .service que escribio Setup
    F->>F: show_items: una Launch por carpeta, con la primera entrada seleccionada
    F->>N: lanza lumen CARPETA --select=NOMBRE (hasta 8 por llamada; DESKTOP_STARTUP_ID y XDG_ACTIVATION_TOKEN solo en la primera)
    N-->>P: ventana con la carpeta y el archivo seleccionado
    F->>F: tras 10 s sin llamadas, sale
```

- `ShowFolders` abre una ventana por carpeta, sin repetir; `ShowItems` y `ShowItemProperties` abren una por cada carpeta que contiene los elementos, seleccionando el primero de cada una. Una URI que no es `file://` (o con un anfitrión que no sea vacío ni `localhost`) se descarta (`uri_to_path`).
- Una raíz sin carpeta madre se abre a sí misma (`show_items`).
- Si otro gestor de archivos ya tiene el nombre, `serve` no lo reemplaza (`replace_existing_names(false)`) y, según su comentario, falla («Fails when the session bus is not there or another file manager holds the name»): `main` imprime el error y sale con código 1; el README del repositorio indica que, con el demonio de Dolphin, hay que parar `plasma-dolphin.service` o cerrar y abrir sesión. El síntoma está en [local-setup.md](../../operations/local-setup.md).

## «Open Console» y «Open File Explorer» del menú de carpeta

No es un flujo con varios actores, pero depende de Setup: cuando Lumen es el valor por defecto para carpetas, abrir «el gestor del sistema» no puede acabar en Lumen.

- Linux: `open_here::file_manager` toma el primer gestor registrado para carpetas que **no** sea `lumen.desktop` y cuyo `.desktop` se declare gestor de archivos (`apps::is_file_manager`); sin ninguno, «No file manager found besides Lumen». La consola es la de `apps::open_terminal`.
- Windows: «Open File Explorer» usa el verbo `explore` con `ShellExecuteExW`, que es el propio de File Explorer: Set as default solo cambia el verbo predeterminado de la carpeta y su `open`, así que `explorer.exe <carpeta>` podría abrir Lumen otra vez. «Open Console» prueba Windows Terminal (`wt.exe -d .`) y luego PowerShell en consola propia, por ruta completa (Windows busca un nombre sin ruta primero en la carpeta del `.exe`, y un Lumen descargado corre desde Descargas).
- Fallos: «No console found» o «Cannot open {0} in File Explorer: {1}»; se muestran en la línea de error de la ventana.

## Instalar desde el repositorio (`scripts/install-desktop.sh`)

Camino de desarrollo, en Linux y fuera de Setup. Se ejecuta con `scripts/install-desktop.sh` (o con `--uninstall`), compila con `cargo build --release` y copia el binario a `~/.local/bin/lumen` (o `$LUMEN_BIN_DIR`), la entrada de menú (con la línea `Exec=` reescrita a ruta absoluta) y los iconos, en cuatro pasos numerados `[1/4]`…`[4/4]`. Si un paso falla (`set -eu` y `trap … EXIT`), dice si el binario ya se había sustituido («Lumen was only partly installed…») o no («Lumen was NOT installed…»). Rechaza un `LUMEN_BIN_DIR` que contenga `"`, `` ` ``, `$` o `\`. Lo comprueba `scripts/test-install.sh` con una carpeta temporal vacía. Los pasos y variables de entorno están en [config.md](../../operations/config.md) y [local-setup.md](../../operations/local-setup.md); aquí solo importa que **no** escribe el archivo `install`, de modo que Setup no reconoce esa copia (ver pregunta abierta de la [README](README.md)).
