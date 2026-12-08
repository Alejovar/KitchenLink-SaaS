# ADR-0021: Cotizador de equipo en la landing

- Estado: aceptada (2026-12-08)

## Contexto
Además del software, los restaurantes preguntan qué equipo necesitan y cuánto cuesta. El usuario
pidió las tres variantes juntas:
- paquetes armados;
- un configurador con total estimado;
- una solicitud de cotización formal.

Para el almacenamiento dejó la decisión abierta.

## Decisión
- **Página** `/equipo/` (enlazada desde la landing):
  - 3 kits: Básico, Completo y Cadena.
  - Configurador por sucursal: meseros, pantallas de cocina y barra, cajas, sucursales, tipo de
    impresora y cajón de dinero.
  - Formulario de solicitud.
- **Catálogo y precios** en `services/tenants/src/quotes.rs`, servido en
  `GET /v1/tenants/quotes/catalog`. Son **precios de referencia** con IVA:
  - Salen de rangos observados en tiendas en línea de México (Walmart, Office Depot, Amazon,
    Mercado Libre, tiendas de punto de venta), consultados el 2026-12-08.
  - Se muestran el precio, el rango y las fuentes. No son precios de venta: la cotización formal
    la confirma una persona.
  - Una prueba unitaria verifica que cada precio caiga dentro de su rango.
- **Equipo sugerido:**
  - Meseros: Galaxy Tab A9 8.7".
  - Cocina, barra y caja: Galaxy Tab A9+ 11", con soporte de pared o base de mostrador.
  - Impresora de 80 mm: 3nStar RPT008 o Epson TM-T20III.
  - Cajón: 3nStar CD350.
- **El servidor recalcula el estimado** con la configuración recibida e ignora cualquier total
  que mande el cliente. El cálculo en el navegador es solo para mostrarlo.
- **Almacenamiento:** tabla DynamoDB nueva `leads`.
  - Bajo demanda, `pk = "QUOTE"`, `sk = <ms>-<aleatorio>`, con TTL de 1 año.
  - La consola las lista con un Query ordenado, sin Scan.
  - Se descartaron una tabla nueva en MySQL (cambio de esquema) y el envío por correo con SES
    (servicio nuevo con verificación de dominio).
- **Bandeja** en la consola de plataforma, sección "Cotizaciones":
  - `GET /v1/tenants/quotes/requests`: listado, solo superadmin.
  - `PUT /v1/tenants/quotes/requests/{qid}`: cambia el estado (Nueva, Contactado, Ganada o Perdida)
    y guarda una nota interna.
- **Antiabuso:** campo trampa, aceptación del aviso de privacidad y un límite de 5 solicitudes por
  IP por hora y 100 por día en total (tabla `usage`; si el contador falla, se rechaza).

## Consecuencias
- Hay que revisar los precios de referencia antes de presentarlos. Se cambian en un solo lugar
  (`quotes.rs`), y la fecha de consulta se muestra en la página.
- No hay aviso por correo de solicitudes nuevas: se revisan en la consola.
- Costo: la tabla bajo demanda y una alarma de throttling más en CloudWatch.
