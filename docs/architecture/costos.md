# Modelo de costo por tenant y mes

Copiar la tabla por entorno y región. Completar volúmenes medidos, precio regional y **fecha** de consulta antes de decidir presupuesto. No hay precios supuestos.

| Componente | Supuesto editable de volumen | Fórmula mensual | Precio unitario (verificar con fecha) | Fuente oficial |
|---|---|---|---|---|
| Lambda | invocaciones N, duración media s, memoria GB | N×precio solicitud + N×s×GB×precio GB-s |  |  [Lambda](https://aws.amazon.com/lambda/pricing/) |
| HTTP API | solicitudes H | H×precio solicitud |  |  [API Gateway](https://aws.amazon.com/api-gateway/pricing/) |
| WebSocket | mensajes M, minutos conexión C | M×precio mensaje + C×precio minuto |  |  [API Gateway](https://aws.amazon.com/api-gateway/pricing/) |
| Aurora | ACU-h A, almacenamiento GB-mes B, I/O I | A×precio ACU-h + B×precio GB + I×precio I/O |  |  [Aurora](https://aws.amazon.com/rds/aurora/pricing/) |
| RDS Proxy opcional | capacidad-h P | P×precio capacidad-h |  |  [RDS Proxy](https://aws.amazon.com/rds/proxy/pricing/) |
| DynamoDB | RRU R, WRU W, GB-mes D | R×precio RRU + W×precio WRU + D×precio GB |  |  [DynamoDB](https://aws.amazon.com/dynamodb/pricing/) |
| S3 | GB-mes S, solicitudes Q | S×precio GB + Q×precio solicitud |  |  [S3](https://aws.amazon.com/s3/pricing/) |
| Transferencia | GB por destino T | suma(T×precio destino) |  |  [Transferencia](https://aws.amazon.com/ec2/pricing/on-demand/) |
| CloudFront | requests F, GB salida G | F×precio request + G×precio GB |  |  [CloudFront](https://aws.amazon.com/cloudfront/pricing/) |
| KMS | llaves K, solicitudes X | K×precio llave + X×precio solicitud |  |  [KMS](https://aws.amazon.com/kms/pricing/) |
| Cognito | MAU U | U×precio MAU según nivel |  |  [Cognito](https://aws.amazon.com/cognito/pricing/) |
| EventBridge/SQS | eventos E, solicitudes J | E×precio evento + J×precio solicitud |  |  [EventBridge](https://aws.amazon.com/eventbridge/pricing/), [SQS](https://aws.amazon.com/sqs/pricing/) |
| Red y observabilidad | endpoint-h, GB, logs, métricas | suma por dimensión regional |  |  [PrivateLink](https://aws.amazon.com/privatelink/pricing/), [CloudWatch](https://aws.amazon.com/cloudwatch/pricing/) |

Separar costo fijo de plataforma (ACU mínima, endpoints, secretos, dominios, alarmas) y costo variable atribuible. `margen_por_tenant = precio_del_plan − costo_variable_por_tenant − costo_fijo_total / tenants_activos`. Medir tráfico y tiempos reales con k6, CloudWatch y Cost Explorer. Incluir impuestos, descuentos y región secundaria según el contrato comercial. El precio de cada plan es una decisión comercial pendiente.


## Volúmenes por tenant (cómo llenar la columna de supuestos)

Variables del restaurante: `T` terminales (mesero, cocina, barra, caja), `h` horas de servicio al
día, `d` días al mes, `C` comandas al día, `P` cobros al día, `E` eventos relevantes por minuto
en hora pico (medir; en la prueba local, 6/min con una comanda cada 10 s).

| Volumen | Fórmula (WebSocket) | Referencia polling (PHP) |
|---|---|---|
| Solicitudes HTTP API `H` | `d × (C × 4 + P × 6 + T × h × 60 × E_prom × f_refetch + logins)` | `d × T × h × 60 × (12 + 8.6)` |
| Invocaciones Lambda `N` | `≈ H` (+ authorizer: `H / aciertos_de_caché`) | `≈ H` |
| Mensajes WebSocket `M` | `d × T × h × 60 × (E_prom + 2 pings + acks)` | 0 |
| Minutos de conexión `C_ws` | `d × T × h × 60` | 0 |
| Aurora | ACU-h medidas en CloudWatch (`ServerlessDatabaseCapacity`), repartidas por % de solicitudes del tenant | — |

`E_prom` es el promedio diario de eventos/min (bastante menor que el pico); `f_refetch` ≈ 1
(cada evento dispara una reconsulta por terminal suscrita). Con los datos de
`tests/load/RESULTS-local.md`, el modelo WebSocket hace la mitad de consultas que el polling con 6
eventos/min y ~5 % fuera del pico. El costo de mensajes y minutos de conexión se suma y debe
compararse con las solicitudes ahorradas usando precios verificados.

**Pendiente:** reemplazar las referencias locales con mediciones de la etapa `dev` en AWS (k6
`dinner_peak.js` y `polling_vs_ws.js`) antes de fijar precios de planes.
