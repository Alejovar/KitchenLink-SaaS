#!/usr/bin/env bash
# Prueba de la migración legada en un MySQL 8 desechable (Docker):
#   1. carga el esquema PHP original (solo lectura desde el repo base)
#   2. up → verifica invariantes
#   3. up otra vez (idempotencia)
#   4. down-all → compara el esquema con el original
#   5. up de nuevo (re-aplicable tras rollback)
# Uso: LEGACY_DIR=/ruta/al/repo/KitchenLink/docker db/legacy/test_roundtrip.sh
set -euo pipefail
DIR="$(cd "$(dirname "$0")" && pwd)"
LEGACY_DIR="${LEGACY_DIR:-$DIR/../../../KitchenLink/docker}"
NAME="kl-migtest-$$"
PW="kl_local_only"
cleanup() { docker rm -f "$NAME" >/dev/null 2>&1 || true; }
trap cleanup EXIT

docker run -d --name "$NAME" -e MYSQL_ROOT_PASSWORD="$PW" -e MYSQL_DATABASE=KitchenLink \
  -v "$(cd "$LEGACY_DIR" && pwd)":/legacy:ro mysql:8.0 >/dev/null
for _ in $(seq 1 90); do docker exec "$NAME" mysqladmin ping -uroot -p"$PW" --silent 2>/dev/null && break; sleep 2; done
sleep 3
export MYSQL="docker exec -i -e MYSQL_PWD=$PW $NAME mysql -uroot KitchenLink"
for f in init.sql migration_waste.sql migration_facial_attendance.sql migration_users_autoincrement.sql; do
  docker exec -e MYSQL_PWD="$PW" "$NAME" sh -c "mysql -uroot KitchenLink < /legacy/$f"
done

schema() { # esquema normalizado (sin AUTO_INCREMENT=N)
  docker exec -e MYSQL_PWD="$PW" "$NAME" mysqldump -uroot --no-data --skip-comments KitchenLink 2>/dev/null \
    | sed -E 's/ AUTO_INCREMENT=[0-9]+//' | grep -vE '^(/\*|--|$)'
}
q() { $MYSQL --batch --skip-column-names -e "$1"; }
fail() { echo "FALLA: $*" >&2; exit 1; }

schema > /tmp/kl_schema_before.sql
rows_before="$(q "SELECT (SELECT COUNT(*) FROM users)+(SELECT COUNT(*) FROM products)+(SELECT COUNT(*) FROM menu_categories)")"

echo "== up"; "$DIR/migrate.sh" up >/dev/null
[[ "$(q "SELECT COUNT(*) FROM information_schema.TABLES WHERE TABLE_SCHEMA='KitchenLink' AND TABLE_TYPE='BASE TABLE' AND ENGINE<>'InnoDB'")" == 0 ]] || fail "quedan tablas no InnoDB"
[[ "$(q "SELECT COUNT(DISTINCT TABLE_COLLATION) FROM information_schema.TABLES WHERE TABLE_SCHEMA='KitchenLink' AND TABLE_NAME NOT LIKE 'kl\_%'")" == 1 ]] || fail "colaciones mezcladas"
[[ "$(q "SELECT COUNT(*) FROM information_schema.TABLES t WHERE t.TABLE_SCHEMA='KitchenLink' AND t.TABLE_NAME NOT IN ('roles','tenants','platform_audit_log','billing_events') AND t.TABLE_NAME NOT LIKE 'kl\_%' AND NOT EXISTS (SELECT 1 FROM information_schema.COLUMNS c WHERE c.TABLE_SCHEMA=t.TABLE_SCHEMA AND c.TABLE_NAME=t.TABLE_NAME AND c.COLUMN_NAME='tenant_id')")" == 0 ]] || fail "tabla de negocio sin tenant_id"
[[ "$(q "SELECT COUNT(*) FROM users WHERE tenant_id=(SELECT v FROM kl_migration_settings WHERE k='pilot_tenant_id')")" -gt 0 ]] || fail "usuarios sin tenant piloto"
[[ "$(q "SELECT (SELECT COUNT(*) FROM users)+(SELECT COUNT(*) FROM products)+(SELECT COUNT(*) FROM menu_categories)")" == "$rows_before" ]] || fail "se perdieron filas"
# El PHP sigue pudiendo insertar sin tenant_id (DEFAULT del piloto):
q "INSERT INTO restaurant_tables (table_number, assigned_server_id, client_count) VALUES (999, 3, 2)"
[[ "$(q "SELECT tenant_id=(SELECT v FROM kl_migration_settings WHERE k='pilot_tenant_id') FROM restaurant_tables WHERE table_number=999")" == 1 ]] || fail "DEFAULT de tenant no aplicado"
q "DELETE FROM restaurant_tables WHERE table_number=999"
# Unicidad por tenant: mismo número de mesa en otro tenant sí se permite.
q "INSERT INTO restaurant_tables (tenant_id, table_number, assigned_server_id, client_count) VALUES ('11111111-1111-4111-8111-111111111111', 10, 3, 2)"
q "DELETE FROM restaurant_tables WHERE tenant_id='11111111-1111-4111-8111-111111111111'"
# Auditoría inmutable.
q "INSERT INTO audit_log (tenant_id, branch_id, action, entity, entity_id, details, created_at, prev_hash, hash) VALUES ('t',1,'x','y','1','{}','2026','a','b')"
if q "UPDATE audit_log SET action='z'" 2>/dev/null; then fail "audit_log permitió UPDATE"; fi
if q "DELETE FROM audit_log" 2>/dev/null; then fail "audit_log permitió DELETE"; fi
echo "   invariantes OK"

echo "== up (idempotencia)"; "$DIR/migrate.sh" up | grep -c "ya aplicado" | grep -q 6 || fail "up no idempotente"

echo "== down-all"
# audit_log tiene una fila de prueba y es inmutable: el rollback la elimina con DROP TABLE.
"$DIR/migrate.sh" down-all >/dev/null
schema > /tmp/kl_schema_after.sql
if ! diff -u /tmp/kl_schema_before.sql /tmp/kl_schema_after.sql > /tmp/kl_schema.diff; then
  echo "   diferencias de esquema tras rollback:"; cat /tmp/kl_schema.diff | head -60
  fail "el rollback no restauró el esquema original"
fi
echo "   esquema restaurado idéntico"

echo "== up de nuevo"; "$DIR/migrate.sh" up >/dev/null
echo "OK: migración legada idempotente y reversible"
