---
title: Lumen Setup — estados
owner: Angelbyte96
sources:
  - src/setup/mod.rs
  - src/setup/linux.rs
  - src/setup/windows.rs
  - src/ui/setup_view.rs
  - src/file_manager1.rs
  - src/app.rs
  - src/app/**
verified: db68506
status: current
---

# Estados

Ninguna entidad de Setup tiene un campo `status`: los estados salen de combinaciones de campos o de lo que la máquina contiene. Cada diagrama dice de dónde se lee. Se documentan cuatro ciclos de vida.

## Origen de la instalación (`Origin`)

`Origin` no se guarda: `System::origin` lo recalcula cada vez que se abre la pantalla y tras cada cambio (`SetupScreen::reload`), a partir de la ruta del ejecutable, del archivo `install` y de si el binario sigue en la carpeta anotada (`src/setup/mod.rs:origin`).

```mermaid
stateDiagram-v2
    [*] --> Package: el ejecutable esta bajo /usr/ pero no /usr/local/ (Linux)
    [*] --> NotInstalled: sin archivo install, o la carpeta anotada ya no tiene el binario
    [*] --> InstalledOtraCopia: install apunta a una carpeta con binario y el ejecutable no es ese
    [*] --> InstalledEstaCopia: install apunta a una carpeta con binario y el ejecutable es ese
    NotInstalled --> InstalledOtraCopia: Install (Linux) o script pegado y Setup reabierto (Windows)
    InstalledOtraCopia --> InstalledOtraCopia: Install this copy over (actualiza binario y version)
    InstalledEstaCopia --> NotInstalled: Uninstall
    InstalledOtraCopia --> NotInstalled: Uninstall
    InstalledEstaCopia --> NotInstalled: se borra el binario a mano
    Package --> Package: solo cambian los interruptores
```

> Inferred: «InstalledEstaCopia» e «InstalledOtraCopia» son las dos formas de `Origin::Installed` (`running_it` `true` o `false`). Tras un `Install` hecho desde una copia descargada, el proceso en marcha sigue siendo esa copia y no la de la carpeta de instalación, así que `reload` lee `running_it: false`; solo es `true` cuando Lumen se abre desde la carpeta instalada (por ejemplo, desde la entrada de menú).

| De | A | Disparador | Guarda | Código |
|---|---|---|---|---|
| (inicio) | `Package` | abrir Setup | `packaged`: Linux, `exe` bajo `/usr/` y no bajo `/usr/local/`; Windows nunca (`origin(.., false, ..)`) | `Linux::packaged`, `super::origin` |
| (inicio) | `NotInstalled` | abrir Setup | no hay `install`, no se puede leer, o `record.dir/<binario>` no es un archivo | `super::origin` |
| (inicio) | `Installed { running_it }` | abrir Setup | `record.dir/<binario>` existe; `running_it` es `same_file(record.dir/<binario>, exe)` (con `canonicalize`) | `super::origin`, `same_file` |
| `NotInstalled` | `Installed { running_it: false }` | Install correcto (Linux) | ruta absoluta; el destino libre (`check_free`); hay carpeta de ajustes donde anotar; copia del binario, entrada de menú, iconos y `Record` escritos; luego `apply` | `Linux::install` |
| `NotInstalled` | `Installed { running_it: false }` | Install correcto (Windows sin retención, p. ej. un futuro con `INSTALL_HELD = false`) | ruta absoluta y sin `"`; destino libre; copia, acceso del Menú Inicio, entrada de «Aplicaciones y características», `Record`; luego `apply` | `Windows::install` |
| `NotInstalled` | `Installed` | la persona pega el script y reabre Setup | solo ocurre fuera de Lumen: Setup no vuelve a leer tras copiar el script | `Windows::install_script`, `SetupScreen::handle` |
| `Installed` | `Installed` | «Install this copy (vX) over vY» | solo se ofrece si `running_it` es `false`; Install usa la carpeta del `Record` (`install_dir`) | `SetupScreen::updating`, `SetupScreen::install_dir` |
| `Installed` | `NotInstalled` | Uninstall confirmado | `apply(Switches::default())` primero; luego se borran entrada de menú, binario, iconos y `install` (Linux), o acceso del Menú Inicio, clave de desinstalación, `install` y el binario (Windows). `remove_dir` solo vacía la carpeta | `Linux::uninstall`, `Windows::uninstall` |

Un `Package` no tiene transición a `NotInstalled` desde Setup: `Linux::install` devuelve «Installed with apt: there is nothing to install» y `Linux::uninstall`, «Installed with apt: sudo apt remove lumen».

## Pantalla de Setup (`SetupScreen`)

Se lee de `asking_uninstall`, `uninstalled` y la forma de `origin`.

```mermaid
stateDiagram-v2
    [*] --> Normal
    Normal --> PreguntandoDesinstalar: AskUninstall (solo Installed)
    PreguntandoDesinstalar --> Normal: Cancel
    PreguntandoDesinstalar --> Normal: Uninstall con error, se vuelve a leer
    PreguntandoDesinstalar --> Normal: Uninstall de otra copia
    PreguntandoDesinstalar --> Desinstalada: Uninstall de la copia en marcha
    Desinstalada --> [*]: Close Lumen
    Normal --> [*]: Back o Escape
    Normal --> [*]: abrir la carpeta instalada
```

| De | A | Disparador | Guarda | Código |
|---|---|---|---|---|
| Normal | PreguntandoDesinstalar | botón Uninstall (icono de papelera) | el origen es `Installed`; con `Package` no hay botón, solo la orden `sudo apt remove lumen` (`APT_REMOVE`) | `SetupScreen::actions`, `handle(AskUninstall)` |
| PreguntandoDesinstalar | Normal | Cancel | — | `handle(CancelUninstall)` |
| PreguntandoDesinstalar | Normal | Uninstall (nota «Lumen was uninstalled; your settings stay.») | la copia en marcha **no** es la instalada; se vuelve a leer la máquina | `handle(Uninstall)`, `reload` |
| PreguntandoDesinstalar | Normal | Uninstall con error | la nota es `Failed` con los errores; se vuelve a leer lo que la máquina tiene | `handle(Uninstall)` |
| PreguntandoDesinstalar | Desinstalada | Uninstall correcto | `running_it` era `true`; nota «Lumen was uninstalled; your settings stay. Close Lumen to finish.»; los interruptores se desactivan (`off`) y solo queda «Close Lumen» | `handle(Uninstall)`, `SetupScreen::switches`, `actions` |
| Desinstalada | (cierra) | «Close Lumen» | `Outcome::Close` → `ViewportCommand::Close` | `LumenApp::finish_setup` |
| Normal | (vuelve a la lista) | botón Back, o Escape | Escape solo si la pantalla no está desinstalada y ningún control tiene el foco | `SetupScreen::show`, `Outcome::Back`, `LumenApp::finish_setup` |
| Normal | (vuelve a la lista) | botón de carpeta junto a «Installed Path:» | `Outcome::OpenFolder(dir)` cierra Setup y navega a esa carpeta (`navigate`) | `handle(OpenFolder)`, `finish_setup` |

El texto de la nota (`Note::Done` o `Note::Failed`) se conserva entre lecturas: `reload` toma la nota y la devuelve a la pantalla nueva. Tras Modify, tanto con éxito como con fallo, se vuelve a leer, de modo que los interruptores muestran lo que la máquina **tiene**, no lo que se pidió. Tras un Install fallido sobre `NotInstalled`, se conservan lo escrito y lo elegido (`(self.dir, self.want) = (typed, want)`).

## Botón de actualizar (`Update`)

El botón «Install this copy (v{0}) over v{1}» solo existe con `Origin::Installed { running_it: false }`.

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Busy: pulsar (sin retencion)
    Busy --> Busy: pasan 0,25 s, se envia Install una vez
    Busy --> Done: Install correcto
    Busy --> Idle: Install con error
    Idle --> Done: pulsar con retencion y script copiado
    Done --> Idle: retencion, pasan 2,5 s
    Done --> [*]: sin retencion se queda hasta cerrar Setup
```

| De | A | Disparador | Guarda | Código |
|---|---|---|---|---|
| Idle | Busy | pulsar | `press_update`: solo si está en `Idle`; con retención no gira: envía `SetupEvent::Install` de inmediato | `SetupScreen::press_update` |
| Busy | Busy | cada fotograma | pasados `SPIN_LEAD` (0,25 s) y `sent == false`, `tick` envía `Install` y marca `sent` | `SetupScreen::tick` |
| Busy | Done | `handle(Install)` | `system.install` correcto y `updating()` | `SetupScreen::handle` |
| Busy | Idle | `handle(Install)` | `system.install` devuelve error (nota `Failed`) | `SetupScreen::handle` |
| Idle | Done | `handle(Install)` retenido | `system.install_script` correcto y `updating()`; el script queda en `copy` | `SetupScreen::handle` |
| Done | Idle | `tick` | solo con retención y pasados `COPIED_FOR` (2,5 s) desde el primer fotograma que lo dibujó | `SetupScreen::tick` |

Las etiquetas del botón son «Installing…», «Installed: reopen Lumen» (sin retención) o «Script copied» (con retención), y el ancho del botón lo fija la más ancha de las tres (`update_button`).

## Actualización (`update::Status`, Linux)

Vive en `Updater`, dentro de `LumenApp`, no en la pantalla: sobrevive a salir de Setup y volver.

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Checking: Check for updates, o al arrancar si esta activado
    Checking --> UpToDate: no hay una version mayor
    Checking --> Available: hay una version mayor
    Checking --> Idle: fallo (nota, salvo al arrancar)
    UpToDate --> Checking: volver a pulsar
    Available --> Downloading: Update to vX
    Downloading --> Installing: SHA-256 correcto
    Downloading --> Available: fallo
    Installing --> Ready: binario preparado
    Installing --> Available: fallo
    Ready --> [*]: sin copias ni movimientos, cambiar y reiniciar
    Ready --> Ready: fallo una operacion con archivos, esperar a Restart to update
    Ready --> Available: desinstalar, o no se pudo cambiar (o el binario ya no es el de la ventana)
```

## Servicio `org.freedesktop.FileManager1` (Linux)

Es un proceso aparte: `lumen --file-manager1` lo arranca D-Bus cuando alguien pide el nombre y el archivo `.service` que escribió «Set as default» manda a Lumen.

```mermaid
stateDiagram-v2
    [*] --> Arrancando: D-Bus ejecuta lumen --file-manager1
    Arrancando --> Fallido: no hay bus de sesion, o otro gestor tiene el nombre
    Arrancando --> Sirviendo: nombre y objeto registrados
    Sirviendo --> Sirviendo: ShowFolders, ShowItems o ShowItemProperties
    Sirviendo --> Saliendo: 10 s sin llamadas
    Fallido --> [*]: salida con codigo 1
    Saliendo --> [*]
```

| De | A | Disparador | Guarda | Código |
|---|---|---|---|---|
| Arrancando | Sirviendo | `serve` | `replace_existing_names(false)`: un gestor que ya tiene el nombre lo conserva | `file_manager1::serve` |
| Arrancando | Fallido | `serve` devuelve error | `main` imprime «[lumen] …» y sale con código 1 | `src/main.rs:main` |
| Sirviendo | Sirviendo | una llamada D-Bus | `FileManager1::start` actualiza `last_call` y lanza una ventana (`std::process::Command`) por cada `Launch`, hasta `MAX_WINDOWS` (8) por llamada: del resto se ignoran y `[lumen] … N skipped` lo cuenta en stderr. Solo la primera ventana recibe `DESKTOP_STARTUP_ID` y `XDG_ACTIVATION_TOKEN` (si hay `startup_id`); las demás, ninguno. Un archivo con nombre no UTF-8 abre su carpeta sin selección (`--select=` es texto) | `FileManager1::start`, `commands`, `show_folders`, `show_items` |
| Sirviendo | Saliendo | pasan `IDLE` (10 s) desde la última llamada y no hay ninguna en curso | el bucle revisa cada segundo; antes de salir suelta el nombre (el bus ya no le manda llamadas nuevas), escucha `DRAIN` (500 ms) y solo sale si no llegó ninguna. Si llegó una, vuelve a pedir el nombre (solo con `DoNotQueue`, sin `ReplaceExisting`: nunca se lo quita a otro gestor, aunque este permita reemplazarlo) y sigue sirviendo; si otro ya lo tiene, termina esa llamada y sale sin disputárselo | `serve`, `wait_until_idle` |

## Hallazgos

- **Tras la primera instalación aparece el botón de actualizar con la misma versión.** Después de un Install desde una copia descargada, `reload` lee `Installed { running_it: false }`, y `SetupScreen::updating` es cierto, de modo que la pantalla ofrece «Install this copy (vX) over vX» aunque las dos versiones sean iguales. La prueba `a_first_install_leaves_the_update_button_alone` solo comprueba que `Update` queda en `Idle`. > Inferred: es consecuencia de no comparar versiones (ver pregunta abierta de la [README](README.md)); Angelbyte96 debe confirmar si es lo que se quiere.
- **«Right-click entries» en Windows solo lee una de las tres claves.** `Windows::read_at` da `right_click` mirando únicamente `Directory\shell\OpenInLumen` (`right_click_keys()[0]`), mientras `set_right_click` escribe también `Directory\Background\shell` y `Drive\shell`. Si alguien borra a mano la clave de fondo o la de unidades, el interruptor se sigue leyendo como activo. > Inferred: es una simplificación deliberada de la lectura, no una regla; Angelbyte96 debe confirmar.
- **Uninstall no es transaccional.** `Linux::uninstall` y `Windows::uninstall` empiezan por `apply(Switches::default())?`; si algún interruptor falla al apagarse, el error corta antes de borrar nada más, pero los interruptores que sí se apagaron ya quedaron apagados. La pantalla vuelve a leer la máquina y muestra lo que queda (`handle(Uninstall)`). > Inferred: es el comportamiento buscado (no dejar a medias archivos de Lumen), pero conviene confirmarlo.
- **La retención vive en la pantalla, no en `System`.** `INSTALL_HELD` solo la consultan `LumenApp::install_held` y `SetupScreen::held`; `Windows::install` y `Windows::apply` siguen escribiendo en el registro si alguien las llama (las pruebas de `src/setup/windows.rs` las usan). Concuerda con el [ADR 0003](../../adr/0003-windows-setup-emits-powershell-script.md): hoy el único llamador es la pantalla.
- **Un registro obsoleto se ignora sin avisar.** Si la carpeta anotada en `install` ya no contiene el binario, `origin()` devuelve `NotInstalled` y el archivo `install` queda sin tocar hasta el próximo Install.
