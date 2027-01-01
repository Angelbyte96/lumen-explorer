---
title: Publicación y reversión
owner: Angelbyte96
sources:
  - .github/workflows/**
  - scripts/check-release-tag.sh
  - scripts/check-annotated-tag.sh
  - scripts/test-release-tag.sh
  - packaging/windows/installer.iss
  - scripts/build-deb.sh
  - scripts/test-deb.sh
  - Cargo.toml
verified: db68506
status: current
---

# Publicación y reversión

"Desplegar" Lumen es publicar una versión en GitHub Releases. No hay servidores que actualizar ni migraciones de datos. Dónde corre cada paso está en [deployment.md](../architecture/deployment.md).

## Publicar

1. En `Cargo.toml` sube `version` y haz commit. Las pruebas de Windows y de Linux ya corren en cada pull request y en cada push a `main` (`.github/workflows/windows.yml` y `linux.yml`); en Windows, el push a `main` compila además en release, así que espera a que termine en verde antes de crear el tag. Si la versión cambia la interfaz, lanza también a mano "Windows UI check" y mira sus capturas (ver [local-setup.md](local-setup.md)).
2. Crea y empuja un tag **anotado** cuyo nombre sea `v` + la versión de `Cargo.toml` (`.github/workflows/release.yml`; `README.md`: "Releases"):

   ```sh
   git tag -a v0.1.0 -m "v0.1.0"
   git push origin v0.1.0
   ```

3. El workflow "Release" valida el tag con `scripts/check-release-tag.sh` y `scripts/check-annotated-tag.sh`, prueba y compila en Windows y en Ubuntu 24.04, construye el instalador de Windows, `.exe`, `.deb` y `.tar.gz`, y solo si ambos jobs terminan escribe `SHA256SUMS` y crea el Release con notas generadas y un enlace a la política de firma (`publish` en `release.yml`). El instalador de Windows (`lumen-vX.Y.Z-windows-x86_64-setup.exe`) lo construye `scripts/build-windows-installer.ps1` con ISCC (`packaging/windows/installer.iss`).
4. Para ensayar sin publicar, lanza "Release" a mano desde la pestaña Actions: construye los archivos como artefactos y no publica nada, ni siquiera sobre un tag (`if: github.event_name == 'push' && startsWith(github.ref, 'refs/tags/')`).

## Lo que la actualización de Lumen espera del Release

Las copias instaladas se actualizan a pedido desde el último Release ([ADR 0005](../adr/0005-linux-self-update-from-github-releases.md), [ADR 0007](../adr/0007-windows-self-update-renames-the-running-exe.md)). No cambies sin más: la etiqueta `vX.Y.Z`; los nombres `lumen-vX.Y.Z-linux-x86_64.tar.gz` y `lumen-vX.Y.Z-windows-x86_64.exe` (el `.exe` suelto, no el instalador); que el primero contenga `lumen/lumen` como archivo regular; que `lumen --version` responda `lumen X.Y.Z`; que cada uno pese menos de 64 MiB; y que el Release no sea borrador ni preliminar. GitHub calcula solo el `digest` de cada archivo.

## Verificar

- El Release aparece en GitHub con cinco archivos: `SHA256SUMS` y `lumen-<tag>-windows-x86_64-setup.exe`, `lumen-<tag>-windows-x86_64.exe`, `lumen_<versión>_amd64.deb` y `lumen-<tag>-linux-x86_64.tar.gz` (nótese que el `.deb` lleva la versión sin `v`, los demás el tag con `v`: `release.yml`, pasos "Name the .exe", "Build the installer", "Build the .deb" y "Pack the binary").
- Si falta algo, el job `publish` no corrió: revisa el job `windows` o `linux` que falló. Un fallo de plataforma no publica nada (`needs: [windows, linux]`).
- `SHA256SUMS`: con los archivos descargados en la misma carpeta, `sha256sum --check SHA256SUMS`. Viene del mismo origen que ellos: detecta una descarga dañada, no es una firma, y el botón de actualizar no lo usa (ADR 0005).
- `.deb`: `scripts/test-deb.sh "$(mktemp -d)"` lo comprueba sin root (`release.yml` ya lo ejecuta antes de construir el definitivo).
- Prueba manual recomendada: abrir el binario descargado, que en su primer arranque (sin ajustes guardados), si no está instalado y es una compilación release, abre Lumen Setup (`src/app.rs:opens_setup_at_start`). No hay prueba automática de humo sobre los archivos publicados: TBD (owner: Angelbyte96).

## Revertir

Un tag publicado no se mueve ni se borra (`release.yml`, comentario inicial; `README.md`: "Releases"). Si una versión sale mala:

1. Corrige el problema y publica la **siguiente versión de parche** (`v0.1.1`), no rehagas `v0.1.0`.
2. Si un tag falló antes de publicar (tag que no coincide con `Cargo.toml` o no anotado), el workflow termina sin crear Release; corrige y empuja el tag del siguiente parche.

Para quien ya instaló una versión mala:

| Instalación | Cómo volver atrás | Fuente |
|---|---|---|
| `.deb` | `sudo apt install ./lumen_<versión anterior>_amd64.deb`, o `sudo apt remove lumen` | `README.md`: "Install from source (Linux)" |
| Instalada por Setup (Linux) | Desinstalar desde Lumen Setup (☰ F10 ▸ Lumen Setup) y volver a instalar el `.tar.gz` anterior | `src/setup/linux.rs:uninstall` |
| `.exe` portátil | Ejecutar la versión anterior desde su carpeta; no instala nada por sí solo | `README.md`: "Download" |
| Instalada con el instalador (Windows) | Desinstalar (Configuración ▸ Aplicaciones o Lumen Setup) y ejecutar el instalador de la versión anterior, si ese Release lo trae | `packaging/windows/installer.iss` |
| Instalada con el antiguo script (Windows) | Desinstalar desde Setup (Configuración ▸ Aplicaciones abre `--setup`) | `src/setup/windows.rs:uninstall` |

Los ajustes sobreviven a una desinstalación ([config.md](config.md)). Al volver a una versión anterior, las claves que esa versión no conoce se conservan solo si es posterior a v0.32.0; v0.32.0 y las anteriores las borran al guardar. Lumen no se actualiza sin que la persona lo pida, y solo ofrece versiones mayores que la propia: revertir es siempre una acción de la persona usuaria, y una versión mala se arregla publicando la siguiente, que el botón «Check for updates» ya ofrece. En Linux, la versión anterior se puede instalar encima con «Install this copy over».

> Inferred: `Config::parse` ignora las claves que no conoce, así que una versión anterior abre los ajustes de una posterior; pero `Config::to_text` solo escribe las claves que conoce, por lo que al guardar descartaría las nuevas. Conviene confirmarlo antes de recomendar la reversión entre versiones lejanas.

## Open questions

- ¿Se puede o se quiere retirar (borrar o marcar como pre-lanzamiento) un Release publicado en GitHub? Las fuentes solo dicen que el tag nunca se mueve: TBD (owner: Angelbyte96).
- ¿Se publicarán sumas de verificación o firmas de los archivos Linux? Hoy no se publican (`README.md`: "Code signing policy"): TBD (owner: Angelbyte96).
