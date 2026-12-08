#!/usr/bin/env python3
"""Cambia el subdominio (slug) y el nombre de un restaurante ya desplegado.

Qué toca, en este orden:
1. Aurora (RDS Data API): `tenants.slug` y `tenants.name`. Es la única columna con el slug.
2. DynamoDB `directory`:
   - crea `SLUG#<nuevo>` (copia de `SLUG#<viejo>`);
   - actualiza `slug` en `TENANT#<id>`;
   - borra `SLUG#<viejo>`.
3. Cognito: borra los usuarios `<viejo>#*`. Los usernames de Cognito no se pueden renombrar.
   En su siguiente login, el trigger `UserMigration_Authentication` los recrea como
   `<nuevo>#usuario` validando contra el hash bcrypt de la BD, así que las contraseñas no cambian.
   Las sesiones abiertas siguen válidas hasta que expire su token.

El DNS no cambia: el CNAME comodín y el certificado `*.dominio` cubren cualquier subdominio.

Uso:
  AWS_PROFILE=kitchenlink python3 infra/scripts/rename_tenant.py demo jacaranda "Maison Jacaranda" \
    --cluster-arn "$(terraform output -raw db_cluster_arn)" \
    --secret-arn "$(terraform output -raw db_secret_arn)" \
    --directory-table "$(terraform output -raw directory_table)" \
    --user-pool-id <pool>
Con --dry-run solo valida y muestra lo que haría.
"""
import argparse, json, os, re, shutil, subprocess, sys, time

AWS = shutil.which("aws") or os.path.expanduser("~/.local/bin/aws")
# Igual que kl_tenants::RESERVED_SLUGS y valid_slug.
RESERVED = {"www", "api", "admin", "platform", "ws", "app", "static", "docs", "status", "mail", "auth"}
SLUG_RE = re.compile(r"^[a-z0-9](?:[a-z0-9-]{1,38})[a-z0-9]$")


def aws(region, *args):
    out = subprocess.run([AWS, "--region", region, "--output", "json", *args], capture_output=True, text=True)
    if out.returncode != 0:
        raise RuntimeError(out.stderr.strip()[:500])
    return json.loads(out.stdout) if out.stdout.strip() else {}


def sql(a, statement, params):
    p = [{"name": k, "value": {"stringValue": v}} for k, v in params.items()]
    for attempt in range(8):  # Aurora con auto-pausa tarda en despertar.
        try:
            return aws(a.region, "rds-data", "execute-statement", "--resource-arn", a.cluster_arn,
                       "--secret-arn", a.secret_arn, "--database", a.database, "--sql", statement,
                       "--parameters", json.dumps(p))
        except RuntimeError as e:
            if "resuming" not in str(e).lower() and "DatabaseResumingException" not in str(e) or attempt == 7:
                raise
            time.sleep(10)


def ddb_get(a, pk):
    return aws(a.region, "dynamodb", "get-item", "--table-name", a.directory_table,
               "--key", json.dumps({"pk": {"S": pk}})).get("Item")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("old")
    ap.add_argument("new")
    ap.add_argument("name")
    ap.add_argument("--cluster-arn", required=True)
    ap.add_argument("--secret-arn", required=True)
    ap.add_argument("--directory-table", required=True)
    ap.add_argument("--user-pool-id", required=True)
    ap.add_argument("--database", default="kitchenlink")
    ap.add_argument("--region", default="mx-central-1")
    ap.add_argument("--dry-run", action="store_true")
    a = ap.parse_args()

    if not SLUG_RE.match(a.new) or a.new in RESERVED:
        sys.exit(f"subdominio inválido o reservado: {a.new}")
    if not a.name.strip() or len(a.name) > 150:
        sys.exit("nombre inválido")
    old_item = ddb_get(a, f"SLUG#{a.old}")
    if not old_item:
        sys.exit(f"no existe SLUG#{a.old} en el directorio")
    if ddb_get(a, f"SLUG#{a.new}"):
        sys.exit(f"el subdominio {a.new} ya está ocupado")
    tenant_id = old_item["tenant_id"]["S"]
    if tenant_id == "00000000-0000-0000-0000-000000000000":
        sys.exit("el tenant de plataforma no se renombra")
    users = aws(a.region, "cognito-idp", "list-users", "--user-pool-id", a.user_pool_id,
                "--filter", f'username ^= "{a.old}#"').get("Users", [])
    print(f"{a.old} → {a.new} ({a.name}) · tenant {tenant_id} · {len(users)} usuario(s) en Cognito")
    if a.dry_run:
        return

    r = sql(a, "UPDATE tenants SET slug = :new, name = :name WHERE slug = :old AND tenant_id = :tid",
            {"new": a.new, "name": a.name, "old": a.old, "tid": tenant_id})
    if r.get("numberOfRecordsUpdated") != 1:
        sys.exit(f"MySQL no actualizó el tenant ({r.get('numberOfRecordsUpdated')}); no se tocó nada más")
    print("  ✓ Aurora")

    new_item = dict(old_item, pk={"S": f"SLUG#{a.new}"})
    aws(a.region, "dynamodb", "put-item", "--table-name", a.directory_table, "--item", json.dumps(new_item),
        "--condition-expression", "attribute_not_exists(pk)")
    aws(a.region, "dynamodb", "update-item", "--table-name", a.directory_table,
        "--key", json.dumps({"pk": {"S": f"TENANT#{tenant_id}"}}),
        "--update-expression", "SET slug = :s", "--expression-attribute-values", json.dumps({":s": {"S": a.new}}))
    aws(a.region, "dynamodb", "delete-item", "--table-name", a.directory_table,
        "--key", json.dumps({"pk": {"S": f"SLUG#{a.old}"}}))
    print("  ✓ directorio")

    for u in users:
        aws(a.region, "cognito-idp", "admin-delete-user", "--user-pool-id", a.user_pool_id, "--username", u["Username"])
    print(f"  ✓ Cognito ({len(users)} usuario(s) se recrearán en su próximo login)")


if __name__ == "__main__":
    main()
