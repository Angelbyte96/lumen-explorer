---
title: Añadir un esquema de color
owner: Angelbyte96
sources:
  - src/ui/theme.rs
  - src/ui/backdrop.rs
  - src/ui/scenes.rs
  - src/ui/options.rs
  - scripts/ui-sandbox.sh
  - .github/workflows/windows.yml
verified: 889d777
status: current
---

# Añadir un esquema de color

Un esquema es una paleta en `src/ui/theme.rs` y, si quieres, una escena animada en `src/ui/scenes.rs`. Estos esquemas van compilados en Lumen. Si solo quieres tus colores, sin escena y sin compilar, crea un [tema de usuario](user-themes.md).

La forma más corta es darle a un agente el prompt de abajo. Las secciones siguientes son la referencia que el agente lee, y sirven igual para hacerlo a mano.

## El prompt

Cópialo, rellena las cuatro primeras líneas y pégalo en tu agente, abierto en la raíz del repositorio.

```text
Añade a Lumen un esquema de color nuevo.

- Nombre: <nombre>
- Idea: <una frase: "lluvia de noche en una ciudad", "papel y tinta"...>
- Colores: <hex de fondo, texto y acento, o "elígelos tú">
- Escena animada: <no | qué se mueve detrás de los paneles>

Lee entero docs/features/options/new-scheme.md y síguelo. Antes de escribir
código, mira en src/ui/theme.rs el esquema existente más parecido y, si hay
escena, las funciones de src/ui/scenes.rs.

1. Describe la idea en pocas líneas: un protagonista, dos o tres elementos de
   apoyo, cómo se mueve cada uno y una paleta de 3 a 5 colores.
2. Trabaja en una rama feat/<nombre>-scheme desde main. Escribe primero el
   test de la paleta y comprueba que falla.
3. Añade el esquema en todos los sitios de la tabla "Qué se toca".
4. Pasa todos los tests. Si falla uno de contraste, corrige la paleta o la
   escena; no cambies el test, sus límites ni PANEL_OPACITY.
5. Abre Lumen con scripts/ui-sandbox.sh, elige el esquema y mira capturas de
   las vistas, la vista previa, un menú y un diálogo. Si hay escena, mira
   también dos momentos distintos. Corrige y vuelve a mirar al menos una vez.
6. Actualiza la documentación y haz el commit. No hagas push ni abras el pull
   request sin que yo lo confirme.

Al terminar, dime qué colores cambiaste para cumplir el contraste, qué
comprobaste en pantalla y qué quedó sin comprobar.
```

## Qué se toca

| Archivo | Cambio |
|---|---|
| `src/ui/theme.rs` | La variante en `Scheme`, al final de `Scheme::ALL` (sube el tamaño del array), su nombre en `Scheme::name` y su `Palette` en `Scheme::palette` |
| `src/ui/theme.rs`, tests | El nombre en `the_schemes_are_…` y un test propio que fije sus colores. Si es claro, añádelo a `light` en `every_other_scheme_looks_the_same_…` |
| `src/ui/backdrop.rs`, `src/ui/scenes.rs` | Solo con escena: ver [La escena](#la-escena) |
| `README.md` | El nombre en el punto **Color Scheme** y, con escena, en **Animated Backdrop** |
| `docs/` | La lista de nombres y el «otros nueve» de [data.md](data.md), y el número de esquemas en [README.md](README.md) y en el [glosario](../../glossary.md) |

La ventana Opciones, el archivo de ajustes y la mayoría de los tests recorren `Scheme::ALL`, así que recogen el esquema nuevo sin tocarlos. Los nombres propios no se traducen.

## La paleta

| Campo | Dónde se ve |
|---|---|
| `dark` | Si parte de los colores oscuros o claros de egui |
| `background` | Paneles y ventana |
| `surface` | Menús y ventanas emergentes |
| `inner` | Dentro de los campos de texto |
| `widget` | Botones en reposo, muy cerca de `background` |
| `frame` | Borde de botones y ventanas: `glass_frame(acento)` |
| `border` | Separadores |
| `text`, `strong` | Texto normal; texto resaltado y títulos |
| `accent`, `on_accent` | Filas elegidas y botón principal; texto encima |
| `link` | Enlaces y letras encontradas en una búsqueda |
| `warning`, `error` | Avisos y errores |

Los tests exigen, entre otras cosas:

| Regla | Mínimo |
|---|---|
| Texto sobre el panel, y texto sobre el acento | 4.5:1 |
| Texto normal en una fila elegida (acento al 50 %) | 3.5:1 |
| Texto seleccionado en un campo | 7:1 |
| Letras encontradas sobre una fila elegida | 2:1 |
| Botón frente al panel | menos de 1.3:1 |

Un acento muy claro suele fallar en el texto seleccionado. La solución es oscurecer un poco `accent` y dejar el tono original en `frame`, como hace Aurora: `#5CF2B8` en los marcos y `#52DAA6` en la selección.

## La escena

Una escena es una función que pinta una malla de egui para el segundo `t`. El reloj, los fps, las pausas, el velo y los paneles translúcidos ya están resueltos.

1. Añade la variante a `Scene` y su rama en `Scene::paint` (`src/ui/backdrop.rs`).
2. Escribe la función en `src/ui/scenes.rs`, con la firma `(mesh, rect, t)` de las demás.
3. Devuélvela en `Scheme::scene` (`src/ui/theme.rs`). Con eso aparecen las filas **Animated Backdrop** y **Backdrop Motion** al usar el esquema.

Reglas:

- **Cubre todo `rect` con un fondo opaco primero.** Lo demás va encima, en orden.
- **Todo sale de `t` y del tamaño.** Sin estado ni azar: para repartir cosas, usa `hash`. El mismo segundo da siempre la misma imagen.
- **Mide en partes del ancho y del alto**, para que sirva a cualquier tamaño.
- **Movimiento lento y continuo.** Debe verse bien a 12 fps y también quieta.
- **Lo brillante, a los lados.** El velo oscurece el centro, donde está la lista.
- **Nada salta a la vista.** Lo que cruza la ventana empieza y termina fuera de ella, o transparente.
- **La luz, donde no moleste.** Lo grande y claro (una luna) va bajo y a un lado: arriba están las filas.
- **Hasta 10 000 vértices.** Ayudan `sky` (fondo), `haze` (nube de luz), `disc`, `fan` (punto suave), `stars` y `join` (bandas entre columnas).

El test `every_schemes_scene_covers_the_window_moves_and_leaves_text_readable` recorre los esquemas con escena y comprueba el tamaño, los huecos, que se mueva sin saltos y que el texto llegue a 4.5:1 en una cuadrícula de puntos y varios segundos. Es una muestra: mira también las capturas.

## Flujo de trabajo

1. **Rama** desde `main`: `git switch -c feat/<nombre>-scheme`.
2. **Test primero**, y que falle por lo que falta.
3. **Código**, siguiendo las tablas de arriba. No ejecutes `cargo fmt`: el repositorio no usa su formato.
4. **Comprobaciones**, las dos sin errores ni avisos:

   ```sh
   cargo test
   cargo clippy --all-targets
   ```

5. **En pantalla**, en una sesión aislada de tus ajustes:

   ```sh
   cargo build --release
   scripts/ui-sandbox.sh start target/release/lumen
   scripts/ui-sandbox.sh shot      # imprime la ruta de la captura
   scripts/ui-sandbox.sh stop
   ```

   Ctrl+, abre Opciones. Los requisitos están en [Puesta en marcha local](../../operations/local-setup.md#probar-la-interfaz-en-una-sesión-remota).
6. **Documentación** en el mismo cambio.
7. **Commit** en inglés y con prefijo: `feat(theme): add the <Nombre> color scheme`. Si hay escena, en un commit aparte.
8. **Pull request** a `main`. El CI compila y prueba en Windows y en Linux, y pasa clippy; se fusiona con el CI en verde.
9. **Publicación**, aparte: [Publicación y reversión](../../operations/deploy-and-rollback.md).
