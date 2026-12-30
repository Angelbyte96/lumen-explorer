---
title: Glosario
owner: Angelbyte96
sources:
  - src/*.rs
  - src/fs/**
  - src/ui/**
  - src/setup/**
  - src/i18n/**
  - vendor/egui-winit/**
  - Cargo.toml
verified: db68506
status: current
---

# Glosario

Los términos con los que Lumen nombra lo que hace, en orden alfabético. La columna **En el código** da el archivo y el símbolo reales; los identificadores ingleses se dejan tal cual aparecen en el código. La columna **Documento** enlaza el documento que define el término: el resto de documentos enlazan aquí en vez de repetir la explicación (una sola idea, en un solo sitio).

| Término | Significado | No confundir con | En el código | Documento |
|---|---|---|---|---|
| Actualización preparada (Staged) | El binario nuevo, ya verificado, junto al instalado y a la espera de cambiarse por él al reiniciar | Install this copy over, que instala la copia en marcha | `src/setup/update.rs:Staged`, `Updater` | [Lumen Setup](features/setup/README.md) |
| Ajustes (Config) | Archivo de texto `key = value` con todo lo que Lumen recuerda entre ejecuciones: `~/.config/lumen/config` en Linux, `%APPDATA%\lumen\config` en Windows | Ubicación de ajustes, que es su ruta | `src/config.rs:Config` | [Opciones](features/options/README.md) |
| Appearance | Lo que decide cómo se ve la interfaz: escala, espaciado, esquinas, animaciones, ayudas emergentes, familias de fuentes y disposición del inspector | Behavior, que decide cómo se comporta | `src/appearance.rs:Appearance` | [Opciones](features/options/README.md) |
| Behavior | Lo que decide cómo se comporta la interfaz: desplazamiento, tecla de carácter, qué se abre al arrancar, pestaña nueva, idioma, extensiones y archivos de sistema | Appearance | `src/behavior.rs:Behavior` | [Opciones](features/options/README.md) |
| Bookmark | Carpeta que la persona marcó (Ctrl+D o la estrella) y que aparece en la sección Bookmarks del panel lateral | Marcador, que no es una carpeta real | `src/places.rs:Bookmarks` | [Lugares](features/places/README.md) |
| Borrar definitivamente | Eliminar sin pasar por la papelera; solo con Shift+Delete y tras confirmar | Enviar a la papelera (Delete) | `src/fs/ops.rs:delete_forever`, `app.rs:Dialog::Delete`, `Dialog::Purge` | [Operaciones de archivos](features/file-operations/README.md) |
| Buscar pestañas | Cuadro modal (Ctrl+Shift+A) con las pestañas abiertas para saltar a una | Cambiar de pestaña con Ctrl+Tab | `src/ui/tab_search.rs:TabSearch` | [Búsqueda](features/search/README.md) |
| BY_INSTALLER | Indica que Lumen viene de su instalador, así que Setup no instala ni cambia interruptores; vale `cfg!(windows)` | Instalador de Windows, que es quien instala | `src/setup/mod.rs:BY_INSTALLER` | [Lumen Setup](features/setup/README.md) |
| Catalogue | Familias de fuentes instaladas, leídas una vez por sesión en un hilo aparte | Familias curadas, que solo fijan el orden en que se ofrecen | `src/fonts.rs:Catalogue` | [Opciones](features/options/README.md) |
| Coincidencia por letras en orden | El nombre coincide si contiene las letras escritas en orden, sin distinguir mayúsculas, acentos ni espacios | Coincidencia exacta, que solo decide qué resultado va primero | `src/fs/search.rs:letters`, `spread`, `fold` | [Búsqueda](features/search/README.md) |
| Conteo (Alt+R) | Tamaño, número de carpetas y número de archivos de una carpeta, calculados bajo demanda | El listado de la carpeta, que no suma nada | `src/fs/count.rs:Count`, `Totals` | [Navegación](features/navigation/README.md) |
| Content | Lo que muestra el panel de vista previa: el contenido de una carpeta, texto, una imagen o solo información | Picture, que son los píxeles ya decodificados | `src/fs/preview.rs:Content` | [Previsualizaciones](features/previews/README.md) |
| Control de tamaño de vista (ViewSize) | Posición 0–100 del control deslizante que elige entre Detalles, Árbol, Lista e Iconos | Vista guardada, que recuerda la vista de cada carpeta | `src/ui/view_size.rs:ViewSize` | [Navegación](features/navigation/README.md) |
| Diseño (Layout) | Conjunto de pestañas con nombre, cada una con su carpeta, filtro y Ctrl+E, más la pestaña activa y el tamaño de la ventana | Inspector Layout, que es el lado del panel de vista previa | `src/layouts.rs:Layout`, `LayoutTab` | [Navegación](features/navigation/README.md) |
| Diálogo de confirmación | Modal Enter/Esc que confirma una operación destructiva antes de ejecutarla | Cualquier otro aviso o ayuda emergente | `src/ui/confirm.rs:show`, `input.rs:Confirm`, `app.rs:Dialog` | [Operaciones de archivos](features/file-operations/README.md) |
| DiskClock | Decide cuándo se releen los discos: cada 5 s en Linux y, en Windows, antes si cambian las letras de unidad | Vigilancia, que mira carpetas, no unidades | `src/app.rs:DiskClock` | [Lugares](features/places/README.md) |
| Drag | Rutas que se están arrastrando con el botón primario, en el orden de la lista | Outside, que es un arrastre que viene de otra aplicación | `src/drag.rs:Drag` | [Arrastrar y soltar](features/drag-and-drop/README.md) |
| Entrada protegida | En Windows, entrada oculta y de sistema a la vez | Archivo oculto, que solo tiene el atributo hidden o el punto inicial | `src/fs/entry.rs:Entry.hidden`, `Entry.system`; `Filters::allows` | [Navegación](features/navigation/README.md) |
| Entrada reciclada | Elemento de la Papelera de reciclaje de Windows, con su registro `$I` y su contenido `$R` | Papelera de Linux | `src/recycle_bin.rs:Recycled`, `Info` | [Lugares](features/places/README.md) |
| Familias curadas | Familias de fuentes que cada lista de fuentes ofrece primero (como máximo 10) | Catalogue, que son todas las instaladas | `src/fonts.rs:UI_FAMILIES`, `CURATED_LIMIT` | [Opciones](features/options/README.md) |
| FileManager1 | Servicio D-Bus `org.freedesktop.FileManager1` por el que «Mostrar en carpeta» de otras aplicaciones abre Lumen con el archivo seleccionado | Portal de documentos | `src/file_manager1.rs` | [Lumen Setup](features/setup/README.md) |
| Filtro | Texto escrito en la carpeta que deja visibles solo las filas cuyo nombre contiene todas las palabras | Salto rápido, que busca fuera de la carpeta abierta | `src/app/view.rs:View.filter`, `visible_rows` | [Búsqueda](features/search/README.md) |
| Glass look | Controles y ventanas con marco semitransparente y esquinas más redondas | Palette, que es el juego de colores de un esquema | `src/ui/theme.rs:glass` | [Opciones](features/options/README.md) |
| glow | Backend OpenGL de `eframe`, elegido en lugar de `wgpu` porque el binario es mucho más pequeño | Lumen patch, que es el cambio en `egui-winit` | `Cargo.toml` (`eframe` sin `default-features`, con `glow`) | [ADR 0001](adr/0001-glow-opengl-backend-instead-of-wgpu.md) |
| hand_off | Pasar el arrastre al compositor (Wayland) o a Windows y cerrar el ciclo en la interfaz | Outside, que es el arrastre que llega | `src/ui/dnd.rs:hand_off`, `end_hand_off` | [Arrastrar y soltar](features/drag-and-drop/README.md) |
| Historial | Listas atrás y adelante de cada pestaña, solo en memoria | Recents | `src/app/tabs.rs:History` | [Navegación](features/navigation/README.md) |
| Índice (del salto rápido) | Lista en memoria de todo lo que hay bajo las raíces, rastreada en segundo plano y nunca guardada en disco | Listado, que es la lectura de una carpeta | `src/fs/index.rs:Index` | [Búsqueda](features/search/README.md) |
| Instalador de Windows | El `lumen-vX.Y.Z-windows-x86_64-setup.exe` de Inno Setup que instala, cambia los interruptores y actualiza Lumen para la persona actual | Lumen Setup, que en Windows solo muestra, abre la descarga y desinstala | `packaging/windows/installer.iss` | [ADR 0006](adr/0006-windows-installs-with-inno-setup-installer.md) |
| Interruptores (Switches) | Las cuatro integraciones de Setup: acceso en el escritorio, valor por defecto para carpetas, entradas de clic derecho y `PATH` | Registro de instalación, que apunta dónde y qué versión se instaló | `src/setup/mod.rs:Switches` | [Lumen Setup](features/setup/README.md) |
| Keys | Modificadores de un arrastre: Ctrl copia, Shift mueve, y Ctrl gana si están los dos | mode_for, que decide con ellos qué haría soltar | `src/drag.rs:Keys` | [Arrastrar y soltar](features/drag-and-drop/README.md) |
| Listado (Lister) | Lectura de una carpeta en un hilo aparte; solo cuenta la petición más reciente | Índice | `src/fs/lister.rs:Lister` | [Navegación](features/navigation/README.md) |
| Lumen patch | Único cambio de la copia vendorizada de `egui-winit`: la tecla Menú llega como Mayús+F10 | glow | `vendor/egui-winit/src/lib.rs:menu_key_event` | [ADR 0002](adr/0002-vendored-egui-winit-menu-key-patch.md) |
| Lumen Setup | Pantalla que gestiona la instalación de Lumen para la persona actual y su integración en el escritorio, sin administrador ni `sudo` (en Windows instala el instalador) | Opciones, que son los ajustes de la interfaz | `src/setup/mod.rs`, `src/ui/setup_view.rs` | [Lumen Setup](features/setup/README.md) |
| LUMEN_LOG | Variable de entorno que hace que Lumen imprima en stderr cuánto tarda cada listado | Ajustes | `src/main.rs` | [Configuración](operations/config.md) |
| Marcador (marker) | Fila del panel lateral que no es una carpeta real: This PC, Papelera de reciclaje | Bookmark | `src/places.rs:is_marker` | [Lugares](features/places/README.md) |
| Menú contextual del shell | Menú del shell de Windows (COM) integrado en el menú de Lumen | Menú de carpeta de Lumen | `src/shell_menu.rs` | [Lugares](features/places/README.md) |
| Miniatura | Imagen propia de un archivo, o un fotograma de un vídeo, en las vistas Icons | Panel de vista previa | `src/fs/thumbs.rs:thumbnail`, `src/ui/thumbnails.rs:Thumbnails` | [Previsualizaciones](features/previews/README.md) |
| mode_for | Qué haría soltar sobre una carpeta: copiar, mover o rechazarlo | Keys, que son los modificadores que lo deciden | `src/drag.rs:Drag::mode_for` | [Arrastrar y soltar](features/drag-and-drop/README.md) |
| Modo filtro | Ctrl+F: las letras van al filtro aunque «Character Key Action» diga seleccionar | Select Typed Item | `src/app.rs:filter_mode` | [Búsqueda](features/search/README.md) |
| Mount / Disk | Punto de montaje y su unidad, con uso y tamaño, en la sección Storage | Place, que es una ruta fija del panel | `src/places.rs:Mount`, `Disk` | [Lugares](features/places/README.md) |
| NavKind | Cómo empezó un listado: `New`, `Back`, `Forward` o `Refresh` | Historial, que encadena los listados | `src/app/tabs.rs:NavKind` | [Navegación](features/navigation/README.md) |
| OFFERED | Tipos MIME que Wayland ofrece al soltar fuera de la ventana | Content, que es lo que muestra la vista previa | `src/wayland_dnd.rs:OFFERED` | [Arrastrar y soltar](features/drag-and-drop/README.md) |
| Open With | Submenú con las aplicaciones registradas para el tipo de archivo; solo Linux, vía `gio launch` | Abrir con la aplicación por defecto (Enter) | `src/apps.rs:apps_for`, `menu.rs:Command::OpenWith` | [Operaciones de archivos](features/file-operations/README.md) |
| Send with Tailscale | Submenú que envía los archivos seleccionados a un dispositivo de la tailnet (Taildrop); solo Linux | Recibir archivos, que Lumen no hace | `src/tailscale.rs`, `menu.rs:send_items` | [Operaciones de archivos](features/file-operations/README.md) |
| Opt | Una fila de la ventana Opciones | Prefs, que es la copia de trabajo de toda la ventana | `src/ui/options.rs:Opt` | [Opciones](features/options/README.md) |
| Origen (Origin) | Procedencia de la copia en ejecución: paquete del sistema, instalada por Setup o no instalada | Registro de instalación | `src/setup/mod.rs:Origin` | [Lumen Setup](features/setup/README.md) |
| Outside | Arrastre de otra aplicación que el compositor deja ver mientras el puntero está sobre la ventana (Wayland) | Drag | `src/ui/dnd.rs:Outside` | [Arrastrar y soltar](features/drag-and-drop/README.md) |
| Palette | Colores por rol de un esquema de color | Scheme / Schemes | `src/ui/theme.rs:Palette` | [Opciones](features/options/README.md) |
| Panel de vista previa (inspector) | Panel lateral que abre Space y sigue la entrada seleccionada | Miniatura, que vive en la lista | `src/ui/preview.rs:PreviewPane`, `app.rs:LumenApp.preview_open` | [Previsualizaciones](features/previews/README.md) |
| Papelera | Papelera freedesktop de Linux (`Trash/files`): Delete manda ahí y Lumen nunca borra del todo salvo con Shift+Delete | Papelera de reciclaje, que es la de Windows | `src/fs/ops.rs:trash`, `places.rs:trash_dir`, `app.rs:LumenApp.trash` | [Operaciones de archivos](features/file-operations/README.md) |
| Papelera de reciclaje | Papelera de Windows, con una vista propia que lee `$Recycle.Bin` | Papelera de Linux | `src/recycle_bin.rs`, `places.rs:RECYCLE_BIN`, `src/ui/recycle_view.rs` | [Lugares](features/places/README.md) |
| Peek | Lo que asoma de una carpeta en su miniatura: el primer archivo, solo carpetas o nada | Miniatura de un archivo | `src/fs/thumbs.rs:Peek`, `src/ui/thumbnails.rs:Held` | [Previsualizaciones](features/previews/README.md) |
| Pegado por lotes | Pegado de varias entradas, ejecutadas una por una como trabajos | Plan de pegado | `src/app.rs:Batch`, `start_batch`, `next_paste` | [Operaciones de archivos](features/file-operations/README.md) |
| Pestaña (Tab) | Unidad de trabajo con su carpeta, historial, filtro y selección | Ventana, que contiene las pestañas | `src/app/tabs.rs:Tab` | [Navegación](features/navigation/README.md) |
| Picture | Píxeles RGBA ya decodificados, con su tamaño original | Content | `src/fs/preview.rs:Picture` | [Previsualizaciones](features/previews/README.md) |
| Place | Fila de la sección Places del panel lateral: carpeta personal, descargas y demás rutas fijas | Mount / Disk | `src/places.rs:Place` | [Lugares](features/places/README.md) |
| Plan de pegado | Decisión previa de dónde cae un pegado, calculada sin tocar el disco | Trabajo de transferencia | `src/fs/transfer.rs:Plan` | [Operaciones de archivos](features/file-operations/README.md) |
| Pool de miniaturas | Entre 1 y 4 hilos con una cola de trabajo que se reemplaza en cada fotograma | Previewer, que atiende el panel | `src/fs/thumbs.rs:Pool`, `Queue` | [Previsualizaciones](features/previews/README.md) |
| Portal de documentos | Servicio D-Bus por el que las aplicaciones en sandbox (Flatpak) entregan los archivos que se les arrastran | FileManager1 | `src/portal.rs` | [Arrastrar y soltar](features/drag-and-drop/README.md) |
| Portapapeles de Lumen | Lo que Pegar pega: lo copiado o cortado en Lumen, o los archivos de otra app; se comparte con el portapapeles del sistema | El texto que escribe Copy Path, que reemplaza a los archivos en el portapapeles del sistema | `src/clipboard.rs:Clip`, `Board`, `LumenApp.clipboard` | [Operaciones de archivos](features/file-operations/README.md) |
| Prefs | Copia de trabajo de la ventana Opciones mientras se edita, hasta que se aplica | Ajustes, que es lo ya guardado | `src/ui/options.rs:Prefs` | [Opciones](features/options/README.md) |
| Previewer | Hilo que atiende el panel de vista previa y salta siempre a la petición más nueva | Pool de miniaturas | `src/fs/preview.rs:Previewer` | [Previsualizaciones](features/previews/README.md) |
| Proceso auxiliar SVG | Lumen relanzado con `--lumen-internal-draw-svg` para dibujar un SVG fuera del proceso, con límites de memoria y de tiempo | Panel de vista previa | `src/fs/svg.rs:HELPER_FLAG`, `helper`, `picture` | [Previsualizaciones](features/previews/README.md) |
| Rastreo (crawl) | Recorrido en amplitud y a baja prioridad que llena el índice | Relectura, que solo vuelve a leer lo que cambió | `src/fs/index.rs:crawl`, `Crawler` | [Búsqueda](features/search/README.md) |
| Recents | Las últimas 10 carpetas abiertas, solo en memoria | Historial y Visitas | `src/places.rs:Recents`, `RECENT_LIMIT` | [Lugares](features/places/README.md) |
| Reemplazar | Sustituir un nombre ya ocupado en un pegado o un renombrado; el archivo viejo va a la papelera | Skip | `src/app.rs:Dialog::Replace`, `Dialog::Paste` | [Operaciones de archivos](features/file-operations/README.md) |
| Registro de instalación (Record) | Archivo `install` junto a los ajustes, con `dir=` y `version=` de la copia instalada | Origen | `src/setup/mod.rs:Record`, `record_path` | [Lumen Setup](features/setup/README.md) |
| Relectura (reread) | Vuelve a leer solo las carpetas que cambiaron en la vista plana | Rastreo | `src/fs/flat.rs:reread`, `Refresher` | [Búsqueda](features/search/README.md) |
| Renovación del índice | Nuevo rastreo al abrir el cuadro de ruta si Lumen cambió archivos o si el índice tiene más de 600 s | Rastreo | `src/ui/path_popup.rs:start_or_renew`, `STALE_SECS` | [Búsqueda](features/search/README.md) |
| Salto rápido | Buscar una palabra en el cuadro de ruta (Ctrl+L) sobre el índice de la carpeta personal, los discos y los recursos de red | Filtro, que solo mira la carpeta abierta | `src/ui/path_popup.rs:Jump`, `src/fs/search.rs` | [Búsqueda](features/search/README.md) |
| Scheme / Schemes | Uno de los diez esquemas de color incluidos o un tema de usuario (`Scheme::User`); `Schemes` es la elección: un esquema, o uno por tema del sistema | Palette | `src/ui/theme.rs:Scheme`, `Schemes` | [Opciones](features/options/README.md) |
| select (--select) | Bandera `--select=<nombre>` que abre una carpeta con una entrada ya seleccionada | Salto rápido | `src/app.rs:SELECT` | [Lumen Setup](features/setup/README.md) |
| Select Typed Item | Valor de «Character Key Action» en el que escribir letras selecciona por prefijo en vez de filtrar | Modo filtro | `src/app.rs:type_to_select`, `behavior.rs:CharKey::SelectTypedItem` | [Búsqueda](features/search/README.md) |
| SERVICE_MARK | Primera línea que marca como propio de Lumen el archivo `.service` de FileManager1 | Registro de instalación | `src/setup/linux.rs:SERVICE_MARK` | [Lumen Setup](features/setup/README.md) |
| Sesión restaurada (--restore) | Reapertura de las pestañas de la última ventana al arrancar; lo que decide Behavior | Recents | `src/app.rs:Start::Restore`, `restore_tabs` | [Opciones](features/options/README.md) |
| Skip | Esc ante un nombre ya ocupado: salta esa entrada y sigue con el resto del lote | Reemplazar | `src/app.rs:Dialog::no_label` | [Operaciones de archivos](features/file-operations/README.md) |
| Subject | Tarjeta del diálogo de confirmación con icono, nombre y datos de lo que se va a eliminar | El diálogo de confirmación entero | `src/ui/confirm.rs:Subject` | [Operaciones de archivos](features/file-operations/README.md) |
| System (Setup) | Contrato que cada plataforma implementa para instalar, aplicar interruptores y desinstalar | Origen | `src/setup/mod.rs:System` | [Lumen Setup](features/setup/README.md) |
| tr! / Language | Texto en inglés en el código que se traduce por catálogo; el idioma en uso es `Language` (Sistema, English, Español) | Ajustes, donde el idioma se guarda | `src/i18n/mod.rs:tr`, `Language` | [Opciones](features/options/README.md) |
| Trabajo (Job) de transferencia | Copia o movimiento en un hilo, con progreso y cancelación | Plan de pegado | `src/fs/transfer.rs:Job`, `Running` | [Operaciones de archivos](features/file-operations/README.md) |
| Ubicación de ajustes (Location) | Ruta del archivo de ajustes; en Windows mueve una vez el archivo antiguo | Ajustes | `src/config.rs:Location` | [Opciones](features/options/README.md) |
| Vigilancia (Watcher, News) | Avisos del sistema de archivos que hacen que la carpeta abierta se relea sola | Relectura | `src/fs/watch.rs:Watcher`, `News` | [Navegación](features/navigation/README.md) |
| Visitas | Puntuación de las carpetas visitadas: cada visita suma uno y decae a la mitad cada 14 días, hasta 200 carpetas | Recents | `src/places.rs:Visits`, `VISIT_HALF_LIFE`, `VISIT_LIMIT` | [Lugares](features/places/README.md) |
| Vista Árbol | Vista que muestra el contenido de una carpeta sin entrar en ella | Vista plana | `src/ui/tree.rs:Tree` | [Navegación](features/navigation/README.md) |
| Vista guardada (regla) | Vista y orden guardados de una carpeta, sola (`Folder`) o junto con sus subcarpetas (`Tree`) | Control de tamaño de vista | `src/folder_views.rs:Rule`, `Scope` | [Navegación](features/navigation/README.md) |
| Vista plana (Toggle Subfolders) | Ctrl+E: una sola lista con todo lo que hay bajo las carpetas, hasta el fondo | Vista Árbol | `src/app/view.rs:View.flat`, `src/fs/flat.rs:walk` | [Búsqueda](features/search/README.md) |

## Open questions

- Ninguna: cada fila se comprobó contra el símbolo que cita.
