---
title: Despliegue
owner: Angelbyte96
sources:
  - .github/workflows/**
  - scripts/**
  - packaging/**
  - Cargo.toml
  - deny.toml
  - build.rs
  - assets/**
verified: db68506
status: current
---

# Despliegue

Lumen no se despliega en servidores: se compila en GitHub Actions y se publica como binarios descargables que la persona usuaria ejecuta en su equipo. No hay entornos de desarrollo, staging ni producción en el sentido de un servicio; los entornos son los flujos de CI y la máquina de quien usa o compila el programa.

```mermaid
flowchart TB
    dev["Mantenedor<br/>Angelbyte96"]
    subgraph ci_win["windows.yml - Windows build"]
        w1["cargo test --locked"] --> w2["cargo build --release --locked<br/>(no en pull request)"] --> w3["Comprueba el icono del .exe"] --> w4["Artefacto lumen-windows<br/>(no en pull request)"]
    end
    subgraph rel["release.yml - Release"]
        direction TB
        t0["Comprueba tag = Cargo.toml<br/>y tag anotado"]
        subgraph jw["Job windows"]
            rw["test + build release"] --> rw2["lumen-TAG-windows-x86_64.exe"] --> rw3["build-windows-installer.ps1<br/>setup.exe"]
        end
        subgraph jl["Job linux ubuntu-24.04"]
            rl["test + build release"] --> rl2["test-deb.sh, build-deb.sh"] --> rl3[".deb y .tar.gz"]
        end
        pub["Job publish<br/>SHA256SUMS, gh release create"]
        t0 --> jw
        t0 --> jl
        jw --> pub
        jl --> pub
    end
    gh[("GitHub Releases<br/>descarga pública")]
    dev -->|"push a main, pull request"| ci_win
    dev -->|"git push de un tag v*"| rel
    pub --> gh
```

## Entornos

| Entorno | Dónde corre | Quién lo dispara | Qué produce | Datos |
|---|---|---|---|---|
| Windows build | `windows-latest` (`.github/workflows/windows.yml`) | push a `main`, `pull_request`, ejecución manual | Artefacto `lumen-windows` (`target/release/lumen.exe`); en `pull_request`, ninguno | ninguno |
| Linux tests | `ubuntu-24.04` (`.github/workflows/linux.yml`) | push a `main`, `pull_request`, ejecución manual | Nada: corre `cargo test` y clippy (código de Linux y de Windows) | ninguno |
| Dependencies | `ubuntu-latest` (`.github/workflows/dependencies.yml`) | cambios en las dependencias, cada lunes, ejecución manual | Nada: `cargo-deny` busca vulnerabilidades conocidas (`deny.toml`) | ninguno |
| Windows UI check | `windows-latest` (`.github/workflows/windows-ui-check.yml`) | solo ejecución manual | Artefacto `windows-ui-check` (capturas y memoria); ver [local-setup.md](../operations/local-setup.md) | ninguno |
| Windows installer check | `windows-latest` (`.github/workflows/windows-installer-check.yml`) | solo ejecución manual | Construye el instalador con ISCC y lo prueba; artefactos `windows-installer-check`, `lumen-windows-setup` y `lumen-defender-control`; no publica nada | ninguno |
| Release (ejecución manual) | `windows-latest` y `ubuntu-24.04` (`.github/workflows/release.yml`) | `workflow_dispatch` | Artefactos `release-windows` y `release-linux`; no publica nada | ninguno |
| Release (tag) | igual, más `ubuntu-latest` para `publish` | push de un tag `v*` | GitHub Release público con los cuatro archivos y `SHA256SUMS` | ninguno |
| Equipo de quien compila | máquina local | `cargo run`, `scripts/install-desktop.sh` | binario local; ver [local-setup.md](../operations/local-setup.md) | — |

## Artefactos de distribución

| Archivo | Plataforma | Cómo se construye |
|---|---|---|
| `lumen-<tag>-windows-x86_64.exe` | Windows 10/11, portátil | `cargo build --release --locked` y copia en `dist/` (job `windows`); `build.rs` incrusta `assets/lumen.ico` solo con la cadena MSVC |
| `lumen-<tag>-windows-x86_64-setup.exe` | Windows 10/11, instalador por usuario | `scripts/build-windows-installer.ps1 dist`: ISCC (Inno Setup 6, ya en el runner) con `packaging/windows/installer.iss`; comprueba nombre y versión del archivo |
| `lumen_<versión>_amd64.deb` | Ubuntu 24.04 o posterior, Debian 13 | `scripts/build-deb.sh target/release/lumen dist`; sin scripts de mantenedor |
| `lumen-<tag>-linux-x86_64.tar.gz` | Linux x86_64 | `tar -czf` del binario dentro de `lumen/` |

El perfil de release optimiza tamaño: `opt-level = "z"`, `lto = true`, `codegen-units = 1`, `panic = "abort"`, `strip = true` (`Cargo.toml:[profile.release]`). Para el motivo del backend gráfico ver [ADR 0001](../adr/0001-glow-opengl-backend-instead-of-wgpu.md).

Ningún archivo se firma: SignPath Foundation rechazó la solicitud para Windows, que se puede volver a presentar (`README.md`: "Code signing policy"). Ver [ADR 0006](../adr/0006-windows-installs-with-inno-setup-installer.md).

## Flujo de despliegue

1. Se sube `version` en `Cargo.toml`, se hace commit y se empuja un tag anotado `vX.Y.Z` (`.github/workflows/release.yml`, comentario inicial; `README.md`: "Releases").
2. Cada job `windows` y `linux` ejecuta `scripts/check-release-tag.sh` (el tag debe ser `v` + la versión de `Cargo.toml`) y `scripts/check-annotated-tag.sh` (el tag debe ser anotado). Un fallo detiene el job sin publicar.
3. Cada job ejecuta `cargo test --locked` y `cargo build --release --locked`.
4. El job `linux` ejecuta `scripts/test-deb.sh`, construye el `.deb` y empaqueta el `.tar.gz`.
5. El job `publish` (`needs: [windows, linux]`, solo si el evento es `push` de un tag) descarga ambos artefactos, escribe `SHA256SUMS` con el SHA-256 de cada archivo y ejecuta `gh release create ... --generate-notes --verify-tag` con `permissions: contents: write`; es el único job con permiso de escritura.

Ver el procedimiento operativo y la reversión en [deploy-and-rollback.md](../operations/deploy-and-rollback.md).

## Observaciones sobre el pipeline

- Las pruebas corren en cada pull request en Windows (`windows.yml`) y en Linux (`linux.yml`), y otra vez en `release.yml` antes de publicar. Los paquetes del sistema que necesitan en Linux están en `linux.yml` (paso "Install the test tools") y en `release.yml` (paso "Install the test and packaging tools"): si cambia uno, cambia el otro.
- `linux.yml` pasa clippy con `-D warnings` también sobre el código de Windows (destino `x86_64-pc-windows-gnu`, que se comprueba sin enlazar). Como la cadena es `stable`, una versión nueva de Rust puede traer avisos nuevos y poner en rojo un pull request que no los causó.
- `dependencies.yml` no corre en los pull requests que no tocan las dependencias: un aviso nuevo de RustSec aparece en la ejecución semanal y no bloquea cambios ajenos. Un aviso aceptado se anota en `deny.toml` con su motivo.
- En `pull_request`, `windows.yml` no compila en release (la optimización al enlazar tarda unos 2 minutos y la caché no la acelera): un fallo que solo aparezca en release se ve en `main`, antes del tag. Para probarlo o descargar el `.exe` de una rama, ejecuta el workflow a mano sobre ella.
- `windows.yml`, `linux.yml` y `x11-dnd.yml` guardan la caché de Rust solo desde `main` (`save-if`); los pull requests y `windows-ui-check.yml` la leen. Así no llenan con copias propias el límite de 10 GB del repositorio. `release.yml` no usa caché.
- Las acciones de terceros se referencian por etiqueta móvil (`actions/checkout@v5`, `dtolnay/rust-toolchain@stable`, `Swatinem/rust-cache@v2`, `actions/upload-artifact@v7`, `actions/download-artifact@v8`, `EmbarkStudios/cargo-deny-action@v2`), no por SHA; ver [threat-model.md](../security/threat-model.md).
- La cadena de Rust en CI es `stable`, mientras `Cargo.toml` declara `rust-version = "1.95"`; no hay `rust-toolchain.toml`.

## Open questions

- ¿Qué reglas de protección tiene la rama `main` en GitHub (revisión obligatoria, prueba de Windows obligatoria)? `README.md` ("Code signing policy") afirma que todo cambio llega por pull request con las pruebas de Windows en verde, pero esa regla no está en el repositorio: TBD (owner: Angelbyte96).
- ¿Hay un permiso por defecto del token de GitHub Actions configurado a nivel de repositorio? `windows.yml` no declara `permissions:`: TBD (owner: Angelbyte96).
