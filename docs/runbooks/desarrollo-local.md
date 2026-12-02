# Desarrollo local

Requisitos: Rust 1.94, Python 3, Node y Docker Compose en el equipo del desarrollador. Docker no está disponible en este sandbox.

```sh
docker compose -f local/docker-compose.yml up -d
cp local/devserver.env.example .env.local
set -a; . ./.env.local; set +a
export KL_TEST_DATABASE_URL="$DATABASE_URL" KL_TEST_DDB_ENDPOINT="$KL_DDB_ENDPOINT"
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo run -p kl-devserver
```

En otra terminal, con base recién sembrada, ejecutar `python3 tests/contract/run.py compare --base-url http://127.0.0.1:3000 --dev-principal`. Para el fixture de turno cerrado consultar `tests/contract/RUN.md`; no mutar una BD compartida. Ejecutar `node tests/e2e/smoke.mjs` con las variables que describe el script y comprobar manualmente con Playwright login, mesa, comanda, cocina, caja y reconexión WebSocket. `KL_DEV_INSECURE_AUTH=1` y HS256 solo son válidos con `KL_ENV=local`. Reiniciar los volúmenes locales cuando los casos mutantes requieran semilla limpia: `docker compose -f local/docker-compose.yml down -v && docker compose -f local/docker-compose.yml up -d`.
