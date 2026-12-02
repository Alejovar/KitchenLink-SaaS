#!/usr/bin/env bash
# Migración del esquema legado (PHP) a multi-tenant. Idempotente y reversible por pasos.
#
# Uso:
#   MYSQL="mysql -h HOST -u USER -p DB" db/legacy/migrate.sh status
#   MYSQL="..." db/legacy/migrate.sh up            # aplica 01..06 (los pendientes)
#   MYSQL="..." db/legacy/migrate.sh up 07_finalize_after_php   # solo tras retirar PHP
#   MYSQL="..." db/legacy/migrate.sh down 06_saas_tables         # revierte un paso (el último aplicado)
#   MYSQL="..." db/legacy/migrate.sh down-all     # revierte todo en orden inverso
#
# MYSQL es el comando cliente completo (la contraseña NUNCA va en este script: usar
# ~/.my.cnf, --defaults-extra-file o MYSQL_PWD en el entorno del operador).
#
# Requisitos: respaldo previo (snapshot de Aurora o mysqldump) — ver docs/runbooks/migracion-esquema.md.
set -euo pipefail

DIR="$(cd "$(dirname "$0")" && pwd)"
MYSQL="${MYSQL:?Define MYSQL con el comando cliente, p. ej. 'mysql -h 127.0.0.1 -u root KitchenLink'}"
DEFAULT_STEPS=(01_settings 02_innodb_utf8mb4 03_tenant_columns 04_tenant_keys 05_versioning 06_saas_tables)

run_sql() { # $1 = archivo
  # utf8mb4 explícito: sin él, el cliente usa el locale del SO (latin1 en contenedores) y
  # los comentarios con acentos quedan doblemente codificados.
  cat "$DIR/_helpers.sql" "$1" | $MYSQL --default-character-set=utf8mb4 --batch --show-warnings
}

applied() { # $1 = step
  $MYSQL --batch --skip-column-names -e \
    "SELECT COUNT(*) FROM information_schema.TABLES WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = 'kl_legacy_migrations'" \
    | grep -q '^1$' || return 1
  $MYSQL --batch --skip-column-names -e "SELECT COUNT(*) FROM kl_legacy_migrations WHERE step = '$1'" | grep -q '^1$'
}

last_applied() {
  $MYSQL --batch --skip-column-names -e \
    "SELECT step FROM kl_legacy_migrations ORDER BY step DESC LIMIT 1" 2>/dev/null || true
}

validate_step() {
  [[ "$1" =~ ^[0-9]{2}_[a-z0-9_]+$ ]] && [[ -d "$DIR/steps/$1" ]] || { echo "Paso inválido: $1" >&2; exit 2; }
}

up_step() {
  local s="$1"; validate_step "$s"
  if applied "$s"; then echo "= $s ya aplicado"; return; fi
  echo "> aplicando $s"
  run_sql "$DIR/steps/$s/forward.sql"
  $MYSQL -e "INSERT INTO kl_legacy_migrations (step) VALUES ('$s')"
  echo "✓ $s"
}

down_step() {
  local s="$1"; validate_step "$s"
  if ! applied "$s"; then echo "= $s no está aplicado"; return; fi
  local last; last="$(last_applied)"
  if [[ "$last" != "$s" ]]; then echo "Solo se puede revertir el último paso aplicado ($last)" >&2; exit 3; fi
  echo "< revirtiendo $s"
  run_sql "$DIR/steps/$s/rollback.sql"
  if [[ "$s" == "02_innodb_utf8mb4" ]]; then
    local orig
    orig="$($MYSQL --batch --skip-column-names -e "SELECT v FROM kl_migration_settings WHERE k = 'original_db_collation'")"
    if [[ "$orig" =~ ^[a-z0-9_]+$ ]]; then
      $MYSQL -e "ALTER DATABASE CHARACTER SET ${orig%%_*} COLLATE $orig; DELETE FROM kl_migration_settings WHERE k = 'original_db_collation'"
    fi
  fi
  if [[ "$s" == "01_settings" ]]; then
    $MYSQL -e "DROP TABLE IF EXISTS kl_legacy_migrations"
  else
    $MYSQL -e "DELETE FROM kl_legacy_migrations WHERE step = '$s'"
  fi
  echo "✓ revertido $s"
}

cleanup_helpers() {
  $MYSQL -e "DROP PROCEDURE IF EXISTS kl_exec; DROP PROCEDURE IF EXISTS kl_add_col; DROP PROCEDURE IF EXISTS kl_drop_col;
             DROP PROCEDURE IF EXISTS kl_add_index; DROP PROCEDURE IF EXISTS kl_drop_index;
             DROP PROCEDURE IF EXISTS kl_add_tenant_cols; DROP PROCEDURE IF EXISTS kl_drop_tenant_cols;"
}

case "${1:-status}" in
  status)
    for s in "${DEFAULT_STEPS[@]}" 07_finalize_after_php; do
      if applied "$s"; then echo "[x] $s"; else echo "[ ] $s"; fi
    done ;;
  up)
    if [[ -n "${2:-}" ]]; then up_step "$2"; else for s in "${DEFAULT_STEPS[@]}"; do up_step "$s"; done; fi
    cleanup_helpers ;;
  down)
    down_step "${2:?indica el paso}"; cleanup_helpers ;;
  down-all)
    while true; do
      l="$(last_applied)"; [[ -z "$l" ]] && break
      down_step "$l"
      $MYSQL --batch --skip-column-names -e "SELECT 1 FROM information_schema.TABLES WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = 'kl_legacy_migrations'" | grep -q 1 || break
    done
    cleanup_helpers ;;
  *) echo "uso: $0 status|up [paso]|down <paso>|down-all" >&2; exit 2 ;;
esac
