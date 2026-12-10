# ADR 0018: Precios de los planes (México)

## Contexto

Los planes y límites (ADR-0009) no tenían precio. Referencias de mercado consultadas el 2026-12-02. Son fuentes secundarias y deben confirmarse con cada proveedor:

- POS básicos: Mercado Pago desde $149/mes y Alegra POS desde $199/mes.
- Meniu: $754 (Lite) y $1,102 (Pro) MXN/mes, según su propio blog.
- Parrot: $1,800 / $2,100 / $2,800 MXN/mes + IVA, según el blog de un competidor; su página oficial es pos.parrotsoftware.io/planes.
- Soft Restaurant: se cotiza con distribuidores.

## Decisión

Precio de lista mensual en MXN **+ IVA**, cobrado **por sucursal activa**. Fuente única: `Plan::price()` en `crates/kl-core/src/plan.rs`.

| Plan (clave) | Precio | Sucursales | Para quién |
|---|---|---|---|
| Prueba (`trial`) | Gratis 14 días | 1 | Evaluación |
| Esencial (`starter`) | $699 al mes | 1 | Fondas, taquerías, cafeterías |
| **Pro** (`pro`), el recomendado | $1,499 por sucursal | 1–3 | Restaurante con servicio completo |
| Cadena (`enterprise`) | Desde $1,199 por sucursal, mínimo 4 | 4+ | Cadenas; contrato y precio negociado |

- **Plan anual:** se pagan 10 meses por 12 (~17 % de descuento).
- **Implementación** (pago único con el primer cobro, + IVA): Esencial $3,500 (remota); Pro $6,500 la primera sucursal y $2,500 cada adicional (incluye visita); Cadena se cotiza. 50 % de descuento en Esencial y en la primera sucursal de Pro si se contrata el plan anual. Los clientes existentes migran sin costo. Referencia: Wansoft cobra $7,672 a $16,000 de instalación; Soft Restaurant la cotiza aparte (actualización del 9 de diciembre de 2026).
- **Pro** queda entre los POS básicos y Parrot: incluye KDS, tiempo real, inventario, asistencia facial y modo offline.
- **Cadena** es el plan personalizado. Baja el precio por sucursal a cambio de volumen y contrato anual, e incluye SLA, soporte prioritario, onboarding y facturación CFDI.

## Alternativas descartadas

- **Precio por usuario:** penaliza la rotación de meseros.
- **Precio fijo sin importar las sucursales:** las cadenas pagarían lo mismo que un local.
- **Comisión por venta:** compite con la del procesador de pagos.

## Consecuencias

- El dashboard calcula el ingreso mensual de lista (MRR). Para Cadena es una estimación: el precio real es el del contrato.
- Para guardar el precio de cada contrato hace falta una columna nueva. Es un cambio de esquema y queda pendiente de aprobación.
- El margen debe validarse con `docs/architecture/costos.md` usando precios de AWS verificados y mediciones en `dev`, además de la comisión vigente de Stripe en México.
- Los precios de Stripe (`price id` por plan) deben crearse con estos montos.

## Estado

Aceptada por el dueño del producto el 2026-12-08. Los precios de Parrot y Meniu provienen de fuentes secundarias; reconfirmarlos antes de usarlos en material comercial.
