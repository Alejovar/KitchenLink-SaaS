# ADR-0023: Mejoras al reconocimiento facial sin cambiar de modelo ni de esquema

- Estado: aceptada (2026-12-08)

## Contexto
El reconocimiento usa face-api.js 0.22.2 (TinyFaceDetector, 68 puntos "tiny" y
FaceRecognitionNet de 128 dimensiones). Tenía cuatro debilidades:
- Una sola muestra por empleado, así que fallaba con otra postura o con otra luz.
- La decisión salía de un solo cuadro.
- No había ningún control de calidad.
- No había prueba de vida: una foto podía pasar.

Se evaluaron otras opciones:
- **Amazon Rekognition:** tiene costo por llamada, requiere enviar fotos a AWS y no se verificó si
  está disponible en mx-central-1.
- **Otro modelo (ArcFace u otros):** obliga a volver a enrolar a todos, cambia la dimensión del
  descriptor y algunos modelos tienen licencia no comercial.

Para la demo del 2026-12-16 se eligió mejorar el sistema actual.

## Decisión
- **Varias muestras por empleado** (`kl-biometric`):
  - El enrolamiento acepta `descriptors` con 1 a 7 muestras (`MAX_SAMPLES`).
  - Todas se cifran juntas con AES-256-GCM en la misma fila de `face_templates`. 7 × 512 B más
    16 B de etiqueta caben en `varbinary(4096)`, así que **no hay cambio de esquema**.
  - Las plantillas existentes (una muestra) se siguen leyendo igual.
  - El servidor rechaza muestras que no parecen de la misma persona (distancia mayor a 0.6 entre
    cualquier par).
- **Votación entre cuadros:**
  - El checador, el kiosco y el login facial aceptan `descriptors` con 1 a 5 cuadros
    (`MAX_FRAMES`).
  - Cada cuadro se compara con `best_match`, con el umbral de 0.5 y el margen de 0.05 de siempre.
  - Se acepta solo si una mayoría estricta de cuadros elige al mismo empleado y ningún cuadro
    elige a otro. Si hay desacuerdo, el resultado es "ambiguo" y se pide reintentar o usar el
    registro manual.
  - `descriptor` con un solo cuadro se sigue aceptando por compatibilidad.
- **Navegador** (`src/js/face_capture.js`, compartido por el checador, el login facial y el
  enrolamiento):
  - **Calidad:** confianza del detector, tamaño de la cara, giro (posición de la nariz entre los
    ojos) y luz media de la zona de la cara. Le dice a la persona qué corregir.
  - **Prueba de vida por parpadeo:** usa la apertura de los ojos, relativa a la de la propia
    persona. Después del parpadeo se toman 3 cuadros con los ojos abiertos.
  - **Enrolamiento guiado:** 5 muestras (de frente, a la izquierda, a la derecha, con la barbilla
    arriba y de frente otra vez).
  - **Login facial:** primero pide el PIN y después captura. Si falla, borra el PIN para no
    repetir uno equivocado (que además consumiría intentos del límite).

## Consecuencias
- Los empleados ya enrolados con una sola muestra funcionan igual. Para aprovechar la mejora hay
  que **volver a registrar su rostro** en Usuarios.
- El parpadeo se verifica en el navegador. Quien llame al API directamente puede saltarlo:
  - En el checador, eso exige un token de kiosco (ADR-0022).
  - En el login facial, exige además el PIN.
  - No sustituye un anti-spoofing profesional: un video de la persona sí parpadea.
- Siguiente paso posible: `@vladmandic/human`, con su modelo anti-spoofing, o Rekognition Face
  Liveness. Cualquiera de los dos requiere su propio ADR, por costo y privacidad.
