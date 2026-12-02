#!/bin/sh
set -eu
# El entrypoint de MySQL ejecuta este script solo al crear el volumen.
for sql in init.sql migration_waste.sql migration_facial_attendance.sql migration_users_autoincrement.sql; do
  mysql --default-character-set=utf8mb4 -u root -p"$MYSQL_ROOT_PASSWORD" KitchenLink < "/legacy/$sql"
done
mysql --default-character-set=utf8mb4 -u root -p"$MYSQL_ROOT_PASSWORD" KitchenLink < /seed_test.sql
