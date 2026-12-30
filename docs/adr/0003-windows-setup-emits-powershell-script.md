---
title: 0003 - Setup de Windows emite un script de PowerShell mientras el .exe no esté firmado
owner: Angelbyte96
sources:
  - src/setup/mod.rs
  - src/setup/windows.rs
  - src/ui/setup_view.rs
  - README.md
verified: db68506
status: current
---

# 0003. Setup de Windows emite un script de PowerShell mientras el .exe no esté firmado

- **Status:** superseded by [0006](0006-windows-installs-with-inno-setup-installer.md)
- **Date:** 2026-10-27 (commit `8faa12a`, Install retenido) y 2026-10-29 (commit `de07d45`, scripts de PowerShell); ADR registrado a posteriori
- **Deciders:** Angelbyte96
- **Affects:** [setup](../features/setup/README.md), [deployment.md](../architecture/deployment.md), [threat-model.md](../security/threat-model.md)

## Context

Lumen Setup instala Lumen para el usuario actual (sin administrador) y activa cuatro interruptores: acceso en el escritorio, valor por defecto para carpetas, entradas de clic derecho y `PATH` (`README.md`: "Lumen Setup"). En Windows, el `.exe` de las versiones publicadas aún no está firmado: la firma se solicitó a SignPath Foundation, que la rechazó el 2026-10-28 (`README.md`: "Code signing policy"). El comentario de `src/setup/mod.rs:INSTALL_HELD` explica el problema: el aprendizaje automático de Microsoft Defender marca como `Trojan:Win32/Bearfoos.A!ml` un `.exe` sin firmar que se copia a AppData y añade accesos, y lo pone en cuarentena. Un historial previo lo confirma: un PowerShell oculto que borraba el `.exe` también hizo que Defender lo llamara troyano, y se sustituyó por mover el `.exe` a `%TEMP%` (`src/setup/windows.rs:park_running`).

## Decision

Mientras el `.exe` esté sin firmar, Setup en Windows **no instala ni modifica nada por sí mismo**. En su lugar genera un script de PowerShell y lo copia al portapapeles ("Copy install script" y "Copy script"), que la persona pega en PowerShell. `INSTALL_HELD` vale `cfg!(windows)` (`src/setup/mod.rs`), y `System::install_script` y `System::apply_script` producen el script con las mismas claves y archivos que `install` o `apply` (`src/setup/windows.rs`). El script no necesita administrador, solo toca HKCU y carpetas del usuario, conserva las `%VARIABLES%` del `Path` y no usa `setx`. **Desinstalar** sigue funcionando desde la propia Lumen. Cuando el `.exe` esté firmado, `INSTALL_HELD` pasará a `false`.

## Alternatives considered

| Option | Why not |
|---|---|
| Instalar desde Lumen mismo (copiar el `.exe` a `%LOCALAPPDATA%` y crear accesos) | Defender lo marca como troyano y lo pone en cuarentena (`src/setup/mod.rs:INSTALL_HELD`, `README.md`: "Lumen Setup") |
| Esperar a la firma de código para ofrecer Setup | No se descarta a largo plazo: es la condición para volver a instalar desde Lumen (`INSTALL_HELD` a `false`; SignPath rechazó la solicitud el 2026-10-28). Las fuentes no dicen por qué no se esperó, pero Setup sigue abriendo para desinstalar y para el script |

## Consequences

- **Good:** la persona sigue pudiendo instalar, cambiar interruptores y desinstalar sin administrador, y el `.exe` no dispara la heurística de Defender. El script hace lo mismo que `Install` o `Modify` (`install_script`, `apply_script`, pruebas `the_install_script_installs_as_install_does`, `the_switch_script_writes_what_modify_writes_and_only_what_changes`).
- **Bad:** la persona tiene que pegar un script en PowerShell, lo que exige confianza en lo que pega y pasa por el portapapeles compartido; SmartScreen puede avisar antes de la primera ejecución (`README.md`). Hay dos implementaciones del mismo cambio (Rust y PowerShell) que deben mantenerse equivalentes. El código de instalación nativo sigue en el repositorio pero sin usarse en Windows.
- **Follow-ups:** cuando se apruebe la firma con SignPath, poner `INSTALL_HELD` en `false` y reevaluar si se conserva el script. La solicitud fue rechazada el 2026-10-28 (se puede volver a presentar), y el [ADR 0006](0006-windows-installs-with-inno-setup-installer.md) retira el script sin esperar a la firma.
