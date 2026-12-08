#!/usr/bin/env python3
"""Carga el esquema y la semilla de DEMO en Aurora (RDS Data API) y el directorio en DynamoDB.

Solo para el entorno dev recién creado (sin bastión: la Data API va por HTTPS con IAM).
- Esquema: db/migrations/0001_schema.sql, una sentencia por llamada. Cada llamada es una sesión
  nueva, así que se omiten los `SET` de sesión del volcado y los CREATE TABLE con llaves foráneas
  se reintentan en pasadas hasta resolver el orden.
- Semilla: db/seed/dev_seed.sql con contraseñas ALEATORIAS (la semilla del repo usa una contraseña
  pública). Las credenciales se escriben en --creds-out (chmod 600) y nunca se imprimen.
- Directorio: los mismos ítems que local/dynamodb/create_tables.sh.

Uso:
  AWS_PROFILE=kitchenlink python3 infra/scripts/seed_aws.py \
    --cluster-arn "$(terraform output -raw db_cluster_arn)" \
    --secret-arn "$(terraform output -raw db_secret_arn)" \
    --directory-table "$(terraform output -raw directory_table)"
"""
import argparse, json, os, re, secrets, shutil, string, subprocess, sys, time

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
AWS = shutil.which("aws") or os.path.expanduser("~/.local/bin/aws")
A, B, P = ("aaaaaaaa-0000-4000-8000-000000000001", "bbbbbbbb-0000-4000-8000-000000000002",
           "00000000-0000-0000-0000-000000000000")
HASH = re.compile(r"\$2[aby]\$\d\d\$[./A-Za-z0-9]{53}")


def mask(s):
    return HASH.sub("<hash>", s)


def split_sql(text):
    """Divide un volcado de mysqldump respetando comillas, comentarios y bloques DELIMITER."""
    out, buf, delim, i, n = [], [], ";", 0, len(text)
    quote = None
    while i < n:
        c = text[i]
        if quote:
            buf.append(c)
            if c == "\\" and i + 1 < n:
                buf.append(text[i + 1]); i += 2; continue
            if c == quote:
                quote = None
            i += 1; continue
        at_line_start = i == 0 or text[i - 1] == "\n"
        if at_line_start and text.startswith("DELIMITER", i):
            end = text.find("\n", i); end = n if end < 0 else end
            delim = text[i + len("DELIMITER"):end].strip()
            i = end + 1; continue
        if text.startswith("--", i) and (i + 2 >= n or text[i + 2] in " \t\n"):
            end = text.find("\n", i); i = n if end < 0 else end + 1; continue
        if text.startswith("/*", i) and not text.startswith("/*!", i):
            end = text.find("*/", i); i = n if end < 0 else end + 2; continue
        if c in "'\"`":
            quote = c; buf.append(c); i += 1; continue
        if text.startswith(delim, i):
            s = "".join(buf).strip()
            if s:
                out.append(s)
            buf = []; i += len(delim); continue
        buf.append(c); i += 1
    s = "".join(buf).strip()
    if s:
        out.append(s)
    return out


def session_only(stmt):
    """Sentencias que solo ajustan la sesión (inútiles con una sesión por llamada)."""
    body = re.sub(r"/\*!\d*\s*|\*/", " ", stmt).strip().rstrip(";").strip()
    return body == "" or re.match(r"(?is)^SET\s", body) is not None


class DataApi:
    def __init__(self, a):
        self.base = [AWS, "rds-data", "execute-statement", "--region", a.region, "--resource-arn",
                     a.cluster_arn, "--secret-arn", a.secret_arn, "--database", a.database,
                     "--output", "json"]
        self.calls = 0

    def run(self, sql, retry_resume=True):
        deadline = time.time() + 240
        while True:
            self.calls += 1
            r = subprocess.run(self.base + ["--sql", sql], capture_output=True, text=True)
            if r.returncode == 0:
                return json.loads(r.stdout or "{}")
            err = r.stderr
            if retry_resume and ("DatabaseResumingException" in err or "is resuming" in err
                                 or "Communications link failure" in err) and time.time() < deadline:
                print("  Aurora está despertando, reintento en 10 s…", flush=True)
                time.sleep(10); continue
            raise RuntimeError(mask(err.strip())[-400:])


def bcrypt(pw):
    r = subprocess.run(["docker", "run", "--rm", "-e", "P", "php:8-cli", "php", "-r",
                        'echo password_hash(getenv("P"), PASSWORD_BCRYPT, ["cost" => 10]);'],
                       capture_output=True, text=True, env={**os.environ, "P": pw})
    h = r.stdout.strip()
    if r.returncode or not HASH.fullmatch(h):
        sys.exit("no se pudo generar el hash bcrypt (¿docker con php:8-cli?)")
    return h


def password(n=16):
    alphabet = string.ascii_letters + string.digits
    return "".join(secrets.choice(alphabet) for _ in range(n))


def apply_schema(api, stmts):
    pending = [s for s in stmts if not session_only(s)]
    total = len(pending)
    for _ in range(6):
        failed = []
        for s in pending:
            try:
                api.run(s)
            except RuntimeError as e:
                if re.match(r"(?is)^CREATE\s+TABLE", s) and ("Failed to open the referenced table" in str(e)
                                                            or "errno: 150" in str(e) or "3734" in str(e)):
                    failed.append(s); continue
                sys.exit(f"falló la sentencia: {mask(s)[:200]}\n{e}")
        if not failed:
            print(f"esquema: {total} sentencias aplicadas")
            return
        pending = failed
    sys.exit(f"esquema: {len(pending)} tablas con llaves foráneas sin resolver")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--cluster-arn", required=True)
    ap.add_argument("--secret-arn", required=True)
    ap.add_argument("--directory-table", required=True)
    ap.add_argument("--database", default="kitchenlink")
    ap.add_argument("--region", default="mx-central-1")
    ap.add_argument("--creds-out", default="~/.config/kitchenlink/demo-credentials.txt")
    ap.add_argument("--force", action="store_true", help="cargar aunque ya exista la tabla tenants")
    ap.add_argument("--dry-run", action="store_true")
    a = ap.parse_args()

    schema = split_sql(open(os.path.join(ROOT, "db/migrations/0001_schema.sql"), encoding="utf-8").read())
    seed_raw = open(os.path.join(ROOT, "db/seed/dev_seed.sql"), encoding="utf-8").read()
    seed = [s for s in split_sql(seed_raw) if not re.match(r"(?is)^SET\s", s)]
    users = {t: re.findall(rf"\(@{t}, 1, \d+, '([a-z0-9]+)'", seed_raw) for t in "AB"}
    if a.dry_run:
        print(f"esquema: {len(schema)} sentencias ({sum(not session_only(s) for s in schema)} útiles)")
        print(f"semilla: {len(seed)} sentencias; usuarios demo={users['A']} otro={users['B']}")
        for s in schema[:3] + seed[:2]:
            print("  ·", mask(s)[:90].replace("\n", " "))
        return

    api = DataApi(a)
    print("comprobando la base (Aurora puede tardar en despertar)…", flush=True)
    r = api.run("SELECT COUNT(*) FROM information_schema.tables WHERE table_schema = DATABASE() "
                "AND table_name = 'tenants'")
    exists = r["records"][0][0].get("longValue", 0) > 0
    if exists and not a.force:
        print("la tabla tenants ya existe: no se carga esquema ni semilla (usa --force)")
    else:
        apply_schema(api, schema)
        pw_ops, pw_staff, pin = password(20), password(14), f"{secrets.randbelow(9000) + 1000}"
        h_ops, h_staff, h_pin = bcrypt(pw_ops), bcrypt(pw_staff), bcrypt(pin)
        vals = {"@A": f"'{A}'", "@B": f"'{B}'", "@PW": f"'{h_staff}'", "@PIN": f"'{h_pin}'"}
        n = 0
        for s in seed:
            s = re.sub(r"@(A|B|PW|PIN)\b", lambda m: vals[m.group(0)], s)
            # El operador de plataforma usa su propia contraseña.
            s = s.replace(f"1, 900, 'ops', '{h_staff}'", f"1, 900, 'ops', '{h_ops}'")
            if re.search(r"@\w", s.replace("@@", "")):
                sys.exit(f"variable de sesión sin resolver en la semilla: {mask(s)[:160]}")
            try:
                api.run(s)
            except RuntimeError as e:
                sys.exit(f"falló la semilla: {mask(s)[:200]}\n{e}")
            n += 1
        print(f"semilla: {n} sentencias aplicadas")
        path = os.path.expanduser(a.creds_out)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
        with os.fdopen(fd, "w") as f:
            f.write("# KitchenLink dev (AWS) — credenciales de DEMO. No compartir.\n\n")
            f.write(f"[superadmin]  restaurante: platform  usuario: ops  contraseña: {pw_ops}\n")
            f.write("              consola: https://admin.kitchenlink.site/admin/\n\n")
            f.write(f"[restaurantes] contraseña de todos los usuarios: {pw_staff}   PIN de gerente: {pin}\n")
            f.write(f"  demo: {', '.join(users['A'])}\n  otro: {', '.join(users['B'])}\n")
        os.chmod(path, 0o600)
        print(f"credenciales guardadas en {path}")

    items = [
        {"pk": "SLUG#demo", "tenant_id": A, "cell": "c1", "status": "ACTIVE", "plan": "pro"},
        {"pk": "SLUG#otro", "tenant_id": B, "cell": "c1", "status": "ACTIVE", "plan": "starter"},
        {"pk": f"TENANT#{A}", "slug": "demo", "cell": "c1", "status": "ACTIVE", "plan": "pro"},
        {"pk": f"TENANT#{B}", "slug": "otro", "cell": "c1", "status": "ACTIVE", "plan": "starter"},
        {"pk": "SLUG#platform", "tenant_id": P, "cell": "platform", "status": "ACTIVE", "plan": "enterprise"},
        {"pk": f"TENANT#{P}", "slug": "platform", "cell": "platform", "status": "ACTIVE", "plan": "enterprise"},
        # Alias para servir la consola en admin.<dominio> (config.json necesita un slug conocido).
        {"pk": "SLUG#admin", "tenant_id": P, "cell": "platform", "status": "ACTIVE", "plan": "enterprise"},
    ]
    for it in items:
        subprocess.run([AWS, "dynamodb", "put-item", "--region", a.region, "--table-name", a.directory_table,
                        "--item", json.dumps({k: {"S": v} for k, v in it.items()})], check=True,
                       capture_output=True)
    print(f"directorio: {len(items)} ítems en {a.directory_table}")
    print(f"llamadas a la Data API: {api.calls}")


if __name__ == "__main__":
    main()
