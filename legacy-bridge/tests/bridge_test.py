#!/usr/bin/env python3
"""Prueba del puente JWT -> $_SESSION contra el PHP legado local (ver docker-compose.bridge.yml).

Uso: KL_LOCAL_JWT_SECRET=... python3 legacy-bridge/tests/bridge_test.py [http://127.0.0.1:8081]
"""
import base64, hashlib, hmac, json, os, sys, time, urllib.request, urllib.error

BASE = sys.argv[1] if len(sys.argv) > 1 else "http://127.0.0.1:8081"
SECRET = os.environ["KL_LOCAL_JWT_SECRET"].encode()
PILOT = "aaaaaaaa-0000-4000-8000-000000000001"

def b64(d: bytes) -> str:
    return base64.urlsafe_b64encode(d).rstrip(b"=").decode()

def token(user_id, role, sv, tenant=PILOT, exp_in=600, secret=SECRET, iss="kitchenlink-local"):
    h = b64(json.dumps({"alg": "HS256", "typ": "JWT"}).encode())
    p = b64(json.dumps({"sub": f"local-{user_id}", "custom:tenant_id": tenant, "custom:branch_id": "1",
                        "custom:role": role, "custom:legacy_user_id": str(user_id), "name": "Prueba",
                        "kl_sv": sv, "token_use": "id", "iss": iss,
                        "exp": int(time.time()) + exp_in, "iat": int(time.time())}).encode())
    s = b64(hmac.new(secret, f"{h}.{p}".encode(), hashlib.sha256).digest())
    return f"{h}.{p}.{s}"

class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *a, **k):
        return None

opener = urllib.request.build_opener(NoRedirect)

def get(path, tok=None):
    req = urllib.request.Request(BASE + path, headers={"Authorization": f"Bearer {tok}"} if tok else {})
    try:
        r = opener.open(req, timeout=10)
        return r.status
    except urllib.error.HTTPError as e:
        return e.code

sv = int(time.time())  # versión creciente entre corridas
cases = [
    ("sin token -> redirige al login", get("/src/php/orders.php"), 302),
    ("mesero con JWT válido entra a orders.php", get("/src/php/orders.php", token(2, "waiter", sv)), 200),
    ("cocina con JWT válido entra a kitchen_orders.php", get("/src/php/kitchen_orders.php", token(4, "kitchen", sv)), 200),
    ("mesero no entra a la pantalla de gerente", get("/src/php/manager_dashboard.php", token(3, "waiter", sv)), 302),
    ("otro tenant se ignora", get("/src/php/orders.php", token(2, "waiter", sv, tenant="bbbbbbbb-0000-4000-8000-000000000002")), 302),
    ("token vencido se ignora", get("/src/php/orders.php", token(2, "waiter", sv, exp_in=-5)), 302),
    ("firma inválida se ignora", get("/src/php/orders.php", token(2, "waiter", sv, secret=b"otra")), 302),
    ("emisor distinto se ignora", get("/src/php/orders.php", token(2, "waiter", sv, iss="evil")), 302),
    ("login más reciente (kl_sv+1) entra", get("/src/php/orders.php", token(2, "waiter", sv + 1)), 200),
    ("sesión anterior (kl_sv) queda invalidada", get("/src/php/orders.php", token(2, "waiter", sv)), 302),
]
fails = 0
for name, got, want in cases:
    ok = got == want
    fails += not ok
    print(f"{'✓' if ok else '✗'} {name} (HTTP {got}, esperado {want})")
print(f"\n{len(cases) - fails}/{len(cases)} OK")
sys.exit(1 if fails else 0)
