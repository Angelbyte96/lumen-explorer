---
title: Operaciones de archivos
owner: Angelbyte96
sources:
  - src/fs/ops.rs
  - src/fs/transfer.rs
  - src/clipboard.rs
  - src/recycle_bin.rs
  - src/apps.rs
  - src/tailscale.rs
  - src/open_here.rs
  - src/menu.rs
  - src/ui/confirm.rs
  - src/ui/context_menu.rs
  - src/ui/recycle_view.rs
  - src/app.rs
  - src/app/**
verified: db68506
status: current
---

# Operaciones de archivos

Todo lo que modifica o abre entradas del sistema de archivos a pedido del usuario: copiar, cortar y pegar (con progreso y cancelación), mandar a la papelera, borrar de forma definitiva, renombrar, crear carpetas y archivos, abrir (con la aplicación por defecto o con otra), y gestionar la papelera (vaciarla en Linux; restaurar y borrar entradas de la Papelera de reciclaje en Windows). Lo usa cualquier persona que trabaje en la lista de archivos de Lumen, por teclado o por el menú contextual.

Casos de uso principales:

- Pegar (Ctrl+V) entradas copiadas o cortadas en Lumen o en otra app (el portapapeles se comparte con el del sistema, `clipboard::Board`); cada entrada corre como un trabajo en segundo plano y un nombre ya ocupado se consulta antes de reemplazarlo (`LumenApp::next_paste`).
- Soltar entradas arrastradas sobre una carpeta: se ejecuta como un pegado sin tocar el portapapeles (`LumenApp::drop_into`; el gesto de arrastre se documenta en [drag-and-drop](../drag-and-drop/README.md)).
- Eliminar con Delete (a la papelera, tras confirmar) o con Shift+Delete (definitivo, tras confirmar) (`LumenApp::ask_trash`, `ask_delete_forever`).
- Renombrar en el lugar con F2, y crear carpeta o archivo nuevo desde el menú New (`fs::ops::rename`, `create_folder`, `create_file`).
- Abrir un archivo con su aplicación por defecto (Enter) o con otra desde "Open With" (Linux) (`fs::ops::open_with_default_app`, `apps::open_with`).
- Enviar los archivos seleccionados a un dispositivo de la tailnet con "Send with Tailscale" (Linux, Taildrop) (`tailscale::Tailscale`).
- Vaciar la papelera, y en Windows restaurar o purgar entradas de la Papelera de reciclaje (`fs::ops::empty_trash`, `recycle_bin::restore_all`, `purge_all`).

## Componentes (C4 nivel 3)

```mermaid
flowchart TB
    subgraph entrada["Entrada del usuario"]
        input["input.rs: Action y read_confirm"]
        menu["menu.rs: Command y entry_menu"]
        ctxmenu["ui/context_menu.rs: ContextMenu"]
    end
    subgraph app["Estado de la aplicacion (src/app.rs)"]
        lumen["LumenApp: run_command y handle_action"]
        dialog["Dialog y TrashBin"]
        clip["Clip y Batch y Running"]
    end
    subgraph vista["Presentacion"]
        confirm["ui/confirm.rs: show y Subject"]
        status["ui/status_bar.rs: progress_text"]
        recview["ui/recycle_view.rs"]
    end
    subgraph fs["Logica de archivos"]
        ops["fs/ops.rs: trash y rename y empty_trash"]
        transfer["fs/transfer.rs: plan y run y Job"]
        recycle["recycle_bin.rs: restore y purge y Reader"]
        apps["apps.rs y open_here.rs"]
        tailscale["tailscale.rs: Tailscale"]
    end
    input --> lumen
    menu --> ctxmenu --> lumen
    lumen --> dialog --> confirm
    lumen --> clip --> transfer
    transfer -->|"trash al reemplazar"| ops
    lumen --> ops
    lumen --> recycle
    recycle -->|"delete_forever"| ops
    lumen --> apps
    lumen --> tailscale
    transfer -.->|"progreso"| status
    recycle --> recview
    ops -->|"crate trash"| ostrash["Papelera del sistema (externo)"]
    apps -->|"gio launch"| gio["gio y .desktop (externo)"]
    tailscale -->|"status --json y file cp"| tscli["CLI de Tailscale (externo)"]
```

| Componente | Responsabilidad | Código |
|---|---|---|
| `fs::ops` | Primitivas síncronas: `trash` (nunca borra de forma definitiva), `delete_forever`, `rename`, `create_folder`, `create_file`, `validate_name`, `empty_trash`, `trash_count`, `open_with_default_app`, `same_entry`. | `src/fs/ops.rs` |
| `fs::transfer` | Copiar y mover: `plan` decide el destino sin tocar nada, `run` ejecuta, `Job` lo corre en un hilo con progreso y cancelación. | `src/fs/transfer.rs` |
| `recycle_bin` | Lee, restaura y purga la Papelera de reciclaje de Windows (pares `$I`/`$R`); `Reader` la lee en un hilo aparte. | `src/recycle_bin.rs` |
| `clipboard` | `Board`: donde la ventana y el backend del portapapeles del sistema se dejan lo copiado o cortado (`Clip`). | `src/clipboard.rs` |
| `LumenApp` (parte de operaciones) | Orquesta: `Dialog`, `Clip`, `Batch`, `Running`, `start_batch`, `next_paste`, `finish_job`, `answer_dialog`, `remove_all`, `finish_rename`. | `src/app.rs` |
| `ui::confirm` | Diálogo modal sí/no y su tarjeta `Subject` (qué se va a eliminar). | `src/ui/confirm.rs` |
| `ui::context_menu` + `menu` | Menú contextual como datos (`Command`) y su dibujo. En Windows el menú lo completan los ítems del shell (`shell_menu.rs`). | `src/menu.rs`, `src/ui/context_menu.rs` |
| `apps` | "Open With": aplicaciones registradas para el tipo (globs de shared-mime-info, `mimeapps.list`, `mimeinfo.cache`, `.desktop`); lanza con `gio launch`. Solo fuera de Windows. | `src/apps.rs` |
| `tailscale` | "Send with Tailscale": dispositivos que reciben archivos y envío, cada llamada a la CLI en su propio hilo. Solo Linux. | `src/tailscale.rs` |
| `open_here` | Abrir consola y gestor de archivos del sistema en la carpeta actual (nunca Lumen mismo). | `src/open_here.rs` |
| `ui::recycle_view` | Vista de la Papelera de reciclaje (Windows): filas, columnas, orden. | `src/ui/recycle_view.rs` |

## Depende de / usado por

- Usa: la crate `trash` (`Cargo.toml`, `coinit_apartmentthreaded` en Windows) para la papelera del sistema; `gio` y los archivos `.desktop` en Linux; la CLI `tailscale`, opcional, en Linux; `ShellExecuteExW` en Windows; la crate `open` para abrir con la aplicación por defecto fuera de Windows (`fs/ops.rs:open_with_default_app`).
- Usa de otros módulos: `i18n::tr!` para todos los mensajes; `places::in_trash`, `places::in_recycle_bin`, `places::is_marker` para proteger la papelera ([places](../places/README.md)).
- Lo usan: [drag-and-drop](../drag-and-drop/README.md) (`run_drop` llama a `drop_into`), [navigation](../navigation/README.md) (`reload_changed` tras cada operación), [search](../search/README.md) (el índice se marca como desactualizado tras operar, ver `path_popup.mark_stale` en `src/app.rs`), [setup](../setup/README.md) (Open File Explorer evita elegir Lumen).

## Ver también

[Datos](data.md) · [Estados](states.md) · [Flujos](flows.md) · [Previews](../previews/README.md) (la tarjeta de `ui::confirm` reutiliza `ui::preview::plural`) · [Opciones](../options/README.md)
