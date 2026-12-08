#!/bin/sh
# Crea las tablas DynamoDB de CONVENTIONS §3 en DynamoDB Local (env "local", célula c1).
set -e
EP="--endpoint-url http://dynamodb:8000"
for i in $(seq 1 30); do aws dynamodb list-tables $EP >/dev/null 2>&1 && break; sleep 1; done

mk() { aws dynamodb create-table $EP "$@" >/dev/null 2>&1 || echo "tabla ya existe: $2"; }

mk --table-name kl-local-c1-connections \
  --attribute-definitions AttributeName=pk,AttributeType=S AttributeName=topic,AttributeType=S \
  --key-schema AttributeName=pk,KeyType=HASH \
  --global-secondary-indexes 'IndexName=topic-index,KeySchema=[{AttributeName=topic,KeyType=HASH},{AttributeName=pk,KeyType=RANGE}],Projection={ProjectionType=ALL}' \
  --billing-mode PAY_PER_REQUEST
mk --table-name kl-local-sessions --attribute-definitions AttributeName=pk,AttributeType=S \
  --key-schema AttributeName=pk,KeyType=HASH --billing-mode PAY_PER_REQUEST
mk --table-name kl-local-idempotency --attribute-definitions AttributeName=pk,AttributeType=S \
  --key-schema AttributeName=pk,KeyType=HASH --billing-mode PAY_PER_REQUEST
mk --table-name kl-local-directory --attribute-definitions AttributeName=pk,AttributeType=S \
  --key-schema AttributeName=pk,KeyType=HASH --billing-mode PAY_PER_REQUEST
mk --table-name kl-local-usage --attribute-definitions AttributeName=pk,AttributeType=S \
  --key-schema AttributeName=pk,KeyType=HASH --billing-mode PAY_PER_REQUEST
mk --table-name kl-local-leads \
  --attribute-definitions AttributeName=pk,AttributeType=S AttributeName=sk,AttributeType=S \
  --key-schema AttributeName=pk,KeyType=HASH AttributeName=sk,KeyType=RANGE --billing-mode PAY_PER_REQUEST

# Directorio de tenants del seed (slug → tenant, célula, estado, plan).
put() { aws dynamodb put-item $EP --table-name kl-local-directory --item "$1" >/dev/null; }
put '{"pk":{"S":"SLUG#demo"},"tenant_id":{"S":"aaaaaaaa-0000-4000-8000-000000000001"},"cell":{"S":"c1"},"status":{"S":"ACTIVE"},"plan":{"S":"pro"}}'
put '{"pk":{"S":"SLUG#otro"},"tenant_id":{"S":"bbbbbbbb-0000-4000-8000-000000000002"},"cell":{"S":"c1"},"status":{"S":"ACTIVE"},"plan":{"S":"starter"}}'
put '{"pk":{"S":"TENANT#aaaaaaaa-0000-4000-8000-000000000001"},"slug":{"S":"demo"},"cell":{"S":"c1"},"status":{"S":"ACTIVE"},"plan":{"S":"pro"}}'
put '{"pk":{"S":"TENANT#bbbbbbbb-0000-4000-8000-000000000002"},"slug":{"S":"otro"},"cell":{"S":"c1"},"status":{"S":"ACTIVE"},"plan":{"S":"starter"}}'
put '{"pk":{"S":"SLUG#platform"},"tenant_id":{"S":"00000000-0000-0000-0000-000000000000"},"cell":{"S":"platform"},"status":{"S":"ACTIVE"},"plan":{"S":"enterprise"}}'
put '{"pk":{"S":"TENANT#00000000-0000-0000-0000-000000000000"},"slug":{"S":"platform"},"cell":{"S":"platform"},"status":{"S":"ACTIVE"},"plan":{"S":"enterprise"}}'
aws dynamodb list-tables $EP
