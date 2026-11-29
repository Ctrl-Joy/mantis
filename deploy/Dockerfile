# MANTIS — single image with the server/worker binary and the built web UI.
# Multi-arch: builds natively on amd64 and arm64 (e.g. Oracle Ampere).
#   docker build -f deploy/Dockerfile -t mantis .
# Docker Hub rate limits? Prefix base images with mirror.gcr.io/library/ (build args below).
# Behind a TLS-inspecting proxy / corporate CA, pass the CA as an optional build secret:
#   docker build --secret id=extra_ca,src=/path/to/ca.crt --build-arg HTTPS_PROXY=... --network host ...

ARG RUST_IMAGE=rust:1-bookworm
ARG NODE_IMAGE=node:22-bookworm-slim
ARG RUNTIME_IMAGE=debian:bookworm-slim
ARG DOCKER_CLI_IMAGE=docker:27-cli

# ── web UI ────────────────────────────────────────────────────────────────
FROM ${NODE_IMAGE} AS web
WORKDIR /src/web
RUN --mount=type=secret,id=extra_ca,required=false \
    mkdir -p /usr/local/share/ca-certificates && if [ -s /run/secrets/extra_ca ]; then cp /run/secrets/extra_ca /usr/local/share/ca-certificates/extra-ca.crt; fi
ENV NODE_EXTRA_CA_CERTS=/usr/local/share/ca-certificates/extra-ca.crt
RUN npm install -g pnpm@10.28.0
COPY web/package.json web/pnpm-lock.yaml ./
RUN pnpm install --frozen-lockfile
COPY web/ ./
RUN pnpm build

# ── Rust binary ───────────────────────────────────────────────────────────
FROM ${RUST_IMAGE} AS build
WORKDIR /src
RUN --mount=type=secret,id=extra_ca,required=false \
    if [ -s /run/secrets/extra_ca ]; then cp /run/secrets/extra_ca /usr/local/share/ca-certificates/extra-ca.crt && update-ca-certificates; fi
ENV CARGO_HTTP_CAINFO=/etc/ssl/certs/ca-certificates.crt
COPY Cargo.toml Cargo.lock ./
COPY crates/ crates/
COPY migrations/ migrations/
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release -p mantis-server && cp target/release/mantis /usr/local/bin/mantis

FROM ${DOCKER_CLI_IMAGE} AS dockercli

# ── runtime ───────────────────────────────────────────────────────────────
FROM ${RUNTIME_IMAGE}
# APT_HTTPS=1: fetch Debian packages over HTTPS (for builders behind an HTTPS-only proxy;
# combine with the extra_ca secret when that proxy inspects TLS). Off by default.
ARG APT_HTTPS=0
# The slim image has no CA bundle until ca-certificates is installed, so HTTPS apt
# borrows the build stage's bundle (or the extra_ca secret, when given) for this step.
COPY --from=build --chmod=0644 /etc/ssl/certs/ca-certificates.crt /tmp/build-ca.crt
RUN --mount=type=secret,id=extra_ca,required=false \
    if [ "$APT_HTTPS" = "1" ]; then sed -i 's|http://deb.debian.org|https://deb.debian.org|g' /etc/apt/sources.list.d/debian.sources; fi \
    && if [ -s /run/secrets/extra_ca ]; then install -m 0644 /run/secrets/extra_ca /tmp/extra-ca.crt; else cp /tmp/build-ca.crt /tmp/extra-ca.crt; fi \
    && echo 'Acquire::https::CAInfo "/tmp/extra-ca.crt";' > /etc/apt/apt.conf.d/99extra-ca \
    && apt-get update && apt-get install -y --no-install-recommends ca-certificates git openssl curl \
    && rm -rf /var/lib/apt/lists/* /etc/apt/apt.conf.d/99extra-ca /tmp/extra-ca.crt /tmp/build-ca.crt \
    && useradd --uid 1000 --home /data mantis && mkdir -p /data && chown mantis /data
COPY --from=dockercli /usr/local/bin/docker /usr/local/bin/docker
COPY --from=build /usr/local/bin/mantis /usr/local/bin/mantis
COPY --from=web /src/web/dist /app/web
COPY config/ai-routing.example.toml /app/config/ai-routing.toml
ENV MANTIS_BIND=0.0.0.0:8080 \
    MANTIS_WEB_DIST=/app/web \
    MANTIS_DATA_DIR=/data \
    MANTIS_AI_ROUTING=/app/config/ai-routing.toml \
    MANTIS_LOG_FORMAT=json
USER mantis
WORKDIR /data
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --start-period=30s CMD curl -fsS http://127.0.0.1:8080/api/health || exit 1
ENTRYPOINT ["mantis"]
CMD ["all-in-one"]
