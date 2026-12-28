---
title: Opciones — flujos
owner: Angelbyte96
sources:
  - src/main.rs
  - src/config.rs
  - src/app.rs
  - src/app/**
  - src/ui/options.rs
  - src/fonts.rs
  - src/appearance.rs
  - src/i18n/mod.rs
verified: db68506
status: current
---

# Flujos

Todo ocurre en el hilo de la interfaz, fotograma a fotograma (`LumenApp::ui`); solo la lectura de fuentes del sistema va a hilos aparte. Los estados que recorren estos flujos están en [Estados](states.md).

## Arranque: leer y aplicar los ajustes

```mermaid
sequenceDiagram
    autonumber
    participant M as main
    participant C as config
    participant D as Disco
    participant A as LumenApp
    participant E as egui
    participant F as Hilo de fuentes
    M->>C: location(windows, home, config_home, appdata)
    M->>C: Location.resolve (mueve el archivo de Lumen 0.1 una vez)
    M->>C: open(ruta)
    C->>D: leer el archivo (UTF-8 con perdida)
    alt archivo ausente
        D-->>C: NotFound
        C-->>M: Settings con valores por defecto y ruta
    else archivo leido
        D-->>C: bytes
        C-->>M: Settings con Config.parse y ruta
    else archivo existe y no se puede leer
        D-->>C: error
        C-->>M: Settings por defecto, ruta None y error
    end
    M->>A: LumenApp.start(settings)
    A->>A: restaurar pestanas segun Startup
    A->>E: Schemes.apply (visuales de ambos temas)
    A->>E: Appearance.apply (zoom, espaciado, esquinas)
    A->>F: install_in_background(fuentes elegidas)
    A->>A: Language.apply (idioma global)
    A->>A: saved = settings(true)
    Note over M,A: el tamano y el estado maximizado de la ventana se leen de settings.config antes de crear la ventana
```

- El error de lectura se muestra cuando termina el primer listado (`tab.error_after_load`); con `path = None` no se guarda nada en la sesión (`src/config.rs:open`).
- El orden esquema, luego apariencia, es obligatorio (ver [Opciones](README.md)).
- Las fuentes no se cargan bajo `cfg!(test)`; el resto de la aplicación arranca con las de egui hasta que el hilo termina.
- `Startup`: `LastSession` reabre las pestañas guardadas, `Home` abre la carpeta personal, `Folder(ruta)` abre esa carpeta (`restore_tabs` cae al ancestro más cercano que exista, y a la carpeta personal si no hay ninguno). Una carpeta pasada por línea de comandos manda sobre `Startup` (`Start::Folder`). Código: `src/app.rs:LumenApp::start`, `restore_tabs`.

## Cambiar una opción en la ventana

```mermaid
sequenceDiagram
    autonumber
    actor P as Persona
    participant O as Options
    participant A as LumenApp
    participant E as egui
    participant S as save_settings
    participant D as Disco
    P->>O: Enter, clic o flecha sobre una fila
    O->>O: Prefs (copia) cambia: flip, choose, set_number o restore
    O-->>A: Options.show devuelve schemes, appearance y behavior
    alt cambia el esquema o la apariencia
        A->>E: Schemes.apply y despues Appearance.apply
    end
    alt cambia el idioma
        A->>A: Language.apply y rename_for_language (lugares, discos, vista previa)
    end
    alt cambia una familia de fuente
        A->>A: install_in_background (ver flujo de fuentes)
    end
    A->>A: sync_show_system (todas las pestanas)
    A->>S: end_frame, save_settings(false)
    S->>S: settings != saved
    S->>D: leer el archivo otra vez, Config.merge, Config.save
    alt guardado correcto
        D-->>S: archivo nuevo
        S->>A: saved = settings, bookmarks de la mezcla
    else falla la lectura o la escritura
        D-->>S: error
        S->>A: view.error = Cannot save settings, saved = settings
    end
```

- Lo que cambia `appearance`, `schemes` o `language` se ve en el mismo fotograma; lo demás de `behavior` actúa desde el siguiente (`Options::show`, comentario de la función).
- `Opt::restore` (↺ o Ctrl+R) toma el valor de `Prefs::default()` para esa fila y deja las demás; en una fila de fuentes pone Default y **conserva** las familias añadidas.
- Show File Extension y Show System Files también se cambian desde el menú ⋮ (`FolderMenuEvent::ToggleExtensions`/`ToggleSystem` en `LumenApp::run_folder_menu`) y recorren la misma ruta de guardado: es el mismo campo de `Behavior`.
- Con el archivo ilegible desde el arranque (`config_path = None`) el cambio se aplica pero no se guarda (`save_settings` sale en `let Some(path) = ... else { return }`).

## Elegir una familia de fuente

```mermaid
sequenceDiagram
    autonumber
    actor P as Persona
    participant O as Options
    participant K as Catalogue
    participant T as Hilo de escaneo
    participant A as LumenApp
    participant R as Requests
    participant B as Hilo de construccion
    P->>O: Enter en Font o Inspector Font
    O->>K: start (solo si Idle)
    K->>T: fontdb.load_system_fonts
    T-->>K: familias (una vez por sesion)
    O-->>P: lista corta: Default, curadas instaladas, anadidas, en uso y Add custom font
    P->>O: elige una familia
    O->>A: Prefs.appearance.fonts cambia
    A->>R: install_in_background: request (nueva generacion)
    R->>B: hilo: load_system_fonts y definitions
    alt la familia se encuentra
        B->>R: offer(generacion, definiciones)
    else no se encuentra o no se carga
        B->>R: offer(generacion, fuentes de egui) y missing sin usar
    end
    R-->>A: fonts::land (siguiente fotograma, hilo de UI)
    A->>A: ctx.set_fonts y request_repaint
    Note over R,B: una peticion mas nueva descarta el resultado de la anterior
```

- La lista corta es «Default», hasta `CURATED_LIMIT` (10) de las familias que Lumen ofrece primero **y** están instaladas, las añadidas, la que está en uso y «Add custom font…» (`font_rows`). Dibujo y elección leen las filas de la misma función, así un índice significa lo mismo en ambos (`src/ui/options.rs:font_rows`).
- Elegir «Add custom font…» abre la vista con todas las demás familias y su búsqueda propia; elegir una la añade a `custom_fonts` o `custom_inspector_fonts`, la aplica y vuelve a la lista corta.
- Quitar una añadida con × la saca de la lista; si estaba en uso, la fila vuelve a Default (`remove_family`).
- Si las fuentes elegidas son las de por defecto no hay escaneo: se ofrecen las definiciones de egui de inmediato (`install_in_background`).

## Dos ventanas de Lumen guardando a la vez

```mermaid
sequenceDiagram
    autonumber
    participant A as Ventana A
    participant D as Archivo config
    participant B as Ventana B
    A->>D: cambia el esquema a Dracula (Config.merge y save, archivo temporal config.PID.tmp y renombrado)
    B->>B: cambia Spacing de 4 a 6
    B->>D: leer el archivo (ya con Dracula)
    D-->>B: disco
    B->>B: merge(disk, before, after): copia solo spacing sobre el disco
    B->>D: save: color_scheme = Dracula y spacing = 6
    Note over A,B: ninguna pierde lo de la otra, salvo el mismo campo cambiado en ambas
```

- Si las dos cambian el **mismo** campo, gana la que guarda después (solo copia lo que cambió entre su `saved` y su estado actual).
- Marcadores, familias añadidas y visitas se **suman**: lo añadido por la otra ventana se conserva y lo que esta quitó se quita (`merge_list`, `merge_visits`, ver [Lugares](../places/flows.md)).
- La ventana que guarda adopta los marcadores de la mezcla (`self.bookmarks = Bookmarks::from_paths(merged.bookmarks)`); el resto de la ventana queda como la persona lo dejó (`save_settings`).
- Al cerrar (`on_exit`), la última ventana cerrada deja su sesión: `tabs` y `active_tab` se copian de ella tras la mezcla.

## Cambiar el idioma

`Options::show` detecta `prefs.behavior.language != behavior.language` y llama a `Language::apply`, que fija `Lang` con una variable atómica global (`i18n::set`). Los textos que se dibujan cada fotograma salen ya traducidos (`tr!` consulta `current()` en cada llamada). Los que se nombraron una vez se renombran en el siguiente fotograma: `LumenApp::rename_for_language` compara `named_in` con `current()` y, si cambió, vuelve a nombrar los lugares marcadores y la papelera, borra la lista de discos (se lee de nuevo) y la vista previa (se carga de nuevo). Código: `src/ui/options.rs:Options::show`, `src/i18n/mod.rs:Language::apply`, `set`, `translate`, `src/app.rs:LumenApp::rename_for_language`.

El catálogo (`src/i18n/es/*.rs`) lo comprueban las pruebas de `src/i18n/mod.rs`: toda cadena envuelta en `tr!("…")` debe tener traducción con los mismos marcadores `{n}`, y el catálogo no puede tener entradas sin usar ni repetidas (`every_wrapped_string_has_a_spanish_translation_with_the_same_values`, `the_catalog_holds_no_unused_entries_and_one_translation_per_string`).

## Hallazgos

Sin hallazgos propios de los flujos. El orden esquema-apariencia lo cubre `a_scheme_change_keeps_the_corners_square_while_round_corners_is_off` (`src/ui/options.rs`); los hallazgos de la feature están en [Opciones](README.md) y [Estados](states.md).
