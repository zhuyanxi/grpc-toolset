# Standalone runtime image. Build from the repository root:
#   docker build -f deploy/Dockerfile -t grpc-toolset:local .

ARG RUST_IMAGE=rust:1.99-bookworm
FROM ${RUST_IMAGE} AS builder

# Embed the browser-local parser WASM instead of disabling local wire mode.
ENV GRPC_TOOLSET_LOCAL_WIRE_WASM=1

WORKDIR /usr/src/app

# Fetch crates first so source edits do not invalidate the dependency cache.
# Cargo parses the manifest during fetch, so the declared bin and bench targets
# must exist. These placeholders are overwritten by the real sources below.
COPY Cargo.toml Cargo.lock build.rs ./
COPY .cargo ./.cargo
RUN mkdir -p src benches \
    && printf 'fn main() {}\n' > src/main.rs \
    && printf 'fn main() {}\n' > benches/protobuf.rs \
    && cargo fetch --locked

COPY . .

RUN rustup target add wasm32-unknown-unknown \
    && cargo build --release --locked

FROM debian:bookworm-slim AS runtime

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --system grpc-toolset \
    && useradd --system --gid grpc-toolset --home-dir /app --shell /usr/sbin/nologin grpc-toolset

WORKDIR /app

COPY --from=builder --chown=grpc-toolset:grpc-toolset \
    /usr/src/app/target/release/grpc-toolset /usr/local/bin/grpc-toolset

# MIT requires the copyright and permission notice to accompany distributed copies.
COPY LICENSE /usr/share/licenses/grpc-toolset/LICENSE
COPY THIRD_PARTY_NOTICES.md /usr/share/licenses/grpc-toolset/THIRD_PARTY_NOTICES.md

LABEL org.opencontainers.image.title="grpc-toolset" \
      org.opencontainers.image.description="gRPC / protobuf message debugging and processing toolset" \
      org.opencontainers.image.licenses="MIT" \
      org.opencontainers.image.source="https://github.com/zhuyanxi/grpc-toolset"

# Access analytics write Parquet files here; mount a volume to persist them.
RUN install -d -o grpc-toolset -g grpc-toolset -m 0755 /app/var/access-logs

USER grpc-toolset

ENV HOST=0.0.0.0 \
    PORT=1234

EXPOSE 1234

VOLUME ["/app/var/access-logs"]

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD curl --fail --silent --show-error --max-time 5 "http://127.0.0.1:${PORT}/healthz" >/dev/null || exit 1

ENTRYPOINT ["/usr/local/bin/grpc-toolset"]
