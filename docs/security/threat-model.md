---
title: Modelo de amenazas (STRIDE)
owner: Angelbyte96
sources:
  - src/file_manager1.rs
  - src/portal.rs
  - src/wayland_dnd.rs
  - src/windows_drag.rs
  - src/drag.rs
  - src/shell_menu.rs
  - src/apps.rs
  - src/tailscale.rs
  - src/open_here.rs
  - src/fs/**
  - src/setup/**
  - src/setup/update.rs
  - packaging/windows/installer.iss
  - src/config.rs
  - src/main.rs
  - .github/workflows/**
  - scripts/**
  - Cargo.toml
verified: db68506
status: current
---

# Modelo de amenazas

Lumen corre con los privilegios de la persona que lo ejecuta y no maneja contraseñas ni tokens; la red solo la usa, a pedido, para actualizarse (sección 11; ver [nfr.md](../architecture/nfr.md), privacidad). El daño posible es por tanto **el que esa persona ya puede hacer**: leer, copiar, mover o borrar sus archivos, abrir programas y cambiar su configuración de usuario. Las amenazas relevantes son que **entrada no confiable** (archivos, nombres, mensajes de otras apps) induzca a Lumen a hacer algo que la persona no pidió, que **Setup** deje el equipo en un estado inseguro, o que un **binario manipulado** llegue a quien descarga Lumen. No hay roles, cuentas ni autenticación propias, por eso no existe `auth.md`.

S Suplantación · T Manipulación (Tampering) · R Repudio · I Divulgación de información · D Denegación de servicio · E Elevación de privilegios.

## Límites de confianza

```mermaid
flowchart LR
    subgraph noconf["Entrada no confiable"]
        arch["Archivos y nombres del disco<br/>y de otras apps"]
        drop["Archivos arrastrados desde otras apps"]
        dbus["Clientes del bus de sesión"]
        rel["Cadena de suministro<br/>(dependencias, CI, descarga)"]
    end
    subgraph lumen["Proceso de Lumen"]
        core["Lumen (UI, listado, copia)"]
        dec["Decodificadores en proceso<br/>image, texto"]
        svg["Ayudante SVG<br/>(proceso hijo, 512 MiB, 10 s)"]
    end
    subgraph ext["Programas externos y del SO"]
        tools["pdftoppm, ffmpeg, heif-thumbnailer"]
        open["Aplicación por defecto<br/>ShellExecute, open, gio"]
        shellx["Extensiones del shell (COM)<br/>solo Windows"]
        portal["Portal de documentos"]
    end
    cfg["Configuración del usuario<br/>HKCU, mimeapps.list, PATH"]
    arch --> core
    drop --> core
    dbus --> core
    core --> dec
    core --> svg
    core --> tools
    core --> open
    core --> shellx
    core --> portal
    core -->|"Setup"| cfg
    rel -->|"binario descargado"| core
```

## 1. Archivos y nombres del sistema de archivos → Lumen

Lo que Lumen lee del disco (nombres, enlaces, contenido para vistas previas) puede venir de otra persona (descargas, medios USB, carpetas compartidas).

| Amenaza (STRIDE) | Ejemplo | Mitigación en el código | Brecha o acción |
|---|---|---|---|
| T | Un enlace simbólico dentro de una carpeta apunta fuera de ella y "Eliminar para siempre" borra el destino | `fs::ops::delete_forever` usa `symlink_metadata` y no sigue enlaces; la copia recrea los enlaces en vez de seguirlos (`src/fs/transfer.rs`: `symlink_metadata`, `read_link`) | Ninguna conocida |
| T | Renombrar a un nombre con `/`, `\0` o `..` sale de la carpeta | `src/fs/ops.rs:validate_name`, `allowed_in_name` (en Windows también `\ : * ? " < > \|` y controles) | No hay tratamiento de nombres reservados de Windows (`CON`, `NUL`…) en `validate_name`: confirmar si importa. TBD (owner: Angelbyte96) |
| T | Vaciar la papelera con una ruta "papelera" falsa borra otra carpeta | `src/fs/ops.rs:empty_trash` rechaza rutas mal escritas, relativas, enlaces y carpetas que no son papelera (pruebas `a_misspelled_or_relative_trash_is_refused`, `a_trash_that_is_a_link_is_not_emptied`, `a_folder_that_is_no_trash_is_not_emptied`) | Ninguna conocida |
| D | FIFO o dispositivo en una carpeta bloquea la lectura | `src/fs/preview.rs:load` responde "Special file: no preview" para lo que no es un archivo regular; la copia informa de los archivos especiales sin abrirlos (`src/fs/transfer.rs`, prueba `special_files_are_reported_not_opened`) | > Inferred: entre `metadata` y `File::open` el archivo podría cambiar a FIFO (carrera) y dejar bloqueado el único hilo de vistas previas (`Previewer::new`). Probabilidad baja; sin mitigación |
| D | Carpeta con millones de entradas o con enlaces cíclicos en una red compartida | `src/fs/index.rs`: carpetas omitidas (`SKIPPED_NAMES`), `SHARE_DEPTH` = 16, solo montajes declarados; `WATCH_LIMIT` en `src/fs/watch.rs` | Ninguna conocida |
| I | Un nombre de archivo con caracteres de control o muy largo confunde lo que se muestra | La interfaz (egui) dibuja el texto; no se interpreta como marcado | > Inferred: sin sanitización específica de nombres al mostrarlos. No revisado en `src/ui/**` |

## 2. Archivos soltados desde otras aplicaciones → Lumen

Entrada: `text/uri-list` en Wayland (`src/wayland_dnd.rs`), en las demás plataformas winit entrega `dropped_files` a egui, pero ningún código de `src/` los lee (ver [hallazgos de drag-and-drop](../features/drag-and-drop/states.md#hallazgos)); y la clave de transferencia del portal.

| Amenaza (STRIDE) | Ejemplo | Mitigación en el código | Brecha o acción |
|---|---|---|---|
| T | Una URI con otra máquina (`file://otrohost/…`) o con un esquema distinto se interpreta como ruta local | `src/wayland_dnd.rs:file_path` solo acepta `file://` con anfitrión vacío o `localhost`; el resto se descarta | Ninguna conocida |
| D | La app de origen envía una lista enorme o sin fin | `src/wayland_dnd.rs:read_list` lee como máximo `MAX_LIST` (4 MiB) y rechaza la lista que llega al tope, para no cortar un nombre a medias | Ninguna conocida |
| T | Soltar rutas elegidas por otra app mueve archivos sin que la persona los vea | `src/drag.rs:Drag::mode_for` rechaza soltar sobre una de las propias entradas o sobre una subcarpeta suya; solo ocurre al soltar el botón | > Inferred: con rutas del mismo disco el modo por defecto es **mover**, también para un arrastre ajeno (`same_disk`). La persona decide al soltar; no hay confirmación adicional |
| D | Un receptor lento deja colgado el hilo de escritura de un arrastre hacia fuera | `WRITE_LIMIT` (10 s) en `src/wayland_dnd.rs` y `CALL_LIMIT` (10 s) en `src/portal.rs` | Ninguna conocida |

## 3. Bus de sesión: `org.freedesktop.FileManager1` (`src/file_manager1.rs`)

Cualquier programa del mismo usuario en el bus de sesión puede llamar a `ShowFolders`, `ShowItems` y `ShowItemProperties`.

| Amenaza (STRIDE) | Ejemplo | Mitigación en el código | Brecha o acción |
|---|---|---|---|
| S | Otra app se hace pasar por el gestor de archivos del sistema, o Lumen reclama el nombre sobre el gestor real | `serve` pide el nombre con `replace_existing_names(false)`: un gestor ya en marcha lo conserva; Setup instala el servicio solo cuando se activa "Set as default" y solo borra su propio archivo (`SERVICE_MARK`); si había otro `.service` de usuario, lo guarda en `…FileManager1.service.lumen-backup` (copia atómica; si es un enlace, copia el enlace sin escribir su destino) y lo devuelve al apagar; al volver a pedir el nombre tras soltarlo usa `DoNotQueue` sin `ReplaceExisting` | Ninguna conocida |
| T | URI mal formada o no local se convierte en una ruta peligrosa | `uri_to_path` exige `file://` local con `/` inicial, decodifica `%XX` y descarta escapes rotos; las rutas resultantes son siempre absolutas, así que no pueden pasar por opciones del programa (`--select=` se añade como argumento aparte en `Launch::args`) | Ninguna conocida |
| D | Un cliente llama en bucle y abre ventanas sin límite | `show_folders` y `show_items` quitan carpetas repetidas dentro de una llamada; el servicio sale tras `IDLE` = 10 s sin llamadas | Una llamada abre como mucho `MAX_WINDOWS` (8) ventanas; el resto se ignora con un aviso en el log. > Inferred: no hay limitación de frecuencia entre llamadas; un cliente del mismo usuario ya puede lanzar procesos por su cuenta, de modo que el impacto es bajo |
| E | El servicio ejecuta algo con más privilegios que el cliente | Corre con el mismo usuario que el cliente; solo lanza `std::env::current_exe()` con argumentos de carpeta | Ninguna conocida |
| I | `DESKTOP_STARTUP_ID` del cliente se propaga al hijo | `FileManager1::start` lo copia a `DESKTOP_STARTUP_ID` y `XDG_ACTIVATION_TOKEN` del primer proceso hijo de la llamada (los demás no lo reciben) | Es solo un identificador de foco; sin acción |

## 4. Portal de documentos (`src/portal.rs`)

Lumen es el cliente: ofrece los archivos de un arrastre hacia fuera a aplicaciones en sandbox.

| Amenaza (STRIDE) | Ejemplo | Mitigación en el código | Brecha o acción |
|---|---|---|---|
| I | La app receptora obtiene más archivos de los arrastrados o puede escribirlos | `start` abre cada archivo con `O_PATH` (el portal solo necesita nombrarlo) y pide `writable = false` y `autostop = true`; las rutas no absolutas se descartan (`open_files`) | Ninguna conocida |
| D | El portal no responde y cuelga el hilo del arrastre | Cada llamada tiene `CALL_LIMIT` (10 s) y un fallo se informa una sola vez por arrastre y no se reintenta (`Transfer::key`) | Ninguna conocida |
| S | La conexión al bus se reutiliza entre arrastres | Una conexión compartida por proceso (`BUS`); se descarta si el bus falla (`CallError::bus_gone`) | Ninguna conocida |

## 5. Decodificadores y herramientas de vista previa (`src/fs/preview.rs`, `svg.rs`, `video.rs`, `heif.rs`, `pdf.rs`)

Archivos hostiles pueden intentar agotar memoria o tiempo, o explotar un decodificador.

| Amenaza (STRIDE) | Ejemplo | Mitigación en el código | Brecha o acción |
|---|---|---|---|
| D | Imagen pequeña que declara dimensiones gigantes | `preview::decode_reader_fit`: límite de reserva `IMAGE_MEMORY_LIMIT` (192 MiB) comprobado contra la cabecera, archivo máximo `IMAGE_LIMIT` (50 MiB), lado máximo 2048 | Los decodificadores `image` corren en el proceso principal, sin aislamiento: un fallo de memoria seguro en Rust no es un aislamiento. Sin mitigación adicional |
| D / E | SVG con filtros, patrones o anidamiento extremos | El SVG se dibuja en un proceso hijo propio (`--lumen-internal-draw-svg`) con 512 MiB de memoria, 10 s, sin volcado de memoria; `nesting` rechaza más de 256 niveles; no se resuelven imágenes enlazadas ni incrustadas; los archivos con filtros se dejan con su icono (`src/fs/svg.rs`) | Los iconos SVG del tema del sistema en Linux se dibujan con el mismo control de anidamiento pero en un hilo con pila de 32 MiB, no en el ayudante (`src/fs/svg.rs:STACK`, `src/ui/file_icons.rs`) |
| D / E | `pdftoppm`, `ffmpeg`, `ffprobe` o `heif-thumbnailer` vulnerables reciben un archivo hostil | Se lanzan como procesos hijo con stdin nulo, stderr descartado y un límite de 10 s tras el cual se matan (`src/fs/preview.rs:run_for`); `ffmpeg` y `heif-thumbnailer` reciben `./`+ruta para que un nombre que empieza por `-` no sea una opción (`video.rs`, `heif.rs`) | `pdftoppm` recibe la ruta tal cual (`src/fs/preview.rs:pdf_page_with`), sin ese prefijo; las rutas del listado son absolutas, así que > Inferred: no es explotable hoy. Los programas se buscan por nombre en el `PATH`; no se fijan sus rutas ni versiones |
| D | Texto enorme o binario | `read_text` lee como máximo 256 KiB y trata como binario lo que tiene NUL o UTF-8 inválido | Ninguna conocida |
| E | En Windows el PDF y los fotogramas los dibuja el SO (`Windows.Data.Pdf`, miniaturas del shell) | Se delega en componentes del sistema (`src/fs/pdf.rs`, `src/fs/video.rs`) | Fuera del control de Lumen; depende de las actualizaciones de Windows |

## 6. Abrir archivos con la aplicación por defecto (`src/fs/ops.rs`, `src/apps.rs`, `src/open_here.rs`)

| Amenaza (STRIDE) | Ejemplo | Mitigación en el código | Brecha o acción |
|---|---|---|---|
| E | Abrir con doble clic un `.exe`, `.bat`… descargado | En Windows `open_with_default_app` usa `ShellExecuteExW` como el Explorador: el aviso de zona se omite solo si `AssocIsDangerous` dice que el tipo es seguro (`skip_zone_check`); un archivo sin extensión, con punto o espacio final o con `:` conserva la comprobación (`assoc_key`) | Ninguna conocida |
| E | En Linux abrir un ejecutable o `.desktop` descargado | `open_with_default_app` delega en el crate `open` (`open::that_detached`) | > Inferred: Lumen no añade una comprobación equivalente a la de Windows; el comportamiento es el del escritorio. TBD (owner: Angelbyte96) |
| E | "Abrir con" ejecuta un `.desktop` de una carpeta controlada por otro | `apps_for` solo lee archivos de las carpetas XDG (`XDG_DATA_HOME`, `XDG_DATA_DIRS`) "sin ejecutar nada"; ejecutar es `gio launch <desktop> <archivo>` (`open_with`) con la ruta como argumento aparte, no por shell | Si un atacante controla `XDG_DATA_DIRS` o una carpeta de aplicaciones del usuario ya tiene el mismo poder que el usuario |
| I / T | "Send with Tailscale" manda un archivo a quien no corresponde, o un nombre se lee como opción | Solo a pedido y a dispositivos que Tailscale acepta como destino; el destino es la IP, no el nombre visible; los archivos van sin shell y tras `--`; el submenú abierto no se reordena (`src/tailscale.rs`, `Menu::set_send_items`) | `tailscale` se resuelve por el `PATH` del propio usuario; sin acción |
| E | Variable `TERMINAL` apunta a un programa del atacante | `open_terminal` prueba `$TERMINAL` primero y lo ejecuta sin shell, con la carpeta como directorio de trabajo | Entorno del propio usuario; sin acción |
| E | En Windows `powershell.exe` o `wt.exe` se resuelven desde la carpeta del `.exe` (descargas) | `open_here.rs:consoles` usa rutas completas desde `%LOCALAPPDATA%` y `%SystemRoot%` (comentario del código) | Ninguna conocida |

## 7. Lumen Setup: escrituras en HKCU, escritorio, PATH y `mimeapps` (`src/setup/**`)

En Linux Setup, y en Windows el instalador (`packaging/windows/installer.iss`), modifican la configuración del usuario, sin administrador ni `sudo`. Un fallo aquí persiste después de cerrar Lumen.

| Amenaza (STRIDE) | Ejemplo | Mitigación en el código | Brecha o acción |
|---|---|---|---|
| T / E | La carpeta de instalación contiene comillas, `$`, `` ` ``, `%` o `;` y rompe el comando guardado en el registro, el `Exec=` del `.desktop`, el servicio D-Bus o el `PATH` | Windows: el instalador rechaza una carpeta con `;` (`FolderProblem`) y Windows no admite `"` en una ruta; Linux: `exec_path` rechaza `"`, `` ` ``, `$`, `\`, `%` y saltos de línea; el script de Nautilus escapa `'` (`nautilus_script`); `install` exige ruta absoluta | Ninguna conocida |
| T | Instalar sobrescribe otro programa llamado `lumen` | En Linux, `check_free` se niega si `lumen` ya existe y no es la propia instalación (registro `install`) o el archivo en ejecución; en Windows, el instalador rechaza una carpeta con un `lumen.exe` que no sea de una instalación de Lumen (`KnownDir`, `FolderProblem`); `set_path` en Linux no pisa un `~/.local/bin/lumen` ajeno | > Inferred: `KnownDir` mira la carpeta, no el contenido: un `lumen.exe` ajeno en una de las dos carpetas por defecto sí se reemplaza |
| T | Al pasar del antiguo script al instalador se cambia un acceso directo que no es de Lumen | Solo se tocan los `.lnk` de los anclados, el escritorio y el Menú Inicio cuyo destino es el `lumen.exe` de la instalación anterior (`IsOldExe`, `RepointLink`) | Ninguna conocida |
| D | Desinstalar con otra ventana de Lumen abierta deja a medias la instalación | El desinstalador espera y pide cerrar Lumen antes de quitar nada (`WaitForLumen`) | Un Lumen que se abra justo después de esa comprobación |
| T | "Set as default" quita el valor por defecto de otra aplicación al desactivarlo | Al desactivar solo se borra lo que es de Lumen (`unset_folder` y, en el instalador, `RemoveFolderDefault`, `RemoveRightClick` y `RemoveWinE`; `SERVICE_MARK`, `link_is_ours`) | De otro verbo `open`, el instalador guarda solo el comando y `DelegateExecute` |
| T | Se corrompe `mimeapps.list` o el `PATH` por un fallo a medias | `write_atomic` escribe archivo temporal + renombrado y conserva el modo; el `PATH` de Windows mantiene su tipo y sus `%VARIABLES%` y nunca usa `setx` (`path_with`; en el instalador, `PathChanged` y `SaveUserPath`, que no escribe un `Path` que no pudo leer) | Ninguna conocida |
| E | La instalación de Windows (`%LOCALAPPDATA%\Programs\Lumen\lumen.exe`) queda en una carpeta escribible por el usuario y se registra como valor por defecto de carpetas, `Win+E` y menú contextual | Mismo nivel de privilegio que el usuario (HKCU, sin administrador) | > Inferred: otro proceso del mismo usuario podría sustituir ese `.exe` y heredar esos disparadores. No eleva privilegios, pero da persistencia |
| S / T | La persona descarga y ejecuta un instalador falso o modificado | Setup abre una dirección fija (`https://github.com/Angelbyte96/lumen-explorer/releases/latest`) con `ShellExecuteExW`, sin el crate `open`; el instalador no pide administrador (`PrivilegesRequired=lowest`) | El instalador no está firmado y SmartScreen puede avisar; no se publican sumas ni firmas. Ver [ADR 0006](../adr/0006-windows-installs-with-inno-setup-installer.md) |
| T | Un archivo `install` y una clave de desinstalación modificados hacen que Uninstall inicie otro `.exe` | El registro está en la carpeta de ajustes de la persona | > Inferred: quien puede escribirlo ya puede ejecutar programas con ese mismo usuario; no eleva privilegios |
| R | No queda registro de qué cambió Setup | `install` guarda carpeta y versión (`Record`); los archivos de Lumen llevan marca (`SERVICE_MARK`, "Added by Lumen Setup") | Sin bitácora de cambios; TBD (owner: Angelbyte96) |
| D | Desinstalar el exe en ejecución en Windows | Se mueve a `%TEMP%` en lugar de lanzar un proceso oculto (`park_running`) | Ninguna conocida |

## 8. Menú contextual del shell de Windows, COM (`src/shell_menu.rs`)

Lumen carga las extensiones del shell que el usuario tiene instaladas (7-Zip, PowerRename…) en su propio proceso para leer el menú contextual del sistema.

| Amenaza (STRIDE) | Ejemplo | Mitigación en el código | Brecha o acción |
|---|---|---|---|
| E / D | Una extensión del shell defectuosa o maliciosa se ejecuta dentro de Lumen y lo bloquea o lo compromete | La lectura del menú ocurre en `native` con `IContextMenu` (`src/shell_menu.rs`); las extensiones son del propio usuario | Lumen hereda la confianza (y los fallos) de cualquier extensión instalada; sin aislamiento. Con `panic = "abort"` un fallo en Rust termina el proceso |
| T | Un ítem del shell de nombre engañoso | `command_for` solo mapea a órdenes propias de Lumen los verbos canónicos conocidos (`open`, `cut`, `copy`, `paste`, `delete`, `rename`, `refresh`, `newfolder`); el resto lo ejecuta el shell | Sin acción |
| D | Menús con submenús profundos o iconos enormes | `MAX_DEPTH` = 3 y `MAX_PICTURE` = 64 en `src/shell_menu.rs` (módulo `native`) | Ninguna conocida |

## 9. Cadena de suministro y publicación

| Amenaza (STRIDE) | Ejemplo | Mitigación en el código | Brecha o acción |
|---|---|---|---|
| T | Un binario modificado se publica como oficial | Los archivos se construyen solo en `release.yml` desde el repositorio; el tag debe coincidir con `Cargo.toml` y ser anotado (`scripts/check-release-tag.sh`, `check-annotated-tag.sh`); `--verify-tag` en `gh release create`; un tag nunca se mueve (`README.md`: "Releases") | Los archivos de Linux no están firmados; `SHA256SUMS` viene del mismo origen que ellos y solo detecta una descarga dañada (la actualización usa el `digest` que da la API de GitHub, sección 11); el `.exe` y el instalador de Windows no están firmados (SignPath rechazó la solicitud; `README.md`: "Code signing policy"). |
| T | Dependencia comprometida | `Cargo.lock` está versionado y CI usa `--locked`; `egui-winit` se vendoriza con un único parche documentado (`vendor/egui-winit/LUMEN.md`; ver [ADR 0002](../adr/0002-vendored-egui-winit-menu-key-patch.md)); los decodificadores son Rust puro (`Cargo.toml`, comentarios de `image` y `resvg`); `cargo-deny` busca avisos de RustSec y crates de fuera de crates.io cada semana y al cambiar las dependencias (`.github/workflows/dependencies.yml`, `deny.toml`) | Un aviso nuevo se ve en la ejecución semanal: no bloquea los cambios que no tocan las dependencias |
| T | Una acción de GitHub de terceros cambia bajo la misma etiqueta | `release.yml` fija `permissions: contents: read` y concede escritura solo al job `publish`; `actions/checkout` usa `persist-credentials: false` | Las acciones se referencian por etiqueta móvil, no por SHA (`actions/checkout@v5`, `dtolnay/rust-toolchain@stable`, `Swatinem/rust-cache@v2`, etc.). `windows.yml` no declara `permissions:` y corre en `pull_request` |
| S | Alguien con acceso a la cuenta publica un tag | Un solo mantenedor, según `README.md`: "Code signing policy" | Las reglas de protección de `main` y de tags no están en el repositorio. TBD (owner: Angelbyte96) |
| I | Telemetría o filtración de datos | Sin telemetría; la comprobación de versiones solo a pedido (sección 11) y sin identificadores | GitHub ve la dirección IP y la versión de Lumen |
| E | Defender pone en cuarentena un Lumen sin firmar y la persona lo desactiva | En Windows Lumen no se copia ni crea accesos por sí mismo: instala el instalador (`BY_INSTALLER`) | La prueba con Defender fue inconclusa; ver [ADR 0006](../adr/0006-windows-installs-with-inno-setup-installer.md) |

## 10. Archivo de ajustes local (`src/config.rs`)

| Amenaza (STRIDE) | Ejemplo | Mitigación en el código | Brecha o acción |
|---|---|---|---|
| T | Edición manual o malintencionada del archivo | `Config::parse` ignora claves desconocidas y líneas rotas, aplica rangos (`parse_range`, tope 100 en `view`) y nunca ejecuta valores | Ninguna conocida |
| I | El archivo guarda rutas (marcadores, pestañas, carpetas visitadas) que revelan hábitos | Se escribe con los permisos por defecto del sistema (`Config::save` no cambia el modo) | > Inferred: legible por quien pueda leer la carpeta personal. Sin acción |
| I | `crash.log` guarda el mensaje de un panic, que puede nombrar un archivo o carpeta | Queda en la carpeta de ajustes, no se envía a ningún lado y su tamaño está limitado (`src/crash.rs`); `README.md` pide leerlo antes de adjuntarlo a un reporte | Ninguna conocida |
| D | Archivo ilegible o corrupto impide arrancar | Un error de lectura arranca con valores por defecto y no guarda esa sesión (`config::open`); un byte no UTF-8 solo estropea su línea (`Config::load`) | Ninguna conocida |

## 11. Actualización desde GitHub (`src/setup/update.rs`)

Lo que llega de la red es entrada no confiable y termina siendo el binario que se ejecuta. Ver [ADR 0005](../adr/0005-linux-self-update-from-github-releases.md) y, para Windows, [ADR 0007](../adr/0007-windows-self-update-renames-the-running-exe.md).

| Amenaza (STRIDE) | Ejemplo | Mitigación en el código | Brecha o acción |
|---|---|---|---|
| S | Alguien en la red se hace pasar por GitHub | Solo HTTPS, redirecciones incluidas (`https_only`), con las raíces de `webpki-roots` en Linux y las de Windows (Schannel) en Windows | Un proxy de `HTTPS_PROXY` se respeta, como en otros programas |
| T | La respuesta apunta a otro anfitrión o a otro repositorio | La dirección debe ser exactamente `…/releases/download/<etiqueta>/lumen-v<versión>-linux-x86_64.tar.gz` (en Windows, `…-windows-x86_64.exe`) del repositorio | Ninguna conocida |
| T | El archivo llega dañado o cambiado | SHA-256 igual al `digest` de la API; sin `digest` no se instala | El `digest` viene del mismo origen: una cuenta o un flujo de publicación comprometidos pasan la comprobación. No hay firma |
| T / E | (Linux) El archivo trae enlaces o rutas que escriben fuera | `tar` solo lista y vuelca a su salida `lumen/lumen`, que debe ser un archivo regular; el archivo lo crea Lumen | El `tar` se busca en el `PATH` de la persona |
| D | Descarga o respuesta sin fin, o detenida | Topes de tamaño mientras se lee, límite por lectura y total; todo fuera del hilo de la interfaz | Ninguna conocida |
| T | Un fallo a medias deja Lumen sin binario | Se prepara en `.lumen-update-<pid>-<n>`, una carpeta por descarga, junto al instalado y se renombra al final; el directorio se borra ante cualquier fallo, al cerrar y, si quedó de un proceso muerto, en la siguiente actualización o al desinstalar | Si el proceso muere, el directorio queda hasta entonces. En Windows son dos renombrados: si el segundo falla se deshace el primero; un corte justo entre ambos deja el binario como `lumen.exe.old` |
| D | La versión nueva pasa `--version` pero no puede abrir su ventana | El binario anterior se guarda; si el nuevo no arranca o termina mal en los primeros 10 s, el Lumen que se cierra lo repone y lo abre, y lo dice en pantalla | Una versión que se cuelga, o que falla más tarde, se queda. Si el proceso que mira muere antes, no se repone. En Windows, cerrar la nueva desde el Administrador de tareas en esos 10 s cuenta como fallo |
| T | Una copia en marcha queda a medias al reiniciar | El cambio y el reinicio esperan a que no quede ninguna copia, movimiento ni envío por Tailscale; borrar y enviar a la papelera terminan en el mismo fotograma | Otras ventanas de Lumen ya abiertas siguen con la versión anterior hasta reabrirlas; sus miniaturas SVG siguen funcionando (`src/fs/svg.rs` lanza `/proc/self/exe` en Linux; en Windows, el `.exe` instalado, que ya es el nuevo) |
| T | Una ventana con una oferta antigua vuelve a una versión anterior | Solo se reemplaza el binario si el instalado es el mismo archivo (dispositivo e inodo; en Windows, volumen e índice) que ejecuta la ventana (`/proc/self/exe`; en Windows, el que se leyó al abrirla); si otra ventana o una instalación lo cambió, no se toca y se pide reabrir Lumen | Entre esa comprobación y el renombrado otra ventana podría cambiarlo: son dos llamadas seguidas |
| R | El reinicio oculta el error de una operación | Una copia, movimiento, borrado, renombrado o creación que falla con una actualización en marcha anula el reinicio automático: el error se muestra y la persona reinicia con «Restart to update» | Si la sesión no se puede guardar al cerrar, Lumen reinicia igual y solo lo dice por stderr |

## Open questions

- ¿Existen reglas de protección de ramas y tags en GitHub (revisión obligatoria, tags protegidos)? No se pueden ver desde el repositorio: TBD (owner: Angelbyte96).
- ¿Se fijarán las acciones de CI por SHA? TBD (owner: Angelbyte96).
- ¿Debe `validate_name` rechazar nombres reservados de Windows? TBD (owner: Angelbyte96).
