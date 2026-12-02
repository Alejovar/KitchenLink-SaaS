# ADR 0016: Facturacion

## Contexto

El SaaS necesita estado de suscripción derivado de Stripe.

## Decisión

Verificar firma del webhook y deduplicar en billing_events. Estados ACTIVE, GRACE y SUSPENDED; gracia de siete días. `infra/terraform/envs/*/main.tf` programa `kl-billing` con `task=enforce_grace` cada hora; `services/billing/src/main.rs` la ejecuta. CFDI queda como adaptador hasta contratar PAC.

## Alternativas descartadas

Confiar en redirección del navegador; facturar sin deduplicación.

## Consecuencias

Probar eventos fuera de orden y reintentos; no prometer CFDI hasta integrar PAC.

## Estado

Implementada en código y programación Terraform; sin despliegue en AWS.
