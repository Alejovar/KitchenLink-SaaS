# Runbook: Stripe (suscripciones)

Precios **por sucursal**, MXN + IVA (ADR-0018). Anual = 10 meses (2 gratis).

| Plan (sistema) | Nombre comercial | Mensual | Anual | Sucursales cobradas |
|---|---|---|---|---|
| `starter` | Esencial | $699 | $6,990 | 1 |
| `pro` | Pro | $1,499 | $14,990 | 1–3 (las activas) |
| `enterprise` | Cadena | $1,199 | $11,990 | las activas, mínimo 4 |

### Implementación (pago único con el primer cobro)

| Clave (`stripe_setup_prices`) | Producto | Precio |
|---|---|---|
| `starter` | Implementación – Plan Esencial | $3,500 |
| `pro` | Implementación – Plan Pro (primera sucursal) | $6,500 |
| `branch` | Implementación – Sucursal adicional (Pro, por cada una después de la primera) | $2,500 |

- Se agrega como línea extra en el mismo Checkout de la suscripción: un solo cargo a la tarjeta.
- Solo se cobra si el restaurante **nunca ha pagado** (no tiene `stripe_customer_id`) y se dio
  de alta a partir de `setup_fee_since`; los anteriores quedan exentos. Cadena se cotiza.
- Plan anual: si `stripe_setup_coupon` tiene un cupón (50 %, duración *una vez*, limitado a los
  productos de implementación Esencial y Pro), se aplica en el Checkout. La sucursal adicional
  no lleva descuento.

## 1. En Stripe (modo de prueba / sandbox)

1. Un producto por plan con dos precios recurrentes en MXN (mensual y anual), *per unit*, impuesto *exclusive*.
1. Tres productos de implementación con precio **único** en MXN (tabla de arriba) y, opcional, el cupón del plan anual.
2. Webhook a `https://<dominio>/v1/billing/stripe/webhook` con los eventos
   `checkout.session.completed`, `customer.subscription.created`, `customer.subscription.updated`,
   `customer.subscription.deleted`, `invoice.paid`, `invoice.payment_failed`.
3. Activar el portal de clientes (Configuración → Billing → Customer portal).

## 2. En AWS

Secreto (lo hace una persona, nunca se versiona):

```
aws secretsmanager put-secret-value --profile kitchenlink --region mx-central-1 \
  --secret-id kl-<env>-stripe --secret-string '{"api_key":"sk_test_…","webhook_secret":"whsec_…"}'
```

Precios en `infra/terraform/envs/<env>/terraform.tfvars` (no versionado; los `price_…` no son secretos):

```
stripe_prices = { starter_monthly = "price_…", starter_annual = "price_…", pro_monthly = "price_…",
                  pro_annual = "price_…", enterprise_monthly = "price_…", enterprise_annual = "price_…" }
```

`terraform plan` / `apply` exporta `KL_STRIPE_PRICES` y `KL_PUBLIC_BASE_URL` a las Lambdas. `kl-billing`
y `kl-stripe-egress` leen el secreto al arrancar: tras cambiarlo, publicar una versión nueva de ambas o esperar a
que se reciclen. Las llamadas a Stripe salen por `kl-stripe-egress` (fuera de la VPC, ADR-0027).

## 3. Prueba

Gerente → **Suscripción** → elegir plan → tarjeta `4242 4242 4242 4242`, fecha futura, CVC cualquiera.
Esperado: regreso a `/app/manager_billing?billing=ok`, plan y estado **Activa** en segundos.
Pago fallido: en Stripe, *Billing → Subscriptions → … → Update payment method* con `4000 0000 0000 0341`
y adelantar la factura con un *test clock* → estado **Pago pendiente** (gracia de 7 días) → `enforce_grace` suspende.

## Plan personalizado (negociado)

El gerente pulsa **Hablar con ventas** (correo a ventas@kitchenlink.site con su subdominio y sucursales).
Cerrado el trato, en Stripe: *Customers → Create subscription* con un precio nuevo solo para ese cliente y
en **Metadata de la suscripción**:

| Clave | Valor |
|---|---|
| `tenant_id` | UUID del restaurante (consola de plataforma) |
| `kl_plan` | `enterprise` (o `pro` / `starter` si se negoció sobre esos límites) |

El webhook activa el restaurante y le asigna el plan de `kl_plan` porque el precio no está en el catálogo
(también acepta `kl_plan` en la metadata del precio). Un precio de catálogo siempre gana sobre la metadata;
`trial` nunca se asigna desde Stripe. El cliente ve su precio y facturas en **Administrar pago**.

## Reglas

- Solo llaves `sk_test_` fuera de producción. Nunca pegar llaves en tickets, chats ni commits.
- Un tenant con suscripción activa no puede crear otra: los cambios de plan van por el portal.
- Al agregar o quitar sucursales, la cantidad no se ajusta sola todavía (pendiente: actualizar `quantity`).
