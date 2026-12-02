# Migración del esquema PHP

Solo un operador autorizado en ventana acordada; nunca usar datos ni `.env` del repo PHP en esta documentación. En una copia primero: snapshot Aurora o respaldo verificado, checksum y conteo de filas, lista de aplicaciones conectadas, hora UTC y procedimiento de restauración ensayado.

`db/legacy/migrate.sh` añade `--default-character-set=utf8mb4` al cliente MySQL; `db/build_schema.sh` lo usa para cliente y `mysqldump`.

```sh
export MYSQL='mysql --defaults-extra-file=<ARCHIVO_SEGURO> -h <HOST> KitchenLink'
db/legacy/migrate.sh status
db/legacy/migrate.sh up
db/legacy/migrate.sh status
```

`up` aplica 01–06 y es idempotente; 07 queda reservado para después del retiro PHP. Verificar InnoDB, utf8mb4_unicode_ci, tenant_id/branch_id, índices únicos por tenant, version, cantidad de registros y DEFAULT del piloto. Probar login PHP y Rust, mesa y cobro con contrato de oro en entorno de ensayo. Configurar `KL_DB_SESSION_TZ` explícitamente y comprobar fechas en UTC. Aplicar grants equivalentes a `local/mysql/03_grants.sql`: app solo SELECT/INSERT en `audit_log`, sin UPDATE/DELETE ni privilegios de ALTER; comprobar `SHOW GRANTS FOR '<USUARIO_APP>'@'%'` con el host real. Si falla, detener tráfico y restaurar snapshot o usar `db/legacy/migrate.sh down <ULTIMO_PASO>` en orden inverso, previa evaluación de datos escritos tras la migración. La prueba local de ida/vuelta está en `db/legacy/test_roundtrip.sh`.
