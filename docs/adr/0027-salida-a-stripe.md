# ADR-0027: Salida a Stripe sin NAT (Lambda de egreso)

- Estado: aceptada (2026-12-09)

## Contexto
Las Lambdas de negocio viven en subredes privadas sin NAT (ADR-0019); llegan a AWS por endpoints
privados. `kl-billing` necesita llamar a `api.stripe.com` para crear sesiones de Checkout y del
portal de clientes; sin salida a internet la llamada se quedaba colgada hasta el timeout (30 s).
Los webhooks no tienen el problema: Stripe entra por API Gateway.

## Opciones
- **NAT Gateway:** estándar y simple, pero da salida a internet a todas las Lambdas de la VPC y
  cuesta ≈ $35–45 USD/mes por zona más datos (más de $60 USD/mes en 2 zonas).
- **Sacar `kl-billing` de la VPC:** pierde el acceso privado a Aurora.
- **Payment Links:** sin cantidad por sucursal ni control de doble suscripción.
- **Lambda de egreso (elegida).**

## Decisión
`kl-stripe-egress` corre **fuera de la VPC**, no tiene acceso a la base de datos y solo acepta dos
operaciones (`checkout_session`, `portal_session`); cualquier otra se rechaza sin llamar a Stripe.
Su rol solo puede leer el secreto de Stripe. `kl-billing` la invoca (`KL_STRIPE_EGRESS_FN`, alias
`live`) por el endpoint privado de Lambda; su rol solo puede invocar ese alias. Timeout de 10 s
hacia Stripe y 15 s de la función.

## Consecuencias
- Costo: un endpoint de interfaz (≈ $7.70 USD/mes por zona) y dos alarmas; sin NAT.
- Menor privilegio: la red de datos sigue sin internet y la única pieza con salida no ve datos.
- Una pieza más que desplegar y monitorear; agregar una operación de Stripe exige cambiar la lista
  cerrada de `kl-stripe-egress`.
- En local (`KL_STRIPE_EGRESS_FN` vacío) `kl-billing` llama a Stripe directamente.
- Tras cambiar el secreto, publicar una versión nueva de ambas funciones (leen el secreto al arrancar).
