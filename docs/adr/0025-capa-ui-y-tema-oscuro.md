# ADR-0025: Capa común de UI y tema claro/oscuro

- Estado: aceptada (2026-12-08)

## Contexto
- Las 17 pantallas del sistema tienen cada una su CSS heredado: unas 13 mil líneas con colores
  fijos.
- Cada pantalla dibujaba el sidebar, el reloj y los botones a su manera. Por ejemplo, la hostess
  usaba botones azules y el reloj tenía cinco formatos distintos.
- El usuario pidió una UI coherente y un tema oscuro y claro.
- Reescribir todo el CSS es inviable antes de la demo (2026-12-16).

## Decisión
- **Capa común `src/css/kl-ui.css`:**
  - Se carga después de la hoja de cada pantalla.
  - Define los colores del sistema en variables `--kl-*`, con valores para tema claro y oscuro.
  - Unifica sidebar, reloj, títulos, campos, tablas, modales y la barra inferior.
  - Sus selectores llevan `html[data-theme]` para ganar a las hojas heredadas.
- **`src/js/kl/theme.js`:**
  - Se carga en el `<head>`, síncrono, y pone `data-theme` en `<html>` antes de pintar, para evitar
    el parpadeo de tema.
  - La preferencia se guarda por dispositivo en `localStorage`. Por defecto el tema es claro.
- **`kl/page.js`**, que cargan todas las pantallas:
  - Pone la marca en el sidebar (logo y área).
  - Agrega el botón de tema.
  - Muestra el indicador de conexión y de pendientes dentro del sidebar; antes flotaba y tapaba
    botones.
  - Muestra un solo reloj con el mismo formato en todas las pantallas. Reemplaza el
    `#liveClockContainer` viejo para que los relojes propios de cada pantalla queden sin efecto.
- **Tema oscuro generado** con `frontend/scripts/gen_dark_css.py`:
  - **Qué lee:** cada hoja de estilos y los bloques `<style>` de las páginas. Escribe
    `css/dark/*.css` solo con las declaraciones de color, re-mapeadas en HSL:
    - fondos claros → superficies oscuras;
    - texto oscuro → texto claro;
    - bordes claros → bordes sutiles;
    - los colores de estado se conservan.
  - **Cascada:** los selectores van bajo `:where(html[data-theme="dark"])`, que no suma
    especificidad, así que la cascada original se respeta.
  - **Estilos en línea:** los más comunes, del HTML y del JS, se cubren con selectores de atributo
    y `!important`, en `dark/_inline.css`.
  - **Cuándo regenerar:** tras editar cualquier CSS. Lo generado no se edita a mano.
- **Service worker:**
  - Pasa a "red primero" para la interfaz, con la caché solo como respaldo sin conexión.
  - Borra las cachés viejas al activarse.
  - Antes servía la caché primero y nunca la limpiaba, así que los navegadores podían quedarse
    con versiones viejas tras un despliegue.

## Consecuencias
- **CSS nuevo:** debe usar las variables `--kl-*` para funcionar en ambos temas sin generar nada.
- **Estilos en línea:** los que no estén en la tabla de `gen_dark_css.py` pueden verse claros en
  tema oscuro. Se agregan a la tabla cuando aparezcan.
- **Costo:** de 3 a 5 archivos chicos más por página (CSS oscuro, `kl-ui.css` y `theme.js`), cacheados por CloudFront y por el
  service worker.
