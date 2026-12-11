# Configuration reference

The application is configured through environment variables. It has no accounts,
no database, and no built-in authentication; run it behind a reverse proxy or
private network with your own access control and rate limits.

## Listener

| Variable | Default | Notes |
| --- | --- | --- |
| `HOST` | `127.0.0.1` for the standalone binary | The container image sets `0.0.0.0`. |
| `PORT` | `3000` for the standalone binary | The container image sets `1234`. `cargo run` uses `0.0.0.0:1234` from `.cargo/config.toml`. |

`HOST` and `PORT` are read by Topcoat's `start` function. Invalid values cause a
startup error.

## Health check

`GET /healthz` returns `200` with `ok <version>` and is excluded from the
`/monitor` access statistics. Container health checks and the Ubuntu installer
use this route.

## Public metadata

| Variable | Default | Notes |
| --- | --- | --- |
| `GRPC_TOOLSET_PUBLIC_URL` | unset | Canonical HTTPS origin used for canonical links, sitemap entries, and JSON-LD. A trailing slash is removed. Leave unset for private deployments. |
| `GRPC_TOOLSET_ICP_NUMBER` | unset | Optional ICP filing number shown in the footer. Empty values are ignored. |

## Outbound RPC allowlist

| Variable | Default | Notes |
| --- | --- | --- |
| `GRPC_TOOLSET_RPC_TARGETS` | unset (outbound RPC disabled) | JSON array of up to 8 targets, each with up to 64 exact methods. Invalid JSON, duplicate IDs, unknown fields, or any invalid target disables the whole allowlist (fail closed). |

Each target uses a fixed public numeric IPv4 address, a separate TLS server name,
and exact `package.Service/Method` names. See
[GTS-412](GTS-412-controlled-unary-grpc-client.zh-CN.md) for the schema and an
example. Bearer tokens are entered per call in the page and are not read from the
environment.

## Processing budgets

All `GRPC_TOOLSET_LIMIT_*` variables override the bounded defaults listed in the
main README:

`INPUT_CHARS`, `PAYLOAD_BYTES`, `DECOMPRESSED_BYTES`, `DECOMPRESSION_RATIO`,
`TRAILER_BYTES`, `TRAILER_LINES`, `METADATA_LINES`, `FIELD_BYTES`,
`SCHEMA_CHARS`, `SCHEMA_TOTAL_CHARS`, `SCHEMA_FILES`, `JSON_CHARS`, `FRAMES`,
`FIELDS`, `ROWS`, `DEPTH`, `FIELD_CHARS`, `RENDERED_CHARS`, `HEXDUMP_CHARS`,
`BASE64_CHARS`, and `WORK_UNITS`. `GRPC_TOOLSET_LIMIT_TIME_MS` overrides the
cooperative time budget; `0` disables that checkpoint.

## Build-time variables

| Variable | Default | Notes |
| --- | --- | --- |
| `GRPC_TOOLSET_LOCAL_WIRE_WASM` | auto-detect | Set to `1` to require the `wasm32-unknown-unknown` parser build, or `0` to disable browser-local wire mode. The container build sets `1`. |

## Storage and container paths

- Access monitoring data: `var/access-logs/` relative to the working directory;
  `/app/var/access-logs` in the container image.
- The image runs as the non-root `grpc-toolset` user and exposes port `1234`.
- License and third-party notices: `/usr/share/licenses/grpc-toolset/`.

## Not configured here

Reverse-proxy TLS, HSTS, request-body limits, WAF rules, and egress policy belong
to the deployment layer. See [deploy/README.md](../deploy/README.md) (English) or
[deploy/README.zh-CN.md](../deploy/README.zh-CN.md), and
[DATA_HANDLING.md](DATA_HANDLING.md).
