---
title: Puesta en marcha local
owner: Angelbyte96
sources:
  - Cargo.toml
  - build.rs
  - src/main.rs
  - scripts/**
  - .github/workflows/release.yml
  - README.md
verified: db68506
status: current
---

# Puesta en marcha local

Objetivo: de un clon limpio a Lumen abierto en minutos. Todo el flujo es `cargo`; no hay base de datos ni servicios.

## Requisitos previos

| Requisito | Detalle | Fuente |
|---|---|---|
| Rust | 1.95 o posterior, edición 2024 | `Cargo.toml: rust-version, edition` |
| Linux, ejecución | Una pantalla Wayland o X11 y librerías de OpenGL/EGL, Wayland, X11 y xkbcommon (las que el `.deb` declara como dependencias de carga dinámica: `libegl1`, `libgl1`, `libwayland-client0`, `libwayland-egl1`, `libxkbcommon0`, `libxkbcommon-x11-0`, `libx11-6`, `libx11-xcb1`, `libxcb1`, `libxcursor1`, `libxi6`, `libxrender1`) | `scripts/build-deb.sh` (variable `loaded`) |
| Linux, vistas previas (opcional) | `poppler-utils` (PDF), `ffmpeg` (vídeo), `heif-thumbnailer` (HEIC y AVIF), `libglib2.0-bin` (`gio`, `gdbus`) | `scripts/build-deb.sh` (`Recommends`, `Suggests`); `src/fs/preview.rs`, `src/apps.rs` |
| Linux, "Send with Tailscale" (opcional) | El comando `tailscale` en el `PATH`, con la sesión iniciada. Para probarlo sin Tailscale: `tests/fake-tailscale/` primero en el `PATH` | `src/tailscale.rs` |
| Linux, pruebas | Los paquetes que instala CI: `poppler-utils ffmpeg heif-thumbnailer libheif-plugin-aomdec libheif-plugin-libde265` y, para empaquetar, `dpkg-dev desktop-file-utils` | `.github/workflows/linux.yml` (paso "Install the test tools") y `release.yml` (paso "Install the test and packaging tools") |
| Windows | Cadena MSVC para que `build.rs` incruste el icono; el destino `x86_64-pc-windows-gnu` solo sirve para `cargo check` | `build.rs`; `README.md`: "Windows" |
| Compilar en Linux | Paquetes de desarrollo necesarios para compilar: TBD (owner: Angelbyte96) | — |

## Pasos

```sh
git clone https://github.com/Angelbyte96/lumen-explorer
cd lumen-explorer
cargo run                      # compilación de depuración; abre el directorio actual
cargo run -- /usr/bin          # abre una carpeta concreta
cargo build --release          # binario optimizado en target/release/lumen
LUMEN_LOG=1 cargo run          # imprime en stderr cuánto tarda cada listado
cargo test                     # pruebas unitarias
```

Los comandos de `cargo run`, `cargo build --release`, `LUMEN_LOG=1 cargo run` y `cargo test` vienen de `README.md` ("Build and run"). Las banderas de línea de comandos están en [config.md](config.md).

Para instalar tu propia compilación en el menú de aplicaciones de Linux, sin `sudo` (`README.md`: "Install from source (Linux)"):

```sh
scripts/install-desktop.sh             # compila en release y la instala para tu usuario
scripts/install-desktop.sh --uninstall # la quita
```

Los archivos van a `~/.local/bin/lumen`, `~/.local/share/applications/lumen.desktop` e `~/.local/share/icons/hicolor` (cambiables con `LUMEN_BIN_DIR` y `XDG_DATA_HOME`; ver [config.md](config.md)). Para construir un `.deb` local: `scripts/build-deb.sh target/release/lumen <carpeta>` y comprobarlo con `scripts/test-deb.sh "$(mktemp -d)"`.

Para comprobar que el código compila para Windows desde Linux:

```sh
rustup target add x86_64-pc-windows-gnu
cargo check --target x86_64-pc-windows-gnu --all-targets
```

## Verificar

- `cargo run` abre una ventana sin barra de título del sistema (Lumen dibuja la suya, `src/main.rs: with_decorations(false)`).
- `cargo test` termina en verde. Las pruebas crean sus carpetas de trabajo bajo `~/pruebas-explorador/test-fixtures` (`src/fs/ops.rs:fresh_fixture`, `src/fs/lister.rs`) y requieren que `HOME` esté definido; las pruebas de papelera usan la crate `trash` sobre esas carpetas y purgan lo que dejan (`purge_trashed_from`). Las pruebas de Setup en Windows usan una subclave propia de HKCU en lugar de la real (`src/setup/windows.rs`, campo `software`).
- `scripts/test-install.sh <carpeta vacía>` comprueba `install-desktop.sh` sin tocar `~/.local`; `scripts/test-release-tag.sh` comprueba los scripts de tag.

## Probar la interfaz en una sesión remota

`scripts/ui-sandbox.sh` abre Lumen en una pantalla virtual para que un agente lo use como lo haría una persona. Es para cuando la persona trabaja **a distancia** y no puede abrir Lumen ella misma; delante de la computadora, basta `cargo run`. Solo en Linux.

```sh
sudo apt install xvfb openbox          # una sola vez
scripts/ui-sandbox.sh start            # compila, abre Lumen con archivos de muestra y da el número de ventana
scripts/ui-sandbox.sh shot             # captura; imprime la ruta de la imagen
scripts/ui-sandbox.sh screen click <ventana> <x> <y>
scripts/ui-sandbox.sh screen key <ventana> ctrl+shift+n
scripts/ui-sandbox.sh stop             # cierra todo y borra la carpeta de prueba
```

- Usa `gentle-screen`, que viene con la aplicación Gentle Shell (`gentle-shell-gpui`). Si no la encuentra, indica su ruta en `LUMEN_GENTLE_SHELL`.
- Lumen tiene ahí su propia carpeta personal, ajustes, papelera y D-Bus. No es una jaula: puede llegar a cualquier ruta a la que se navegue, así que las pruebas que borran o mueven se hacen solo en los archivos de muestra.
- Al probar un cambio: `cargo test`, el cambio en la interfaz, lo que comparte código con él, y el resultado comprobado también en el disco, no solo en la captura.
- No muestra los problemas propios de Wayland, de Windows ni de la tarjeta gráfica.
- `scripts/test-ui-sandbox.sh` comprueba el propio script. No corre en CI, porque allí no está `gentle-screen`.

## Probar la interfaz en Windows sin un PC con Windows

El workflow "Windows UI check" (`.github/workflows/windows-ui-check.yml`) compila la rama elegida, usa Lumen con ratón y teclado en un escritorio de Windows de GitHub y guarda capturas y cifras de memoria. Solo corre a mano: pestaña Actions ▸ "Windows UI check" ▸ Run workflow, o

```sh
gh workflow run windows-ui-check.yml --ref <rama>    # -f memory=false: sin medir memoria, unos 9 minutos menos
gh run download <número de la corrida> -n windows-ui-check -D <carpeta vacía>
```

- **Hay que mirar las capturas.** Una corrida en verde solo indica que Lumen abrió, no se cerró solo y se cerró con Alt+F4. El nombre de cada captura dice lo que debe mostrar (`scripts/windows-ui-check/drive.ps1`).
- `clipboard.txt` y `layouts.txt` dicen qué dio cada caso del portapapeles y de los layouts (guardar, cargar, actualizar, borrar y el tamaño de la ventana); si uno falla, la corrida también.
- `backdrop.txt` dice si la escena de cada esquema se mueve, si se detiene cuando debe y cuánta CPU gasta cada ritmo; las capturas `s-<esquema>` la muestran.
- `themes.txt` dice si un tema de usuario se crea desde Opciones y sigue a su archivo al guardarlo, romperlo, borrarlo y volver a ponerlo; las capturas `t1` a `t9` lo muestran.
- `shortcuts.txt` dice si los atajos se graban desde Opciones, funcionan, se releen al editarlos a mano y se restablecen; las capturas `k1` a `k12` lo muestran, con la tecla en uso en el menú del sistema.
- `memory.txt` compara la memoria con la última versión publicada; `config-after.txt` es el archivo de ajustes tras cambiar opciones.
- Las coordenadas del ratón son fijas: si cambia la disposición de la ventana, actualízalas en `drive.ps1`. Para probar algo nuevo, añade ahí su bloque.
- No cubre la tarjeta gráfica (dibuja Mesa por software), el escalado de pantalla, Lumen Setup ni Defender.

## Problemas frecuentes

| Síntoma | Causa y arreglo | Fuente |
|---|---|---|
| La vista previa de un PDF dice que instales `poppler-utils` | Falta `pdftoppm` en el `PATH` | `src/fs/preview.rs:pdf_page_with` |
| La vista previa de un vídeo dice que instales `ffmpeg` | Falta `ffmpeg` o `ffprobe` | `src/fs/preview.rs:video_content` |
| HEIC/AVIF sin vista previa | Falta `heif-thumbnailer` y sus decodificadores | `src/fs/preview.rs:heif_content`; `release.yml` |
| "No terminal found: set $TERMINAL or install one" | Ninguna terminal de la lista de `terminals` está instalada | `src/apps.rs:open_terminal` |
| Un navegador no abre Lumen con "Mostrar en carpeta" | Otro gestor de archivos ya tiene el nombre `org.freedesktop.FileManager1`; detén el servicio de ese gestor o reinicia sesión | `README.md`: "Lumen Setup"; `src/file_manager1.rs:serve` |
| `cargo test` falla tras actualizar `eframe` | `vendor/egui-winit` quedó ignorado por Cargo; rehacer el parche | [ADR 0002](../adr/0002-vendored-egui-winit-menu-key-patch.md); prueba `the_patched_egui_winit_is_the_one_built` en `src/main.rs` |

## Open questions

- Lista exacta de paquetes de desarrollo para compilar en Ubuntu/Debian y otras distribuciones: TBD (owner: Angelbyte96).
