---
title: Opciones — estados
owner: Angelbyte96
sources:
  - src/ui/options.rs
  - src/fonts.rs
  - src/config.rs
  - src/app.rs
  - src/app/**
verified: db68506
status: current
---

# Estados

Ningún ajuste tiene un campo `status`: un ajuste es un valor, no un ciclo de vida. Los ciclos con transiciones propias son cuatro: la ventana Opciones, la lectura de las familias instaladas, la construcción de las fuentes elegidas y el estado de guardado de los ajustes.

## Ventana Opciones

`Options` es un modal con cuatro vistas posibles; el estado sale de tres campos: `open`, `list: Option<Opt>` y `all_fonts` (`src/ui/options.rs:Options`).

```mermaid
stateDiagram-v2
    [*] --> Cerrada
    Cerrada --> Filas: open
    Filas --> Cerrada: Esc o clic fuera
    Filas --> Lista: Enter o clic en una fila con lista
    Filas --> FuentesCorta: Enter o clic en Font o Inspector Font
    Lista --> Filas: Esc o boton atras
    FuentesCorta --> Filas: Esc o boton atras
    FuentesCorta --> FuentesTodas: Add custom font
    FuentesTodas --> FuentesCorta: Esc, boton atras o elegir una familia
    Filas --> Filas: interruptor, numero o reinicio de una fila
    Lista --> Lista: elegir una opcion
```

| De | A | Disparador | Guarda | Código |
|---|---|---|---|---|
| Cerrada | Filas | Ctrl+, , fila Options del ☰ (también con F10) | ninguna; vuelve a empezar con la búsqueda vacía, la primera fila elegida y `Catalogue` intacto | `LumenApp::handle_menu` (`AppMenuEvent::Options`), `Options::open` |
| Filas | Cerrada | Esc, o clic fuera del modal (`modal.should_close`) | Esc solo cierra si no hay lista abierta ni vista de todas las fuentes | `Options::frame`, `Options::close` |
| Filas | Filas | Enter o clic en un interruptor, número o ↺; Ctrl+R | un interruptor se invierte (`Opt::flip`), un número no hace nada con Enter (`←/→` o los botones lo cambian), ↺ y Ctrl+R restauran el valor por defecto de la fila elegida (`Opt::restore`) | `Options::use_row`, `Opt::flip`, `Opt::restore` |
| Filas | Lista | Enter o clic en una fila con opciones (Language, Color Scheme, Light, Dark, Character Key Action, Load On Startup, New Tab Show, Inspector Layout) | la fila tiene opciones (`Opt::choices` no vacío); queda elegida la que está en uso | `Options::use_row` |
| Lista | Lista | Enter o clic en una opción | `Opt::choose` la guarda; **no** cierra la lista | `Options::use_row` |
| Lista | Filas | Esc o el botón ‹ (`Ask::Back`) | la fila de origen queda elegida (`Options::back`) | `Options::back` |
| Filas | FuentesCorta | Enter o clic en Font o Inspector Font | arranca el escaneo si no había empezado (`Catalogue::start`) | `Options::use_row` |
| FuentesCorta | FuentesCorta | Enter o clic en una familia o en «Default»; × en una añadida | fija la familia (`set_family`) o quita una añadida (`remove_family`; si estaba en uso, vuelve a Default) | `Options::choose_font`, `remove_family` |
| FuentesCorta | FuentesTodas | Enter o clic en «Add custom font…» | ninguna | `Options::show_all_fonts` |
| FuentesTodas | FuentesCorta | Esc, ‹, o elegir una familia | elegir una la **añade** a la lista de la fila (sin repetir, sin distinguir mayúsculas), la aplica y vuelve | `Options::short_list`, `add_family` |
| FuentesCorta | Filas | Esc o ‹ | Esc con `all_fonts` activo va primero a FuentesCorta | `Options::frame`, `Options::back` |

Mientras la ventana está abierta la lista de archivos no lee teclas (`LumenApp::overlay_open`, `keys_taken`) y Ctrl+, funciona incluso con el cursor en un campo de texto (`src/input.rs:read_keys`). La búsqueda de las filas mantiene el foco del teclado (`request_focus` cada fotograma); al abrir una lista cede el foco (`surrender_focus`).

## Lectura de las familias instaladas (`Catalogue`)

Se lee una sola vez por sesión, en un hilo, al abrir por primera vez una lista de fuentes. Cerrar la ventana no la reinicia (`Options::close` mueve el `Catalogue` al nuevo valor).

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Loading: start (primera lista de fuentes)
    Loading --> Ready: poll recibe las familias
    Loading --> Ready: hilo terminado sin lista (queda vacía)
    Ready --> Ready: abrir y cerrar la ventana
```

| De | A | Disparador | Guarda | Código |
|---|---|---|---|---|
| Idle | Loading | `Options::use_row` en una fila de fuentes | solo desde `Idle`; en pruebas no se lanza el hilo | `Catalogue::start` |
| Loading | Ready | cada fotograma de la ventana (`poll`) | `try_recv` trae `Vec<String>` | `Catalogue::poll`, `fonts::installed` |
| Loading | Ready (vacía) | el hilo desapareció sin enviar (`Disconnected`) | las fuentes siguen siendo las de egui | `Catalogue::poll` |

Mientras `Loading`, `Options::frame` pide repintado cada fotograma y las listas dibujan «Loading fonts…». Cuando llega la lista, la fila elegida pasa a ser la de la familia en uso.

## Construcción de las fuentes elegidas

`install_in_background` es el único camino para aplicar una familia; un contador `Requests.latest` descarta los resultados de peticiones anteriores (`src/fonts.rs:Requests`). Solo el hilo de UI llama a `set_fonts` (`fonts::land`, una vez por fotograma desde `LumenApp::ui`).

```mermaid
stateDiagram-v2
    [*] --> SinPeticion
    SinPeticion --> Construyendo: install_in_background con una familia
    SinPeticion --> Lista: install_in_background con Fonts por defecto
    Construyendo --> Lista: offer con la generacion vigente
    Construyendo --> Descartada: llega una peticion mas nueva
    Lista --> Aplicada: land en el hilo de UI
    Aplicada --> Construyendo: otra familia elegida
    Descartada --> [*]
```

| De | A | Disparador | Guarda | Código |
|---|---|---|---|---|
| (cualquiera) | Construyendo | arranque con una familia guardada, o cambio de `appearance.fonts` en `LumenApp::ui` | `Fonts != Fonts::default()`; no bajo `cfg!(test)` | `install_in_background`, `LumenApp::with_config` |
| (cualquiera) | Lista | `Fonts::default()` (todo por defecto) | no hace falta escanear: ofrece `FontDefinitions::default()` | `install_in_background` |
| Construyendo | Lista | termina el hilo | `generation == Requests.latest` | `Requests::offer` |
| Construyendo | Descartada | termina el hilo | `generation != latest`: el resultado no se ofrece | `Requests::offer` |
| Lista | Aplicada | siguiente fotograma | `Requests::land` toma `ready`, llama a `set_fonts` y pide repintado | `fonts::land` |

Una familia que no se encuentra o no se carga **no falla**: `definitions` la deja fuera y esa ranura queda con la fuente de egui; el nombre se devuelve en `missing`, que nadie usa (ver [Opciones](README.md), preguntas abiertas). Hasta que la construcción termina se siguen mostrando las fuentes anteriores (uno o dos fotogramas, según el comentario de `install_in_background`).

## Estado de guardado de los ajustes

`LumenApp` compara los ajustes actuales con `saved` (los últimos escritos o leídos) al final de cada fotograma y al cerrar.

```mermaid
stateDiagram-v2
    [*] --> SinArchivo: el archivo existe y no se pudo leer, o no hay carpeta personal
    [*] --> Sincronizado: with_config
    Sincronizado --> Pendiente: un ajuste cambia
    Pendiente --> Sincronizado: save_settings escribe
    Pendiente --> ConError: save_settings falla
    ConError --> Sincronizado: el siguiente cambio se guarda
    ConError --> ConError: el siguiente cambio falla otra vez
    Sincronizado --> Sincronizado: on_exit escribe siempre
```

| De | A | Disparador | Guarda | Código |
|---|---|---|---|---|
| (inicio) | SinArchivo | `config::open` | `path = None`: **no se guarda nada en la sesión** y se muestra «Cannot read settings …» | `src/config.rs:open`, `Settings`; `LumenApp::with_config` (`error_after_load`) |
| (inicio) | Sincronizado | `with_config` | `app.saved = app.settings(true)` | `LumenApp::with_config` |
| Sincronizado | Pendiente | cualquier cambio de ajuste | `settings(false) != saved` | `LumenApp::save_settings` |
| Pendiente | Sincronizado | `end_frame` | lee otra vez el archivo, `Config::merge` y `Config::save` | `save_settings`, `Config::merge`, `Config::save` |
| Pendiente | ConError | falla la lectura, el renombrado o la escritura | `view.error = «Cannot save settings: …»`; `saved = settings` (no reintenta en cada fotograma) | `save_settings` |
| Sincronizado | Sincronizado | cerrar la ventana (`on_exit`) | escribe siempre, con tamaño de ventana, sesión y visitas (`with_window = true`) | `LumenApp::on_exit`, `save_settings(true)` |

## Hallazgos

- **Un error de guardado no se reintenta solo.** Tras un fallo, `saved` pasa a ser `settings`, de modo que el cambio que falló solo se vuelve a escribir cuando otro cambio distinto aparece o al cerrar (`on_exit` escribe siempre). El comentario del código lo dice («The next change tries again, not every frame»); es intencional. Lo recojo porque la persona ve el error en la línea roja pero Lumen no vuelve a intentarlo por sí mismo.
- **Ctrl+, con la ventana abierta reinicia su vista.** `Options::open` reconstruye el estado desde cero (conserva solo el `Catalogue`), así que pulsar Ctrl+, dentro de una lista vuelve a la lista de filas. > Inferred: es un efecto lateral aceptable, no un requisito; pendiente de confirmar por Angelbyte96.
