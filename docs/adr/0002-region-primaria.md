# ADR 0002: Region primaria

## Contexto

La operación objetivo está en México y la disponibilidad regional condiciona el diseño.

## Decisión

Usar mx-central-1 como región primaria. API Gateway WebSocket sustituye IoT Core, que no está disponible.

## Alternativas descartadas

IoT Core MQTT; región primaria fuera de México.

## Consecuencias

Están verificados Lambda, API Gateway, Cognito User Pools, Aurora MySQL Serverless v2 3.04.3+/3.08.0+, DynamoDB, SQS, WAF regional, KMS y Secrets Manager. Pendientes de verificar: Lambda arm64, RDS Proxy, EventBridge, Step Functions, DynamoDB global tables y emparejamiento Aurora Global. La región secundaria propuesta us-east-2 sigue sin validar. Verificar las cuotas vigentes de HTTP API para la cuenta y región antes del despliegue.

## Estado

Aceptada como diseño; implementación y despliegue sujetos a las verificaciones indicadas.
