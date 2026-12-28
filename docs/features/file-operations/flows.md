---
title: Operaciones de archivos — flujos
owner: Angelbyte96
sources:
  - src/fs/ops.rs
  - src/fs/transfer.rs
  - src/recycle_bin.rs
  - src/apps.rs
  - src/open_here.rs
  - src/app.rs
  - src/app/**
verified: db68506
status: current
---

# Flujos

## Pegar con un nombre ya ocupado

Cada entrada del lote corre una a la vez. El hilo de trabajo (`transfer::Job`) envía progreso como mucho cada 50 ms (`PROGRESS_INTERVAL`) y llama a `wake` para repintar.

```mermaid
sequenceDiagram
    autonumber
    actor U as Usuario
    participant App as LumenApp
    participant T as transfer
    participant W as Hilo Job
    participant Ops as ops
    U->>App: Ctrl+V
    App->>App: paste_into, start_batch
    App->>T: plan(origen, destino, modo)
    alt nombre libre
        T-->>App: Plan Ready(destino)
        App->>W: Job::start(replace false)
    else nombre ocupado
        T-->>App: Plan TargetExists(destino)
        App->>App: Dialog Paste (aparcado si otra cosa tiene el teclado)
        App-->>U: Replace o Skip
        alt Enter
            U->>App: Confirm Yes
            App->>W: Job::start(replace true)
            W->>Ops: trash(destino)
        else Esc
            U->>App: Confirm No
            App->>App: next_paste, salta la entrada
        end
    end
    loop cada archivo, bloques de 256 KiB
        W-->>App: JobEvent Progress
        App-->>U: barra de estado con progress_text
    end
    W-->>App: JobEvent Finished(Done, Cancelled o error)
    App->>App: finish_job, next_paste
    App->>App: end_paste, reload_changed
```

Casos fuera del camino feliz, tomados del código:

- **Error o cancelación a mitad de lote.** `finish_job` vacía `batch.queue`: las entradas siguientes no se intentan. La cancelación muestra "Copy cancelled" o "Move cancelled"; el error se muestra en la línea roja (`tab.error_after_load`). Lo ya copiado se queda y el archivo a medias se borra (`Copier::copy_file`).
- **Copiar a la misma carpeta.** `plan` busca el primer nombre libre `copy_name(nombre, n)`: "notes (copy).txt", "notes (copy 2).txt"… y devuelve `Plan::Ready` en vez de preguntar.
- **Cortar y pegar donde ya está.** `Plan::Nothing`; si todas las entradas estaban en su sitio el aviso es `“{0}” is already in this folder` o `These items are already in this folder`.
- **Pegar una carpeta dentro de sí misma** (o dentro de un enlace que apunta a ella): `plan` devuelve error `Cannot paste “{0}” into itself`.
- **Origen desaparecido.** `plan` y `run` fallan con `No longer exists: {0}`.
- **Archivos especiales** (pipes, sockets, dispositivos): `Copier::copy` no los abre y devuelve `Cannot copy {0}: not a regular file, folder or link`; lo copiado antes permanece.
- **Pegar mientras se lee la lista de otra app.** `paste_into` guarda en `waiting_paste` el id de la selección y la carpeta; cuando llega la lista de esa selección, `run_waiting_paste` pega allí (o avisa `Nothing to paste` si no había archivos). Esc o un Ctrl+C / Ctrl+X nuevo lo descartan, y otra selección también (`take_news`, aviso `Paste cancelled: press Ctrl+V again`): nunca pega otra lista.
- **Ctrl+V mantenido.** El pegado de archivos sale de la pulsación de la tecla, no de sus repeticiones (`input::clipboard_actions`); un campo de texto sí repite el texto.
- **Otra operación en curso.** Un segundo pegado o suelta se rechaza con `Another operation is still running` (`refuse_when_busy`).
- **El usuario navega o cambia de pestaña a mitad de un pegado.** `Batch.dest` guarda la carpeta original: el resto sigue yendo allí (tests `navigating_mid_paste_keeps_the_rest_in_the_paste_folder`, `switching_tabs_mid_paste_keeps_the_rest_in_the_paste_folder`).

Ver también [navegación](../navigation/README.md) para cómo se relista la carpeta tras `end_paste`.

## Mover entre discos

```mermaid
sequenceDiagram
    autonumber
    participant W as Hilo Job
    participant FS as Sistema de archivos
    participant Ops as ops
    W->>FS: rename(origen, destino)
    alt mismo disco
        FS-->>W: ok
        W-->>W: Outcome Done, progreso 1 de 1
    else otro disco, CrossesDevices
        FS-->>W: error CrossesDevices
        W->>FS: copia completa con progreso
        alt copia terminada
            W->>Ops: trash(origen)
            Ops-->>W: ok o error
        else cancelada
            W-->>W: Outcome Cancelled, el origen se queda
        end
    end
```

Detalles en `fs/transfer.rs`: `run` rechaza `Move` sin `replace` si el destino apareció después de `plan` (`rename` lo reemplazaría en silencio); en Windows, `rename` reintenta mientras un programa tenga abierto un archivo de la carpeta (antivirus, indexador), hasta unos 10 intentos separados por 100 ms, y se detiene si se cancela.

## Eliminar (papelera o definitivo)

```mermaid
sequenceDiagram
    autonumber
    actor U as Usuario
    participant App as LumenApp
    participant C as ui confirm
    participant Ops as ops
    participant OS as Papelera del sistema
    U->>App: Delete o Shift+Delete
    App->>App: removable_selection
    alt vacia o dentro de la papelera
        App-->>U: nada o error This is already in the trash
    else valida
        App->>C: Dialog Trash o Delete con Subject
        C-->>U: tarjeta con tipo, tamano, fecha
        alt Enter
            U->>App: Confirm Yes
            loop cada ruta, en orden
                App->>Ops: trash(ruta) o delete_forever(ruta)
                Ops->>OS: trash::delete (solo trash)
                OS-->>Ops: ok o error
            end
            App->>App: reload_changed(select)
        else Esc o clic fuera
            U->>App: Confirm No
        end
    end
```

- `ops::trash` nunca borra de forma definitiva; devuelve `No longer exists: {0}` si la ruta ya no existe y `Cannot move {0} to trash: {1}` si la crate `trash` falla.
- `ops::delete_forever` usa `symlink_metadata`: un enlace se borra a sí mismo, nunca a lo que apunta; una carpeta se borra entera con `remove_dir_all`.
- **Fallo a mitad:** `remove_all` se detiene en el primer error, guarda el mensaje en `tab.error_after_load` y relista seleccionando la entrada que falló. Las anteriores ya fueron eliminadas.
- La tarjeta (`ui::confirm::Subject`) muestra tipo, dimensiones (solo imágenes, leídas de la cabecera con `image::ImageReader::into_dimensions`), tamaño y fecha para una entrada, o el conteo y hasta 3 nombres ("… and N more") para varias; el tamaño de varias solo se suma si no hay carpetas (`Subject::many`).

## Renombrar y reemplazar

```mermaid
sequenceDiagram
    autonumber
    actor U as Usuario
    participant App as LumenApp
    participant Ops as ops
    U->>App: F2, escribe, Enter
    App->>Ops: rename(ruta, nombre, replace false)
    Ops->>Ops: validate_name
    alt nombre invalido
        Ops-->>App: Err con motivo
        App-->>U: el campo sigue abierto
    else igual al actual
        Ops-->>App: Renamed Unchanged
    else nombre ocupado
        Ops-->>App: Renamed TargetExists
        App-->>U: Dialog Replace
        U->>App: Enter
        App->>Ops: rename(ruta, nombre, replace true)
        Ops->>Ops: trash(destino) y luego std fs rename
        Ops-->>App: Renamed To(ruta nueva)
    else libre
        Ops-->>App: Renamed To(ruta nueva)
    end
    App->>App: reload_changed, selecciona la ruta nueva
```

`ops::rename` reconoce un cambio solo de mayúsculas sobre sistemas insensibles (`is_case_change_of_same_entry` con `same_entry`, p. ej. vfat/exFAT o NTFS) para no mandar a la papelera lo que se está renombrando. Un nombre no UTF-8 enviado "tal como se muestra" cuenta como sin cambio (la lista lo muestra con pérdida, `to_string_lossy`).

Crear: `ops::create_folder` prueba "New Folder", "New Folder 2"… con `create_dir` (sin carrera entre comprobar y crear); `ops::create_file` hace lo mismo con `create_new` y numera "Report 2.odt" antes de la extensión cuando viene de una plantilla (`~/Templates` o su nombre traducido, `places::templates_dir`). Tras crear, `LumenApp::new_folder` / `new_file` dejan al usuario editando el nombre (`rename_after_load`).

## Vaciar la papelera (Linux) y gestionar la Papelera de reciclaje (Windows)

```mermaid
sequenceDiagram
    autonumber
    actor U as Usuario
    participant App as LumenApp
    participant Ops as ops
    participant R as recycle_bin
    U->>App: Empty Trash
    App->>App: ask_empty_trash
    alt papelera vacia o no esta en pantalla
        App-->>U: nada
    else hay entradas
        App-->>U: Dialog EmptyTrash con count
        U->>App: Enter
        alt Linux, TrashBin Trash
            App->>Ops: empty_trash(Trash files)
            Ops->>Ops: delete_forever de cada entrada
            Ops->>Ops: borra info trashinfo huerfanos y directorysizes
            Ops-->>App: Done con count y primer error
        else Windows, TrashBin Recycled
            App->>R: purge_all(items)
            R-->>App: Done
        end
        App->>App: reload o forget_recycled
    end
```

- `ops::empty_trash` rechaza una carpeta que no sea `Trash/files` (o sea un enlace) con `Not a trash folder: {0}`; un fallo no detiene el resto y se reporta el primero. Un `.trashinfo` cuya entrada no se pudo borrar se conserva para poder restaurarla.
- En Windows, la lectura de `$Recycle.Bin\<SID>` corre en un hilo (`recycle_bin::Reader`) cada vez que la vista se abre o se vuelve a pulsar su lugar (`LumenApp::poll_recycle`); las unidades de red se omiten (`recycle_roots`).
- **Restaurar:** `restore_picked` llama a `recycle_bin::restore_all`; se avisa "1 item restored" o "{0} items restored" (`restored_notice`) y los errores van a la línea roja.

## Abrir

```mermaid
sequenceDiagram
    autonumber
    actor U as Usuario
    participant App as LumenApp
    participant Ops as ops
    participant Apps as apps
    participant Sys as Sistema
    U->>App: Enter sobre un archivo
    App->>Ops: open_with_default_app(ruta)
    Ops->>Sys: open that_detached (Linux) o ShellExecuteExW (Windows)
    Sys-->>Ops: ok o error
    Ops-->>App: Err Cannot open ruta
    U->>App: Open With, una aplicacion
    App->>Apps: open_with(app, ruta)
    Apps->>Sys: gio launch archivo-desktop ruta
```

- En Windows `open_with_default_app` no usa la crate `open` (pasa por PowerShell y pregunta por cada archivo descargado): usa `ShellExecuteExW` sin verbo, y salta la comprobación de zona (`SEE_MASK_NOZONECHECKS`) solo cuando `AssocIsDangerous` dice que el tipo es seguro (`skip_zone_check`). Si el usuario cancela el aviso de seguridad (`ERROR_CANCELLED`, 1223) no se muestra error (`open_failure`).
- Las aplicaciones de "Open With" se leen sin ejecutar nada (`apps::apps_for`): globs2 → tipo MIME → alias y subclases → `mimeapps.list` y `mimeinfo.cache` → archivos `.desktop`; el primer directorio de datos con el `.desktop` decide, y dos instalaciones con el mismo nombre quedan como una (`apps_for`).
- `open_here::file_manager` salta `lumen.desktop` y las aplicaciones cuyo `.desktop` no lista `FileManager` en `Categories` (`apps::is_file_manager`; un editor como VS Code no cuenta), para no abrirse a sí mismo cuando Lumen es el gestor por defecto ([setup](../setup/README.md)).

## Enviar por Tailscale (Linux)

```mermaid
sequenceDiagram
    autonumber
    actor U as Usuario
    participant App as LumenApp
    participant Ts as tailscale (hilos)
    participant Cli as CLI tailscale
    U->>App: Clic derecho sobre archivos
    App->>Ts: ask()
    App-->>U: Menu, con los ultimos dispositivos conocidos
    Ts->>Cli: status --json
    Cli-->>Ts: JSON
    Ts-->>App: poll_devices, el menu abierto se actualiza
    U->>App: Send with Tailscale, un dispositivo
    App->>Ts: send(archivos, dispositivo)
    Ts->>Cli: file cp --update-interval=0 -- archivos IP:
    Cli-->>Ts: codigo de salida y stderr
    Ts-->>App: poll_sent, aviso Sent to o linea roja
```

- El menú nunca espera a Tailscale: se abre con la última lista (la primera se pide al arrancar) y la respuesta (hasta 5 s, `STATUS_TIMEOUT`) lo actualiza. El submenú va al final para no mover otras líneas; si junto al borde inferior de la ventana las movería, aparece o se quita recién en el próximo menú (`ContextMenu::set_send_items`). Tampoco cambia mientras está desplegado o hay una búsqueda (`Menu::set_send_items`), así un clic no cae en otro dispositivo.
- Solo se ofrecen los dispositivos con `TaildropTarget` 1 (disponible) o 5 (sin conexión, deshabilitado); el resto de los valores son motivos por los que no reciben (`ipnstate.TaildropTargetStatus` en el código de Tailscale). Tailscale mira la conexión antes que el dueño y el sistema, así que los de otro usuario y los tvOS sin conexión también dan 5 y se descartan aparte (`devices`).
- No hay submenú si Tailscale falta, no está en `Running` o no hay dispositivos, ni con una carpeta en la selección (`menu::send_items`): `tailscale file cp` no las admite.
- Se envía lo que estaba seleccionado al abrir el menú (`LumenApp::menu_entries`), aunque la carpeta cambie mientras tanto: si un archivo ya no está, falla con el error de Tailscale.
- Los archivos van como argumentos sueltos, sin shell, después de `--`; una ruta relativa lleva `./` delante, porque un `-` solo sería la entrada estándar (`send_args`).
- Mientras dura un envío se ve "Sending to …" (`LumenApp::notice_line`); otro aviso lo tapa solo mientras está en pantalla. Pedir otra vez los mismos archivos al mismo dispositivo no inicia nada hasta que termine (`Tailscale::send`). No hay límite de tiempo ni forma de cancelarlo.
- Si falla, la línea roja muestra lo que Tailscale escribió en stderr, sin sus avisos `# warning:` (`reason`). Con varios archivos Tailscale se detiene en el primero que falla: los anteriores ya se enviaron.
