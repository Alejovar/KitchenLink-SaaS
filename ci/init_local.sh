#!/usr/bin/env bash
set -euo pipefail
# Ejecutar desde la raíz del repo con mysql, awscli y servicios de GitLab listos.
export AWS_ACCESS_KEY_ID=local AWS_SECRET_ACCESS_KEY=local AWS_DEFAULT_REGION=mx-central-1
export MYSQL_PWD=kl_local_root
for _ in $(seq 1 60); do mysqladmin ping -hmysql -uroot --silent && break; sleep 2; done
mysqladmin ping -hmysql -uroot --silent
mysql -hmysql -uroot KitchenLink < db/migrations/0001_schema.sql
mysql -hmysql -uroot KitchenLink < db/seed/dev_seed.sql
mysql -hmysql -uroot KitchenLink < local/mysql/03_grants.sql
DDB_ENDPOINT=http://dynamodb:8000 bash local/dynamodb/create_tables.sh
