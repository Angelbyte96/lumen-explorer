---
title: 0006 - En Windows, Lumen se instala con un instalador de Inno Setup
owner: Angelbyte96
sources:
  - packaging/windows/installer.iss
  - src/setup/mod.rs
  - src/setup/windows.rs
  - src/ui/setup_view.rs
  - README.md
verified: d602f8a
status: current
---

# 0006. En Windows, Lumen se instala con un instalador de Inno Setup

- **Status:** accepted
- **Date:** 2026-12-30
- **Deciders:** Angelbyte96
- **Affects:** [Lumen Setup](../features/setup/README.md), [deployment.md](../architecture/deployment.md), [threat-model.md](../security/threat-model.md)

Sustituye al [ADR 0003](0003-windows-setup-emits-powershell-script.md).

## Context

- Las versiones publicadas no están firmadas. El 2026-10-27, Microsoft Defender marcó como `Trojan:Win32/Bearfoos.A!ml` un Lumen sin firmar que se instalaba a sí mismo (se copiaba a AppData y añadía accesos).
- SignPath Foundation rechazó la solicitud de firma el 2026-10-28 por falta de visibilidad pública. Se puede volver a presentar.
- La salida del [ADR 0003](0003-windows-setup-emits-powershell-script.md) pedía a la persona pegar un script en PowerShell.

## Decision

- En Windows, instalar, cambiar los interruptores y actualizar se hace con un instalador de Inno Setup 6 por usuario, sin administrador: `packaging/windows/installer.iss`, con un `AppId` fijo que nunca cambia. Instala en `%LOCALAPPDATA%\Programs\Lumen`.
- El instalador también traslada las instalaciones hechas con el script: deja una sola instalación, apunta a la carpeta nueva los accesos, el `PATH`, el valor por defecto y las entradas de clic derecho, borra el `.exe` anterior y su entrada de «Aplicaciones y características», y conserva los ajustes.
- Lumen Setup en Windows (`setup::BY_INSTALLER`) solo muestra lo que la máquina tiene, abre la página de descarga y desinstala: en una instalación del instalador inicia su `unins000.exe`; en una del antiguo script la desinstala él mismo.
- El script de PowerShell se retira ya, sin mantenerlo al lado del instalador. Si aparece un incidente, se reporta y se toman medidas entonces.

### Evidencia sobre Defender

La prueba en un PC real con Windows (2026-12-30) fue **inconclusa**. Con el instalador hubo 0 detecciones en 25 minutos de uso, y el traslado desde el script, los accesos, las carpetas, Win+E, el `PATH` y la desinstalación funcionaron. Pero el control (un Lumen 0.7.0 que se instala solo) **tampoco** fue marcado, de modo que el silencio sobre el instalador no demuestra que Defender lo acepte. SmartScreen avisó con el control; con el instalador no se probó. El runner de GitHub tampoco sirve para juzgarlo: allí el control tampoco fue marcado. La decisión se toma sabiendo esto.

## Alternatives considered

| Option | Why not |
|---|---|
| Que Lumen se instale solo (copiar el `.exe` y crear accesos) | Defender lo marcó el 2026-10-27 |
| Seguir con el script de PowerShell ([ADR 0003](0003-windows-setup-emits-powershell-script.md)) | Pide pegar un script en PowerShell; con el instalador deja de hacer falta |
| Mantener el script hasta que una prueba de Defender sea concluyente | Se prefirió retirarlo ya y atender los incidentes que se reporten |
| Esperar a la firma de código | SignPath rechazó la solicitud |

## Consequences

- **Good:** instalar es ejecutar un instalador; no hay que pegar nada en PowerShell. Lumen ya no se copia a sí mismo a AppData ni crea accesos (los ajustes siguen en `%APPDATA%\lumen`).
- **Bad:** el instalador no está firmado y SmartScreen puede avisar. Para cambiar los interruptores hay que volver a ejecutar el instalador. No está comprobado que Defender no lo marque. Las mismas claves y archivos los escriben el instalador (Pascal) y los lee y deshace Lumen (Rust): deben mantenerse equivalentes. Del verbo `open` que otra aplicación tuviera, el instalador guarda solo el comando y `DelegateExecute`.
- **Follow-ups:** el botón de actualizar llegó con el [ADR 0007](0007-windows-self-update-renames-the-running-exe.md); volver a presentar la solicitud de firma: TBD (owner: Angelbyte96).
