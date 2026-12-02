#!/usr/bin/env python3
"""Sonda de caja negra de aislamiento entre tenants contra kl-devserver.

1. Siembra un "canario" (texto único) en datos del tenant A (demo).
2. Inicia sesión con usuarios REALES (JWT) del tenant B (otro), un rol por vez.
3. Llama TODAS las rutas del API (infra/terraform/routes.generated.json): lecturas con ids de A
   en parámetros de ruta y query, y escrituras con ids de A en el cuerpo.
4. Falla si alguna respuesta contiene el canario o el UUID de A, o si cambió cualquier fila de A
   (huella SHA-256 de todas las tablas con tenant_id, antes y después).

Requiere: local/docker-compose.yml arriba con semilla fresca y kl-devserver con
KL_DEV_INSECURE_AUTH=0. Uso: python3 tests/security/cross_tenant_probe.py
"""
import hashlib, json, os, re, subprocess, sys, urllib.error, urllib.request

BASE = os.environ.get("BASE_URL", "http://127.0.0.1:3000")
A = "aaaaaaaa-0000-4000-8000-000000000001"
CANARY = "CANARIO-XT-7f3a"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
MYSQL = ["docker", "compose", "-f", os.path.join(ROOT, "local/docker-compose.yml"), "exec", "-T",
         "-e", "MYSQL_PWD=kl_local_root", "mysql", "mysql", "-uroot", "KitchenLink", "-N", "-B",
         "--default-character-set=utf8mb4"]


def sql(q):
    return subprocess.run(MYSQL + ["-e", q], capture_output=True, text=True, check=True).stdout


def tenant_tables():
    out = sql("SELECT TABLE_NAME FROM information_schema.COLUMNS WHERE TABLE_SCHEMA='KitchenLink' "
              "AND COLUMN_NAME='tenant_id' ORDER BY TABLE_NAME")
    return [t for t in out.split() if t not in ("tenants",)]


def fingerprint(tables):
    h = {}
    for t in tables:
        rows = sql(f"SELECT * FROM `{t}` WHERE tenant_id='{A}' ORDER BY 1,2,3")
        h[t] = hashlib.sha256(rows.encode()).hexdigest()
    return h


def plant():
    sql(f"""
    UPDATE products SET name = CONCAT('{CANARY} ', name) WHERE tenant_id='{A}' LIMIT 5;
    UPDATE users SET name = CONCAT('{CANARY} ', name) WHERE tenant_id='{A}';
    UPDATE menu_categories SET category_name = CONCAT('{CANARY} ', category_name) WHERE tenant_id='{A}' LIMIT 3;
    UPDATE reservations SET customer_name = CONCAT('{CANARY} ', customer_name) WHERE tenant_id='{A}';
    UPDATE waiting_list SET customer_name = CONCAT('{CANARY} ', customer_name) WHERE tenant_id='{A}';
    """)


def ids_of_a():
    ids = set()
    for t, c in [("orders", "order_id"), ("order_details", "detail_id"), ("products", "product_id"),
                 ("users", "id"), ("restaurant_tables", "table_id"), ("reservations", "id"),
                 ("waiting_list", "id"), ("menu_categories", "category_id"), ("sales_history", "sale_id")]:
        try:
            ids.update(sql(f"SELECT {c} FROM `{t}` WHERE tenant_id='{A}' ORDER BY 1 LIMIT 4").split())
        except subprocess.CalledProcessError:
            pass
    return sorted(ids, key=lambda x: int(x) if x.isdigit() else 0)[:12] or ["1"]


def call(method, path, token, body=None):
    data = json.dumps(body).encode() if body is not None else None
    req = urllib.request.Request(BASE + path, data=data, method=method, headers={
        "Authorization": f"Bearer {token}", "Content-Type": "application/json",
        "Idempotency-Key": hashlib.md5(f"{method}{path}{body}".encode()).hexdigest()})
    try:
        with urllib.request.urlopen(req, timeout=15) as r:
            return r.status, r.read().decode("utf-8", "replace")
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode("utf-8", "replace")
    except Exception as e:  # noqa: BLE001
        return 0, str(e)


def login(user, tenant="otro"):
    s, b = call("POST", "/v1/auth/login", "", {"tenant": tenant, "username": user, "password": "test1234"})
    if s != 200:
        sys.exit(f"login {user}@{tenant} falló: {s} {b[:200]}")
    return json.loads(b)["id_token"]


def main():
    routes = json.load(open(os.path.join(ROOT, "infra/terraform/routes.generated.json")))["migrated_legacy_routes"]
    tables = tenant_tables()
    plant()
    # Control positivo: el propio tenant A SÍ ve el canario. Si no, la sonda no detectaría nada.
    own = login("gerente", "demo")
    for path in ["/v1/auth/users", "/v1/orders/menu/categories"]:
        st, b = call("GET", path, own)
        if CANARY not in b:
            sys.exit(f"control positivo falló: {path} ({st}) no muestra el canario al tenant A")
    print("control positivo: el tenant A ve su canario ✓")
    before = fingerprint(tables)
    a_ids = ids_of_a()
    leaks, calls = [], 0
    id_keys = ["id", "order_id", "detail_id", "item_id", "product_id", "user_id", "table", "table_number",
               "table_id", "reservation_id", "sale_id", "category_id", "job_id", "employee_id", "entry_id"]
    # El tenant B arranca con el turno de caja cerrado: la caja lo abre para que entre el mesero.
    call("POST", "/v1/cashier/shift/open", login("caja"), {"starting_cash": 500})
    for user in ["caja", "gerente", "mesero1", "cocina"]:
        tok = login(user)
        for key in routes:
            method, path = key.split(" ", 1)
            if "{proxy+}" in path or "close_shift" in path or path.endswith("/shift/close"):
                continue
            for aid in a_ids[:6]:
                p = re.sub(r"\{[^}]+\}", aid, path)
                q = "&".join(f"{k}={aid}" for k in id_keys)
                body = {k: int(aid) for k in id_keys}
                body.update({"tenant_id": A, "tenant": A, "items": [{"id": int(aid)}]})
                for m in (["GET"] if method == "GET" else ["GET", "POST"] if method == "ANY" else [method]):
                    s, b = call(m, f"{p}?{q}" if m == "GET" else p, tok, None if m == "GET" else body)
                    calls += 1
                    if CANARY in b or A in b:
                        leaks.append(f"{user} {m} {p} -> {s}: {b[:160]}")
    after = fingerprint(tables)
    changed = [t for t in tables if before[t] != after[t]]
    print(f"{calls} llamadas como 4 roles del tenant B sobre {len(routes)} rutas; ids de A probados: {a_ids[:6]}")
    print(f"fugas de lectura: {len(leaks)}")
    for l in leaks[:20]:
        print("  ✗", l)
    print(f"tablas de A modificadas por B: {changed or 'ninguna'}")
    sys.exit(1 if leaks or changed else 0)


if __name__ == "__main__":
    main()
