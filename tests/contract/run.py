#!/usr/bin/env python3
"""Captura y compara contratos HTTP sin dependencias externas."""
import argparse
import http.cookiejar
import json
import os
from pathlib import Path
import sys
import urllib.error
import urllib.parse
import urllib.request
import uuid

ROOT = Path(__file__).resolve().parent
ROLES = {
    "manager": ("gerente", 1, 1), "waiter": ("mesero1", 2, 2),
    "waiter2": ("mesero2", 3, 2), "kitchen": ("cocina", 4, 3),
    "bar": ("barra", 5, 5), "cashier": ("caja", 6, 6),
    "inactive": ("inactivo", 7, 2),
}
TENANT = "aaaaaaaa-0000-4000-8000-000000000001"


def request(opener, base, method, path, query=None, body=None, headers=None, form=False):
    url = base.rstrip("/") + path
    if query:
        url += "?" + urllib.parse.urlencode(query)
    data = None
    hs = dict(headers or {})
    if body is not None:
        if form:
            data = urllib.parse.urlencode(body).encode()
            hs["Content-Type"] = "application/x-www-form-urlencoded"
        else:
            data = json.dumps(body).encode()
            hs["Content-Type"] = "application/json"
    req = urllib.request.Request(url, data=data, headers=hs, method=method)
    try:
        resp = opener.open(req, timeout=20)
    except urllib.error.HTTPError as exc:
        resp = exc
    raw = resp.read().decode("utf-8", errors="replace")
    try:
        parsed = json.loads(raw)
    except json.JSONDecodeError:
        parsed = {"_non_json": raw[:500]}
    return {"status": resp.status, "body": parsed}


def lookup(value, dotted):
    for part in dotted.split("."):
        value = value[int(part)] if isinstance(value, list) else value[part]
    return value


def interpolate(value, variables):
    if isinstance(value, str):
        if value.startswith("${") and value.endswith("}") and value.count("${") == 1:
            return variables[value[2:-1]]
        for name, replacement in variables.items():
            value = value.replace("${" + name + "}", str(replacement))
    elif isinstance(value, list):
        return [interpolate(v, variables) for v in value]
    elif isinstance(value, dict):
        return {k: interpolate(v, variables) for k, v in value.items()}
    return value


def login(opener, base, role, mode, args):
    user, uid, rid = ROLES[role]
    if mode == "capture":
        result = request(opener, base, "POST", "/src/php/login_handler.php",
                         body={"user": user, "password": args.password}, form=True)
        if not result["body"].get("success"):
            raise RuntimeError(f"Login PHP de {role}: {result}")
        return {}
    if args.dev_principal:
        principal = {"tenant_id": TENANT, "branch_id": 1, "user_id": uid,
                     "role": "waiter" if role == "waiter2" else role,
                     "role_id": rid, "session_version": 1, "cell": "c1", "plan": "pro"}
        return {"X-KL-Dev-Principal": json.dumps(principal)}
    result = request(opener, base, "POST", "/v1/auth/login",
                     body={"tenant": args.tenant, "username": user, "password": args.password})
    body = result["body"]
    token = body.get("id_token") or body.get("tokens", {}).get("id_token")
    if not token:
        raise RuntimeError(f"Login Rust de {role} sin id_token: {result}")
    return {"Authorization": "Bearer " + token}


def normalized(value, rules, prefix=""):
    ignore = set(rules.get("ignore_paths", []))
    types = set(rules.get("types_only_paths", []))
    if prefix in ignore:
        return "<ignorado>"
    if prefix in types:
        return "<tipo:" + type(value).__name__ + ">"
    if isinstance(value, dict):
        return {k: normalized(v, rules, prefix + "." + k if prefix else k)
                for k, v in value.items() if (prefix + "." + k if prefix else k) not in ignore}
    if isinstance(value, list):
        return [normalized(v, rules, prefix + "." + str(i) if prefix else str(i))
                for i, v in enumerate(value)]
    return value


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=["capture", "compare"])
    parser.add_argument("--base-url", required=True)
    parser.add_argument("--tenant", default="demo")
    parser.add_argument("--password", default=os.environ.get("KL_TEST_PASSWORD", "test1234"))
    parser.add_argument("--dev-principal", action="store_true")
    parser.add_argument("--only", help="ID de caso o prefijo")
    parser.add_argument("--fixture", default="main", help="Grupo de fixture: main o shift-closed")
    args = parser.parse_args()
    cases = [c for file in sorted((ROOT / "cases").glob("*.json"))
             for c in json.loads(file.read_text())]
    ids = [c["id"] for c in cases]
    if len(ids) != len(set(ids)):
        parser.error("IDs duplicados")
    cases = [c for c in cases if c.get("fixture", "main") == args.fixture]
    if args.only:
        cases = [c for c in cases if c["id"].startswith(args.only)]
    if not cases:
        parser.error("No hay casos seleccionados")
    (ROOT / "golden").mkdir(exist_ok=True)
    variables = {}
    failures = 0
    for case in cases:
        try:
            opener = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
            headers = {} if case.get("auth") == "none" else login(opener, args.base_url, case["role"], args.mode, args)
            raw_payload = case.get("body") if args.mode == "capture" else case.get("target_body", case.get("body"))
            payload = interpolate(raw_payload, variables)
            query = interpolate(case.get("query", {}), variables)
            path = interpolate(case.get("path") if args.mode == "capture" else case.get("target_path", case["path"]), variables)
            if case.get("idempotency") and args.mode == "compare":
                headers["Idempotency-Key"] = str(uuid.uuid5(uuid.NAMESPACE_URL, case["id"]))
            result = request(opener, args.base_url, case["method"], path, query, payload, headers,
                             form=case.get("form", False) if args.mode == "capture" else case.get("target_form", case.get("form", False)))
            for name, dotted in case.get("extract", {}).items():
                variables[name] = lookup(result["body"], dotted)
            golden_file = ROOT / "golden" / (case["id"] + ".json")
            if args.mode == "capture":
                golden_file.write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n")
                print(f"CAPTURA {case['id']} {result['status']}")
                continue
            expected = json.loads(golden_file.read_text())
            diff = case.get("expected_differences", {})
            if diff.get("status"):
                expected.pop("status", None)
                result.pop("status", None)
            rules = dict(case.get("normalize", {}))
            rules["ignore_paths"] = rules.get("ignore_paths", []) + diff.get("ignore_paths", [])
            if diff.get("body"):
                for entry in (expected, result):
                    success = entry.get("body", {}).get("success")
                    entry["body"] = {} if diff.get("success") else {"success": success}
            want = normalized(expected, rules)
            got = normalized(result, rules)
            if want != got:
                failures += 1
                print(f"DIF {case['id']}: esperado={json.dumps(want, ensure_ascii=False)} actual={json.dumps(got, ensure_ascii=False)}")
            else:
                print(f"OK  {case['id']}")
        except (OSError, KeyError, ValueError, RuntimeError) as exc:
            failures += 1
            print(f"ERROR {case['id']}: {exc}", file=sys.stderr)
    print(f"{len(cases)} casos; {failures} diferencias no aceptadas")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
