# Imagen de la demo local de KitchenLink: compila el servidor de desarrollo (API + WebSocket +
# frontend) y lo sirve en el puerto 3000. Solo para KL_ENV=local; en AWS cada dominio es una Lambda.
FROM rust:1.94-slim-trixie AS build
# rust-toolchain.toml pide targets de cruce que aquí no hacen falta.
ENV RUSTUP_TOOLCHAIN=1.94.0
WORKDIR /src
COPY . .
RUN cargo build --release -p kl-devserver && cp target/release/kl-devserver /kl-devserver

FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=build /kl-devserver /usr/local/bin/kl-devserver
COPY frontend/public /app/frontend/public
ENV KL_STATIC_DIR=/app/frontend/public KL_DEV_ADDR=0.0.0.0:3000
EXPOSE 3000
HEALTHCHECK --interval=5s --timeout=3s --retries=30 CMD curl -fs http://127.0.0.1:3000/config.json || exit 1
CMD ["kl-devserver"]
