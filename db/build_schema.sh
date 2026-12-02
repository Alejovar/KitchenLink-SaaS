#!/usr/bin/env bash
# Genera db/migrations/0001_schema.sql (esquema consolidado para entornos NUEVOS) a partir de:
#   esquema PHP original (solo lectura) + db/legacy pasos 01..07
# Así el esquema SaaS y el de la base migrada son idénticos por construcción.
# Uso: LEGACY_DIR=/ruta/KitchenLink/docker db/build_schema.sh
set -euo pipefail
DIR="$(cd "$(dirname "$0")" && pwd)"
LEGACY_DIR="${LEGACY_DIR:-$DIR/../../KitchenLink/docker}"
NAME="kl-schemabuild-$$"; PW="kl_local_only"
trap 'docker rm -f "$NAME" >/dev/null 2>&1 || true' EXIT
docker run -d --name "$NAME" -e MYSQL_ROOT_PASSWORD="$PW" -e MYSQL_DATABASE=KitchenLink \
  -v "$(cd "$LEGACY_DIR" && pwd)":/legacy:ro mysql:8.0 >/dev/null
for _ in $(seq 1 90); do docker exec "$NAME" mysqladmin ping -uroot -p"$PW" --silent 2>/dev/null && break; sleep 2; done
sleep 3
for f in init.sql migration_waste.sql migration_facial_attendance.sql migration_users_autoincrement.sql; do
  docker exec -e MYSQL_PWD="$PW" "$NAME" sh -c "mysql --default-character-set=utf8mb4 -uroot KitchenLink < /legacy/$f"
done
export MYSQL="docker exec -i -e MYSQL_PWD=$PW $NAME mysql -uroot KitchenLink"
"$DIR/legacy/migrate.sh" up >/dev/null
"$DIR/legacy/migrate.sh" up 07_finalize_after_php >/dev/null

OUT="$DIR/migrations/0001_schema.sql"
mkdir -p "$DIR/migrations"
{
  echo "-- KitchenLink SaaS — esquema consolidado (GENERADO por db/build_schema.sh; no editar a mano)."
  echo "-- Equivale a: esquema PHP + db/legacy pasos 01..07. MySQL 8 / Aurora MySQL 3."
  echo "SET NAMES utf8mb4;"
  echo "SET FOREIGN_KEY_CHECKS = 0;"
  docker exec -e MYSQL_PWD="$PW" "$NAME" mysqldump -uroot --default-character-set=utf8mb4 --no-data --skip-comments --triggers \
      --ignore-table=KitchenLink.kl_migration_settings --ignore-table=KitchenLink.kl_legacy_migrations \
      --ignore-table=KitchenLink.kl_engine_backup --ignore-table=KitchenLink.kl_column_backup KitchenLink 2>/dev/null \
    | sed -E 's/ AUTO_INCREMENT=[0-9]+//; s/DEFINER=`[^`]*`@`[^`]*` ?//g' \
    | grep -vE '^/\*!40(101|103|014|111) SET (@OLD|CHARACTER_SET|COLLATION|TIME_ZONE|SQL_NOTES|UNIQUE|FOREIGN|SQL_MODE)' \
    | grep -vE '^/\*!40101 SET (character_set_client|NAMES)' \
    | grep -vE '^/\*!40103 SET TIME_ZONE' \
    | grep -vE '^/\*!50503 SET (character_set_client|NAMES)'
  echo ""
  echo "-- Catálogo global de roles (ids compatibles con el PHP)."
  docker exec -e MYSQL_PWD="$PW" "$NAME" mysqldump -uroot --default-character-set=utf8mb4 --no-create-info --skip-comments --compact KitchenLink roles 2>/dev/null
  echo "SET FOREIGN_KEY_CHECKS = 1;"
} > "$OUT"
echo "generado $OUT ($(wc -l < "$OUT") líneas, $(grep -c 'CREATE TABLE' "$OUT") tablas)"
