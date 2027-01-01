---
title: 0007 - En Windows, Lumen se actualiza renombrando el .exe en marcha
owner: Angelbyte96
sources:
  - src/setup/update.rs
  - src/setup/windows.rs
  - src/ui/setup_view.rs
  - src/app.rs
  - packaging/windows/installer.iss
  - Cargo.toml
verified: 50a1736
status: current
---

# 0007. En Windows, Lumen se actualiza renombrando el .exe en marcha

- **Status:** accepted
- **Date:** 2026-12-30
- **Deciders:** Angelbyte96
- **Affects:** [Lumen Setup](../features/setup/README.md), [opciones](../features/options/README.md), [modelo de amenazas](../security/threat-model.md)

## Context

Linux tiene un botón que actualiza y reinicia Lumen ([ADR 0005](0005-linux-self-update-from-github-releases.md)). En Windows había que bajar el instalador y ejecutarlo. Windows no deja borrar ni sobrescribir un `.exe` en marcha, pero sí renombrarlo. Defender ya puso en cuarentena un Lumen sin firmar que se copiaba a AppData, creaba accesos y usaba un PowerShell oculto ([ADR 0003](0003-windows-setup-emits-powershell-script.md)).

## Decision

- Las reglas del ADR 0005 valen igual: solo a pedido (o al arrancar, si se activa la opción, apagada por defecto), solo una versión estable mayor, la dirección exacta del repositorio, HTTPS, 64 MiB, el SHA-256 de la API y `--version` antes de ofrecerla.
- El botón aparece solo en la copia que instaló el instalador del [ADR 0006](0006-windows-installs-with-inno-setup-installer.md). Accesos, `PATH` e interruptores siguen siendo del instalador.
- Se descarga el `.exe` suelto del Release, no el instalador.
- El `.exe` en marcha pasa a `lumen.exe.old` y el nuevo ocupa su sitio; si no puede, se deshace. Si otra ventana aún ejecuta ese `.old`, se usa `lumen.exe.1.old` … `lumen.exe.9.old`. Cada arranque borra los que nadie ejecuta, e insiste unos 20 s.
- Lumen arranca el `.exe` nuevo directamente, con `--updated`: sin PowerShell, sin consola y sin proceso auxiliar. Si el nuevo no abre, el mismo Lumen que se cierra repone el `.old` y lo abre, como en el ADR 0005.
- El Lumen nuevo escribe solo su versión: en el registro `install` y en `DisplayVersion` de la entrada del instalador. También si se abre a mano y lo anotado es otra versión.
- El desinstalador cuenta como abierto un Lumen que corre desde un `.old`.
- El TLS es el de Windows (Schannel, por la feature `native-tls-no-default` de `ureq`).

## Alternatives considered

| Option | Why not |
|---|---|
| Descargar y ejecutar el instalador en silencio | Un programa sin firmar que baja y lanza un instalador se parece más a lo que Defender marca, y reescribiría accesos e interruptores en cada actualización |
| Un proceso auxiliar que espere el cierre y reemplace | Es el patrón por el que Defender marcó a Lumen; renombrar no lo necesita |
| `rustls` con `ring`, como en Linux | `ring` compila C: el clippy de CI para `x86_64-pc-windows-gnu` necesitaría mingw |

## Consequences

- **Good:** actualizar es un botón también en Windows, y un fallo devuelve el `.exe` anterior a su sitio; si ni eso se puede, el error dice dónde quedó. Una versión nueva que no abre no obliga a reinstalar.
- **Bad:** los Releases no están firmados: el SHA-256 viene del mismo sitio que la descarga. Un corte justo entre los dos renombrados deja el binario como `lumen.exe.old`; volver a ejecutar el instalador lo arregla. El nombre `lumen-vX.Y.Z-windows-x86_64.exe` pasa a ser un contrato.
- **Follow-ups:** que Defender no lo marque no se puede demostrar en CI: TBD (owner: Angelbyte96).
