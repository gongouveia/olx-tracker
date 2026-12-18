# syntax=docker/dockerfile:1

# Build and runtime share one Debian release, so the binary finds the glibc it was linked against.
ARG DEBIAN_RELEASE=trixie

FROM rust:1-slim-${DEBIAN_RELEASE} AS build
WORKDIR /src

# Build the dependencies against stub sources first, so code changes reuse this layer.
COPY Cargo.toml Cargo.lock ./
RUN mkdir src \
    && echo 'fn main() {}' > src/main.rs \
    && touch src/lib.rs \
    && cargo build --release --locked \
    && rm -rf src

COPY migrations ./migrations
COPY templates ./templates
COPY src ./src
RUN touch src/main.rs src/lib.rs && cargo build --release --locked

FROM debian:${DEBIAN_RELEASE}-slim

RUN useradd --system --uid 10001 --user-group --home-dir /data --no-create-home olx \
    && mkdir /data \
    && chown olx:olx /data

# Only the CA bundle is needed for TLS (rustls); copying it skips apt and its ~13 MB layer.
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=build /src/target/release/olx-tracker /usr/local/bin/olx-tracker

# serve listens on every interface inside the container; compose publishes it on 127.0.0.1 only.
ENV OLX_TRACKER_HOST=0.0.0.0 \
    OLX_TRACKER_PORT=8080 \
    RUST_LOG=info

USER olx
WORKDIR /data
EXPOSE 8080

# Probes serve's /health with bash alone, so the image needs no curl. Compose gives the daemon its own.
HEALTHCHECK --interval=30s --timeout=5s --start-period=20s --start-interval=2s --retries=3 \
    CMD ["bash", "-c", "exec 3<>/dev/tcp/127.0.0.1/${OLX_TRACKER_PORT} && printf 'GET /health HTTP/1.0\\r\\nHost: localhost\\r\\n\\r\\n' >&3 && head -n 1 <&3 | grep -q ' 200 '"]

# The config sits in the data volume, so settings.toml and credentials.toml land beside it.
ENTRYPOINT ["olx-tracker", "--config", "/data/config.toml"]
CMD ["--help"]
