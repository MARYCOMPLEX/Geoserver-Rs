# syntax=docker/dockerfile:1.7
# ==============================================================================
# GeoServer-RS Multi-Stage Production Dockerfile (Default Distroless Variant)
# ==============================================================================
# Features:
#   - Multi-architecture ready: linux/amd64 & linux/arm64
#   - 100% offline UI bundled via rust-embed + build-time external URL scan
#   - Zero external runtime shared libraries (no GDAL/PROJ/GEOS/JVM required)
#   - Runs as non-root (UID 65532) with read-only root filesystem compatibility
#   - Optional China / private registry mirror build-args (NPM, Cargo, base images)
#
# Example build (global defaults):
#   docker build -f deploy/docker/Dockerfile -t geoserver-rs:latest .
#
# Example build (China mirrors, no proxy required):
#   docker build -f deploy/docker/Dockerfile \
#     --build-arg NPM_REGISTRY=https://registry.npmmirror.com \
#     --build-arg CARGO_MIRROR=sparse+https://rsproxy.cn/index/ \
#     -t geoserver-rs:latest .
# ==============================================================================

ARG NODE_IMAGE=node:22-bookworm-slim
ARG RUST_IMAGE=rust:1.85-bookworm
ARG RUNTIME_IMAGE=gcr.io/distroless/cc-debian12:nonroot

# ------------------------------------------------------------------------------
# Stage 1: Build 100% Offline Frontend Bundle (React 19 + MapLibre + Monaco)
# ------------------------------------------------------------------------------
FROM --platform=$BUILDPLATFORM ${NODE_IMAGE} AS ui-builder

ARG NPM_REGISTRY=https://registry.npmjs.org

WORKDIR /src/ui

RUN corepack enable && corepack prepare pnpm@9 --activate

COPY ui/package.json ui/pnpm-lock.yaml* ui/.npmrc* ./

RUN pnpm config set registry "${NPM_REGISTRY}" && \
    if [ -f pnpm-lock.yaml ]; then \
        pnpm install --frozen-lockfile; \
    else \
        pnpm install; \
    fi

COPY ui/ ./

RUN pnpm run typecheck && \
    pnpm run build && \
    node scripts/check-offline.mjs

# ------------------------------------------------------------------------------
# Stage 2: Build GeoServer-RS Rust Server Binary (with embedded ui/dist)
# ------------------------------------------------------------------------------
FROM ${RUST_IMAGE} AS rust-builder

ARG TARGETARCH
ARG CARGO_MIRROR=""
ARG CARGO_FEATURES=""
ARG GIT_SHA="unknown"
ARG BUILD_TIMESTAMP="unknown"

WORKDIR /src

# Optionally configure Cargo sparse mirror (e.g. sparse+https://rsproxy.cn/index/)
RUN mkdir -p /root/.cargo && \
    if [ -n "${CARGO_MIRROR}" ]; then \
        printf '[source.crates-io]\nreplace-with = "mirror"\n\n[source.mirror]\nregistry = "%s"\n\n[net]\ngit-fetch-with-cli = false\n' \
            "${CARGO_MIRROR}" > /root/.cargo/config.toml; \
    fi

# Copy workspace manifests, Rust crates, apps, and offline assets
COPY Cargo.toml Cargo.lock* rust-toolchain.toml* ./
COPY crates/ ./crates/
COPY apps/ ./apps/
COPY assets/ ./assets/
COPY --from=ui-builder /src/ui/dist ./ui/dist

# Build release binary for target architecture (amd64 / arm64)
ENV GS_GIT_SHA=${GIT_SHA} \
    GS_BUILD_TIMESTAMP=${BUILD_TIMESTAMP} \
    CARGO_INCREMENTAL=0

RUN if [ -n "${CARGO_FEATURES}" ]; then \
        cargo build --release -p gs-server --features "${CARGO_FEATURES}"; \
    else \
        cargo build --release -p gs-server; \
    fi && \
    mkdir -p /out/bin /out/etc/geoserver /out/var/lib/geoserver /out/var/log/geoserver /out/tmp && \
    if [ -f target/release/geoserver-rs ]; then \
        cp target/release/geoserver-rs /out/bin/geoserver-rs; \
    else \
        cp target/release/gs-server /out/bin/geoserver-rs; \
    fi && \
    strip /out/bin/geoserver-rs && \
    ln -s geoserver-rs /out/bin/gs-server && \
    chmod 0755 /out/bin/geoserver-rs && \
    chown -R 65532:65532 /out/var/lib/geoserver /out/var/log/geoserver /out/tmp

COPY geoserver.example.toml /out/etc/geoserver/geoserver.toml
COPY LICENSE-APACHE* LICENSE-MIT* NOTICE /out/usr/share/licenses/geoserver-rs/

# ------------------------------------------------------------------------------
# Stage 3: Minimal Distroless Non-Root Runtime
# ------------------------------------------------------------------------------
FROM ${RUNTIME_IMAGE} AS runtime

LABEL org.opencontainers.image.title="GeoServer-RS" \
      org.opencontainers.image.description="Clean-room Rust OGC geospatial server with embedded air-gapped studio UI" \
      org.opencontainers.image.licenses="Apache-2.0 OR MIT" \
      org.opencontainers.image.source="https://github.com/geoserver-rs/geoserver-rs" \
      org.opencontainers.image.vendor="GeoServer-RS Contributors"

COPY --from=rust-builder /out/bin/geoserver-rs /usr/local/bin/geoserver-rs
COPY --from=rust-builder /out/bin/gs-server /usr/local/bin/gs-server
COPY --from=rust-builder /out/etc/geoserver/geoserver.toml /etc/geoserver/geoserver.toml
COPY --from=rust-builder /out/usr/share/licenses/geoserver-rs /usr/share/licenses/geoserver-rs
COPY --from=rust-builder --chown=65532:65532 /out/var/lib/geoserver /var/lib/geoserver
COPY --from=rust-builder --chown=65532:65532 /out/var/log/geoserver /var/log/geoserver
COPY --from=rust-builder --chown=65532:65532 /out/tmp /tmp

ENV GS_MODE=server_headless \
    GS_DATA_DIR=/var/lib/geoserver \
    GS_BIND_ADDR=0.0.0.0:8080 \
    GS_LOG_FORMAT=json \
    TMPDIR=/tmp

# Run strictly as distroless non-root user (65532:65532)
USER 65532:65532
WORKDIR /var/lib/geoserver

# HTTP (8080) and optional built-in rustls HTTPS (8443)
EXPOSE 8080 8443

VOLUME ["/var/lib/geoserver"]

ENTRYPOINT ["/usr/local/bin/geoserver-rs"]
CMD ["serve", "--config", "/etc/geoserver/geoserver.toml"]
