# Runbook: restaurar Aurora a un punto en el tiempo

Aurora guarda un respaldo continuo (`backup_retention_days`: 7 días en dev y staging, 35 en prod).
Con él se puede crear un clúster **nuevo** con los datos de cualquier segundo dentro de ese
periodo. El clúster original no se toca.

## Cuándo
- Alguien borró o dañó datos (error humano, bug, migración fallida).
- Simulacro periódico para comprobar que los respaldos sirven (recomendado: cada mes).

## Pasos

```bash
A="aws --profile kitchenlink --region mx-central-1"
SRC=kl-<env>-c1-aurora
NEW=kl-<env>-c1-restore-<fecha>

# 1. Ventana disponible
$A rds describe-db-clusters --db-cluster-identifier $SRC \
  --query 'DBClusters[0].[EarliestRestorableTime,LatestRestorableTime]'

# 2. Restaurar (usa --restore-to-time 2026-12-10T01:00:00Z para un momento exacto)
$A rds restore-db-cluster-to-point-in-time --source-db-cluster-identifier $SRC \
  --db-cluster-identifier $NEW --use-latest-restorable-time \
  --db-subnet-group-name kl-<env>-c1-db --vpc-security-group-ids <sg de la base> \
  --kms-key-id <llave KMS de datos> \
  --serverless-v2-scaling-configuration MinCapacity=0,MaxCapacity=1,SecondsUntilAutoPause=900

# 3. Agregarle una instancia (sin esto el clúster no acepta conexiones)
$A rds create-db-instance --db-instance-identifier $NEW-writer \
  --db-cluster-identifier $NEW --db-instance-class db.serverless --engine aurora-mysql

# 4. Para consultarlo con el Data API: habilitarlo y crear su secreto administrado
$A rds modify-db-cluster --db-cluster-identifier $NEW --enable-http-endpoint \
  --manage-master-user-password --apply-immediately
```

## Después
- **Verificar:** comparar conteos y registros clave contra lo esperado (ver la prueba P9 en
  `docs/entrega`).
- **Recuperar datos:** copiar solo las filas afectadas del clúster restaurado al original, o en un
  desastre total, apuntar la aplicación al clúster nuevo (variable `KL_DB_CLUSTER_ARN` y secreto)
  y aplicar Terraform.
- **Borrar** el clúster restaurado al terminar. No lo gestiona Terraform, así que
  `terraform destroy` **no lo elimina**:

```bash
$A rds delete-db-instance --db-instance-identifier $NEW-writer
$A rds delete-db-cluster --db-cluster-identifier $NEW --skip-final-snapshot
```

## Simulacro del 9 de diciembre de 2026 (dev)

El clúster `kl-dev-c1-restore-test` se restauró del último punto disponible y se dejó, pausado,
como evidencia hasta el 16 de diciembre (etiqueta `kl:delete-after`). **Borrarlo a mano ese día.**
Resultados en la prueba P9 del informe.
