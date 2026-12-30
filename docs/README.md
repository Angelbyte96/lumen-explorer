# Lumen — documentación

Lumen es un explorador de archivos de escritorio, rápido, ligero y pensado para el teclado, escrito en Rust con eframe/egui (`Cargo.toml`: `description`). Corre en Linux (Wayland y X11) y en Windows 10/11, y lo usa una sola persona sobre su propio equipo: no tiene servidor, cuenta de usuario ni telemetría, y solo busca actualizaciones, en Linux, cuando se le pide (`README.md`).

## Empezar aquí

- [Ejecutarlo en local](operations/local-setup.md): requisitos y `cargo run` en menos de 15 minutos.
- [Glosario](glossary.md): los términos propios de Lumen, con el símbolo del código que los nombra.
- [Contexto del sistema](architecture/c4-context.md): qué es Lumen, quién lo usa y con qué habla. Es también el nivel C4 de contenedores, porque Lumen es un solo desplegable (ver [más abajo](#lo-que-no-existe-en-docs-y-por-qué)).

## Sistema

| Documento | Qué contiene |
|---|---|
| [Contexto del sistema](architecture/c4-context.md) | C4 nivel 1: la persona usuaria, el sistema de archivos, el escritorio (D-Bus, portal, shell de Windows) y el porqué de que no haya nivel 2 |
| [Despliegue](architecture/deployment.md) | Compilación en GitHub Actions y publicación de binarios descargables; no hay servidores ni entornos de servicio |
| [Requisitos no funcionales](architecture/nfr.md) | Objetivos (casi todos `TBD`), plataformas soportadas y límites de diseño medidos en el código |
| [Puesta en marcha local](operations/local-setup.md) | Requisitos previos, compilación, pruebas y problemas frecuentes |
| [Configuración](operations/config.md) | Banderas de línea de comandos, variables de entorno y archivo de ajustes: valor por defecto y efecto de cada una |
| [Publicación y reversión](operations/deploy-and-rollback.md) | Cómo se publica una versión, cómo se verifica el artefacto y cómo se retira |
| [Modelo de amenazas](security/threat-model.md) | STRIDE por cada límite de confianza: archivos, arrastrar y soltar, D-Bus, decodificadores, Setup, shell de Windows y cadena de suministro |

## Funcionalidades

| Funcionalidad | Qué hace |
|---|---|
| [Navegación](features/navigation/README.md) | Listar la carpeta abierta, moverse por carpetas e historial, pestañas, vistas y orden, vigilancia del disco y conteo bajo demanda |
| [Búsqueda](features/search/README.md) | Salto rápido (Ctrl+L) sobre un índice en memoria, filtro de la carpeta, vista plana (Ctrl+E) y buscar pestañas |
| [Operaciones de archivos](features/file-operations/README.md) | Copiar, cortar, pegar con progreso y cancelación, papelera, borrado definitivo, renombrar, crear, abrir y gestionar la papelera |
| [Previsualizaciones](features/previews/README.md) | Panel de vista previa (Space) y miniaturas de imágenes, vídeos, PDF, HEIC y SVG, leídos fuera del hilo de la interfaz |
| [Arrastrar y soltar](features/drag-and-drop/README.md) | Arrastrar dentro de Lumen, recibir arrastres de otras aplicaciones (Wayland) y entregarlos fuera (Wayland y Windows) |
| [Lumen Setup](features/setup/README.md) | Instalación para la persona actual sin administrador (en Windows, con el instalador), los cuatro interruptores y FileManager1 |
| [Opciones](features/options/README.md) | La ventana Opciones, el archivo `config` que lo guarda todo y el catálogo de traducciones al español. Para usar tus colores: [temas de usuario](features/options/user-themes.md). Para cambiar las teclas: [atajos de teclado](features/options/shortcuts.md). Para añadir un esquema al código: [guía y prompt](features/options/new-scheme.md) |
| [Lugares](features/places/README.md) | Panel lateral (Bookmarks, Places, Storage, Recents), This PC, la vista Recycle Bin de Windows y las puntuaciones de visita |

Cada funcionalidad tiene su README (componentes, C4 nivel 3) y, cuando hay material, `data.md`, `states.md` y `flows.md` en la misma carpeta.

## Decisiones

| ADR | Estado | Decisión |
|---|---|---|
| [0001](adr/0001-glow-opengl-backend-instead-of-wgpu.md) | accepted | Dibujar con `glow` (OpenGL) en lugar de `wgpu`: el binario es mucho más pequeño, a costa de necesitar OpenGL en el sistema |
| [0002](adr/0002-vendored-egui-winit-menu-key-patch.md) | accepted | Mantener una copia vendorizada de `egui-winit` con un solo parche para que la tecla Menú abra el menú contextual (Mayús+F10) |
| [0003](adr/0003-windows-setup-emits-powershell-script.md) | superseded by [0006](adr/0006-windows-installs-with-inno-setup-installer.md) | Mientras el `.exe` no esté firmado, Setup en Windows copia un script de PowerShell en lugar de instalar, porque Defender pone en cuarentena un binario sin firmar que se copia a AppData |
| [0004](adr/0004-keymap-as-action-lines.md) | accepted | Guardar los atajos en un archivo `keymap` propio, una línea por acción, en lugar de JSON o de claves en `config` |
| [0005](adr/0005-linux-self-update-from-github-releases.md) | accepted | En Linux, Lumen se actualiza desde los Releases de GitHub solo a pedido, verificando el SHA-256 que da la API, sin firma |
| [0006](adr/0006-windows-installs-with-inno-setup-installer.md) | accepted | En Windows, instalar, cambiar los interruptores y actualizar se hace con un instalador de Inno Setup por usuario; Lumen Setup solo muestra, abre la descarga y desinstala (desde el 0007, también actualiza) |
| [0007](adr/0007-windows-self-update-renames-the-running-exe.md) | accepted | En Windows, la copia del instalador se actualiza a pedido con las reglas del 0005: baja el `.exe` suelto, renombra el que está en marcha a `.old` y arranca el nuevo directamente |

## Lo que no existe en `docs/` y por qué

Lumen es una aplicación de escritorio local de una sola persona, sin servidor ni cuentas. Por eso la estructura del skill se recorta donde no hay material que documentar:

| Documento | Por qué no está |
|---|---|
| `architecture/c4-containers.md` | Lumen es un único ejecutable y no hay workspace ni más desplegables; el nivel C4 2 cabe en el apartado «Un solo desplegable» de [c4-context.md](architecture/c4-context.md) |
| `api/` | Lumen no ofrece ninguna API; la única que consume es la de Releases de GitHub para actualizarse ([ADR 0005](adr/0005-linux-self-update-from-github-releases.md)) |
| `security/auth.md` | No hay autenticación, roles ni permisos propios: Lumen corre con los permisos de quien lo ejecuta; lo dice [threat-model.md](security/threat-model.md) |
| `security/data-classification.md` | No se tratan datos sensibles más allá de lo que la persona ya tiene en su disco; lo único personal es el archivo de ajustes, tratado en [config.md](operations/config.md) y en el modelo de amenazas |
| `operations/errors.md` | No hay catálogo de códigos de error de un servicio: los fallos se muestran en la lista o en un diálogo, y cada feature los documenta en sus `flows.md` |
| `operations/runbooks/` | No hay servicio que se caiga ni guardia a la que escalar; los problemas de instalación están en [local-setup.md](operations/local-setup.md) y en [deploy-and-rollback.md](operations/deploy-and-rollback.md) |

## Cómo se mantiene al día

Cada documento declara en su front matter qué código describe (`sources`) y en qué commit se comprobó por última vez (`verified`). Cuando el código cambia, ese cambio hace que el documento quede marcado como obsoleto. Ejecuta `/skill:architecture-docs check` para ver qué documentos se han quedado atrás, y `/skill:architecture-docs update` para volver a leer el código y ponerlos al día.
