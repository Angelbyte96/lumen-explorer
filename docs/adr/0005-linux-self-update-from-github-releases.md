---
title: 0005 - En Linux, Lumen se actualiza desde los Releases de GitHub, a pedido
owner: Angelbyte96
sources:
  - src/setup/update.rs
  - src/ui/setup_view.rs
  - src/app.rs
  - Cargo.toml
verified: bf2b2d8
status: current
---

# 0005. En Linux, Lumen se actualiza desde los Releases de GitHub, a pedido

- **Status:** accepted
- **Date:** 2026-12-29
- **Deciders:** Angelbyte96
- **Affects:** [Lumen Setup](../features/setup/README.md), [opciones](../features/options/README.md), [modelo de amenazas](../security/threat-model.md)

## Context

Actualizar pedía descargar el `.tar.gz`, abrirlo desde un terminal y pulsar «Install this copy over». Se quería un botón que lo hiciera todo y reiniciara Lumen, sin romper la política de privacidad del `README.md`, en la que se apoyaba la solicitud de firma (SignPath la rechazó el 2026-10-28): el programa no transfiere información salvo que la persona lo pida.

## Decision

- Solo Linux. En Windows, las mismas reglas las aplica el [ADR 0007](0007-windows-self-update-renames-the-running-exe.md).
- Lumen pregunta a `https://api.github.com/repos/Angelbyte96/lumen-explorer/releases/latest` únicamente al pulsar «Check for updates», o una vez al arrancar si la persona activa «Check for updates on startup», apagada por defecto (`check_updates`). Es un GET sin identificadores, con `User-Agent: lumen/<versión>`.
- Solo cuenta una versión estable mayor (comparación numérica `x.y.z`).
- La descarga debe venir de la dirección del propio repositorio, por HTTPS también tras redirecciones, pesar como máximo 64 MiB y coincidir con el SHA-256 (`digest`) que da la API. Sin `digest` no se instala nada.
- Del archivo solo se toma `lumen/lumen`, un archivo regular y no vacío, con el `tar` del sistema.
- Antes de ofrecerlo, Lumen ejecuta el binario nuevo con `--version` y exige `lumen <versión>`: uno que no arranca en ese sistema (una biblioteca que falta, una glibc más vieja) no reemplaza al que funciona. La salida de `--version` queda como contrato entre versiones.
- El binario nuevo se prepara junto al instalado y se renombra sobre él justo antes de reiniciar, cuando no queda ninguna copia, movimiento ni envío por Tailscale en marcha, ni un nombre a medio escribir, una pregunta o un cuadro abiertos. Lumen guarda la sesión, se cierra y arranca la ruta instalada con `--updated`.
- El binario anterior se guarda hasta ver abrir al nuevo: el Lumen que se cierra sigue hasta 10 s sin ventana y, si el nuevo no arranca o termina mal en ese tiempo, lo repone y lo abre con `--update-failed=<motivo>`, que lo dice en pantalla. Terminar bien (código 0), o porque alguien lo cerró con una señal (al cerrar la sesión, con `kill`), no cuenta como fallo.
- Si una operación con archivos falla mientras la actualización está en marcha, Lumen no se reinicia solo: el botón pasa a «Restart to update» y lo decide la persona.
- Solo se reemplaza el binario que la ventana está ejecutando; si otro lo cambió, se pide reabrir Lumen.
- Con el `.deb`, o fuera de x86_64, Lumen solo abre la página del Release: los archivos son de `apt`, o no hay descarga para esa máquina.
- El cliente es `ureq` con `rustls` y el proveedor criptográfico `ring`; las huellas, `sha2`. Ambos son dependencias solo de Linux.

## Alternatives considered

| Option | Why not |
|---|---|
| Publicar un `SHA256SUMS` y leerlo | La API de GitHub ya da el `digest` de cada archivo; el origen de confianza sería el mismo |
| Firmar los archivos y verificar la firma | Es lo único que protege contra una cuenta comprometida, pero pide gestionar una clave privada. Queda pendiente |
| Comprobar siempre al arrancar | Contradice la política de privacidad |
| La feature `rustls` de `ureq` (proveedor `aws-lc-rs`) | El binario crecía 2,0 MB en lugar de 1,24 MB (medido sobre 11,7 MB) y compila una biblioteca C mucho mayor |
| `curl` o `wget` del sistema | No están garantizados, y sus redirecciones y topes de tamaño habría que controlarlos desde fuera |
| El crate `tar` | El `tar` del sistema basta para sacar un solo archivo |

## Consequences

- **Good:** actualizar es un botón. Un fallo en cualquier paso deja el binario instalado byte por byte como estaba.
- **Bad:** el SHA-256 viene del mismo sitio que la descarga: detecta un archivo dañado o cambiado en el camino, no una cuenta o un flujo de publicación comprometidos. `rustls` marca `ring` como obsoleto por no tener intercambio de claves poscuántico (`#[allow(deprecated)]` en `Https::new`). El nombre del archivo, la etiqueta `vX.Y.Z` y la entrada `lumen/lumen` pasan a ser un contrato: cambiarlos rompe las versiones ya instaladas.
- **Follow-ups:** firma de los archivos de Linux. El botón en Windows llegó con el [ADR 0007](0007-windows-self-update-renames-the-running-exe.md).
