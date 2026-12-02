# Ejecución local para Claude

Se requiere Docker Compose en el host y Python 3. El PHP original se monta **solo lectura** desde `../../../KitchenLink`; no se usa ni se copia su `.env`. Ejecutar desde la raíz de `KitchenLink-SaaS`:

```sh
docker compose -f local/legacy-php/docker-compose.yml down -v
docker compose -f local/legacy-php/docker-compose.yml up -d --build
docker compose -f local/legacy-php/docker-compose.yml ps
curl -i http://127.0.0.1:8081/src/php/login_handler.php
python3 tests/contract/run.py capture --base-url http://127.0.0.1:8081
```

`down -v` destruye exclusivamente el volumen efímero de esta composición. El `curl` GET debe devolver 405; comprueba que nginx y PHP respondan. Revisar los 55 archivos `tests/contract/golden/*.json` y cualquier `ERROR` de captura antes de versionarlos. El script SQL de inicio aplica `init.sql`, `migration_waste.sql`, `migration_facial_attendance.sql`, `migration_users_autoincrement.sql` y luego `seed_test.sql`, en ese orden.

Preparar Rust con su base recién sembrada desde `db/seed/dev_seed.sql` y las migraciones del proyecto. La captura y la comparación deben comenzar desde estados equivalentes. Ejecutar:

```sh
python3 tests/contract/run.py compare --base-url http://127.0.0.1:3000 --dev-principal
# O con Cognito y token real de la etapa dev:
python3 tests/contract/run.py compare --base-url https://API_DEV --tenant demo
```

La opción `--dev-principal` exige que el servidor local habilite explícitamente ese encabezado; no usarla en AWS. Si falla un caso con `extract`, comprobar primero el cuerpo real de la respuesta anterior. Los IDs de base entre PHP y Rust pueden diferir; el runner extrae `order_id` y `detail_id` de cada ejecución.

El caso de turno cerrado usa un fixture separado. Reiniciar la base PHP con `down -v`/`up -d`, luego cerrar el turno en esa base efímera (la contraseña siguiente es solo el valor local de ejemplo):

```sh
docker compose -f local/legacy-php/docker-compose.yml exec -T db mysql -uroot -pkl_local_root_pw KitchenLink -e "UPDATE cash_shifts SET status='CLOSED', end_time=UTC_TIMESTAMP() WHERE status='OPEN'"
python3 tests/contract/run.py capture --fixture shift-closed --base-url http://127.0.0.1:8081
```

Cerrar también el turno del seed Rust en una base aislada y ejecutar `compare --fixture shift-closed`. No aplicar este cambio a bases compartidas.
