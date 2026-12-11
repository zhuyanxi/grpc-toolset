# gRPC Toolset

[中文说明](README.zh-CN.md)

[![CI](https://github.com/zhuyanxi/grpc-toolset/actions/workflows/ci.yml/badge.svg)](https://github.com/zhuyanxi/grpc-toolset/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Latest release](https://img.shields.io/github/v/release/zhuyanxi/grpc-toolset)](https://github.com/zhuyanxi/grpc-toolset/releases)

A gRPC / protobuf message debugging and processing site built on [Topcoat](https://github.com/tokio-rs/topcoat).
The site is server-rendered in Rust. Server workflows use Topcoat signals and shards; the optional `/wire` browser-local mode runs the same bounded Rust parser compiled to WebAssembly in a Web Worker. No separate JavaScript frontend build step is required.

## Status

`0.1.x` is an experimental release. Routes, environment variables, and data
formats may change before 1.0. It is not hardened for direct exposure to
untrusted public traffic; use a reverse proxy, rate limits, and egress controls,
and read [SECURITY.md](SECURITY.md) and [docs/DATA_HANDLING.md](docs/DATA_HANDLING.md). Start from the [documentation index](docs/README.md).

## Requirements

- Rust 1.98 or newer (1.99 tested). `rust-toolchain.toml` pins the tested
  toolchain and the `wasm32-unknown-unknown` target; run `rustup show`.
- Node.js 20 or newer for the Playwright browser tests.
- Linux or macOS for source builds. The published container image targets
  `linux/amd64`; other architectures must build from source.

## Features

### Path 1: Schema-free decoding (`/wire`)

No proto file is required. Paste a hex or base64 payload and reconstruct its fields from the protobuf wire format:

- Choose server processing or browser-local processing. Local mode runs the shared Rust parser in WASM and is limited to raw messages and uncompressed gRPC frames; it never silently falls back to the server;
- Automatically detects gRPC framing (`1-byte compression flag + 4-byte big-endian length`) and decodes each frame separately;
- Inspects pasted gRPC-Web Binary/Text responses, separates data and trailer frames, and never displays trailer values;
- Decompresses compressed frames with gzip only after explicit encoding selection, within bounded output and expansion-ratio budgets;
- Shows **all candidate interpretations** for each field instead of guessing a single type:
  - varint -> `uint64` / `int64` / zigzag `sint64` / `uint32` / `bool`;
  - 64-bit -> `fixed64` / `sfixed64` / `double`;
  - 32-bit -> `fixed32` / `sfixed32` / `float`;
  - length-delimited -> `string` / `bytes` / nested messages / packed repeated fields;
- Recursively expands nested messages and groups heuristically, with field paths such as `3.1` and absolute byte offsets;
- Outputs a raw-byte hexdump for byte-level comparison with packet captures.
- Compares two payloads by frame, field path, repeated occurrence, and original wire bytes; heuristic nested candidates are marked uncertain.
- Downloads the current hexdump, base64, and field rows locally; partial field exports include completeness metadata.

### Path 2: Schema serialization and deserialization (`/schema`)

Add up to four `.proto` files with normalized relative paths or import a binary FileDescriptorSet, **compile/load the schema in memory (no protoc required)**, and convert in both directions. Source imports resolve only within the submitted workspace and the built-in `google/protobuf/*` set:

- Deserialization: `bytes -> structured fields -> JSON`, including field names, enum names, nested messages, `repeated` / `map` / `oneof`, and unknown field numbers;
- Serialization: `JSON -> bytes`, with hex and base64 output plus a field structure view;
- Click a message in the message list to fill the target message name.
- Import a binary FileDescriptorSet from protoc or Buf build output when source `.proto` files are unavailable.
- Compare two independently compilable `.proto` versions by message name, field number, and enum value number; findings separate possible wire risks, JSON/source changes, and manual-review cases without promising universal compatibility.
- Downloads complete JSON, hex, base64, and field rows locally; incomplete raw outputs are not offered as complete files.

### Path 3: gRPC status and metadata inspection (`/metadata`)

Paste line-oriented response headers and trailers, an HTTP status line, or grpcurl's response headers/trailers sections. The inspector keeps HTTP and gRPC status separate, decodes percent-encoded `grpc-message`, and maps known `grpc-status` values. Missing or duplicate statuses are never treated as success. Authorization, cookies, sensitive-name values, and all `-bin` contents are hidden; binary metadata is only base64-validated and counted.

### Monitoring (`/monitor`, unlisted)

The page is deliberately absent from the navigation and sitemap; open it by typing the route.
Request metadata is captured by a pathless layer, buffered, and flushed into `var/access-logs/dt=.../hour=.../part-*.parquet`. An embedded, statically linked DuckDB aggregates the files into an overview, traffic trend, top pages, and anomaly tables. No payloads, raw IPs, header values, or external database services are involved. See [the monitoring design note](docs/GTS-415-access-monitoring.zh-CN.md) for fields, layout, and SQL.

## Installation

### Container image

```sh
docker pull <DOCKERHUB_USERNAME>/grpc-toolset:<tag>
docker run --rm -p 1234:1234 \
  -e GRPC_TOOLSET_PUBLIC_URL=https://grpc.example.com \
  -v grpc-toolset-logs:/app/var/access-logs \
  <DOCKERHUB_USERNAME>/grpc-toolset:<tag>
```

The image is `linux/amd64` only and runs as a non-root user. See
[Container deployment](#container-deployment) and
[docs/CONFIGURATION.md](docs/CONFIGURATION.md).

### Release binary

Tagged releases built by the release workflow publish a `linux/amd64` tarball,
`SHA256SUMS`, and the license files. (`v0.1.0` predates those assets; use the
container image or build from source.) Verify the checksum before running:

```sh
sha256sum -c SHA256SUMS --ignore-missing
tar -xzf grpc-toolset-<tag>-linux-amd64.tar.gz
./grpc-toolset --version
```

### From source

```sh
git clone https://github.com/zhuyanxi/grpc-toolset.git
cd grpc-toolset
rustup show
cargo build --release --locked
```

For `topcoat dev`, install the matching CLI:
`cargo install topcoat-cli@0.9 --locked`.

## Running

```sh
topcoat dev          # Recommended: bundle assets and enable hot reload at http://127.0.0.1:3000
```

You can also build and run directly. The runtime script is embedded into the binary during compilation, so no separate `assets/` directory is required:

```sh
cargo run
```

For a release build:

```sh
cargo build --release
```

The resulting `target/release/grpc-toolset` binary can be deployed on its own.

To change the port: `HOST=0.0.0.0 PORT=8080 topcoat dev`

### Browser regression tests

The Playwright suite ([tests/e2e/core.spec.mjs](tests/e2e/core.spec.mjs)) starts `cargo run` on `http://127.0.0.1:1234` and uses synthetic payloads and schemas only. To enable local wire processing in a build, install the Rust target first:

```sh
rustup target add wasm32-unknown-unknown
npm install
npx playwright install chromium
GRPC_TOOLSET_LOCAL_WIRE_WASM=1 npm run test:e2e
```

If the app was previously built without the target, set `GRPC_TOOLSET_LOCAL_WIRE_WASM=1` on the next `cargo run` or `cargo build` to force Cargo to recheck and embed the parser.

Without that Rust target, the site still builds, but the local mode option is disabled with an explanation. Browser-local mode still downloads the page and WASM code and is not an offline/PWA mode.

For server-mode processing and the rest of the application:

```sh
npm install
npx playwright install chromium
npm run test:e2e
```

The suite covers the wire and Schema workflows, localized navigation, live-region and form-error semantics, copy and keyboard submission, mobile field details, and page overflow at 1440 px, 1018 px, and 390 px. Failure screenshots and traces are written under `target/playwright`, which is ignored by Git.

### Data processing and self-hosting

Server-mode payloads, pasted headers/trailers, `.proto` source, FileDescriptorSet bytes, and JSON are sent to the server only when an action is submitted. Browser-local wire mode sends no payload or derived result to the application; it fetches only the static page and WASM code. The application has no accounts, history, or server-side file storage, but deployment infrastructure can still capture server-mode request bodies unless configured not to. Do not submit secrets, PII, customer data, or unsanitized production traffic. See the in-app [data processing guide](/privacy?lang=en) and the [logging checklist](docs/DATA_HANDLING.md).

For sensitive data, run the standalone binary in an environment you control:

```sh
HOST=127.0.0.1 PORT=8080 cargo run
```

Public deployments must configure the reverse proxy, CDN/WAF, error reporting, tracing, and analytics layers to exclude request bodies, schemas, JSON, decoded values, hexdumps, base64 output, and user-provided query content. `GRPC_TOOLSET_PUBLIC_URL` should be set to the canonical HTTPS origin for public SEO routes; `GRPC_TOOLSET_ICP_NUMBER` is optional. For a single-host Ubuntu deployment, see [deploy/README.md](deploy/README.md).

### Container deployment

`deploy/Dockerfile` builds a standalone runtime image (the root `Dockerfile.export` only exports a static binary). Build from the repository root because the runtime script and WASM are embedded at compile time:

```sh
docker build -f deploy/Dockerfile -t grpc-toolset:local .
docker run --rm --name grpc-toolset -p 1234:1234 \
  -e GRPC_TOOLSET_PUBLIC_URL=https://grpc.example.com \
  -v grpc-toolset-logs:/app/var/access-logs \
  grpc-toolset:local
```

The image runs as a non-root user, defaults to `HOST=0.0.0.0` and `PORT=1234`, and includes a health check against `/healthz` (excluded from access analytics). Monitoring data is written to `/app/var/access-logs`; mount that path to persist or inspect it on the host. Other runtime settings are environment variables such as `GRPC_TOOLSET_RPC_TARGETS`, `GRPC_TOOLSET_ICP_NUMBER`, and `GRPC_TOOLSET_LIMIT_*`. The published image is `linux/amd64`; other architectures build from source.

### Configuration

The full reference is [docs/CONFIGURATION.md](docs/CONFIGURATION.md).

| Variable | Default | Purpose |
| --- | --- | --- |
| `HOST` | `127.0.0.1` (binary); `0.0.0.0` (image) | Listener address. |
| `PORT` | `3000` (binary); `1234` (image) | Listener port. |
| `GRPC_TOOLSET_PUBLIC_URL` | unset | Canonical HTTPS origin for sitemap, canonical links, and JSON-LD. |
| `GRPC_TOOLSET_ICP_NUMBER` | unset | Optional footer ICP number. |
| `GRPC_TOOLSET_RPC_TARGETS` | unset (disabled) | Fail-closed JSON allowlist for outbound RPC; see [GTS-412](docs/GTS-412-controlled-unary-grpc-client.zh-CN.md). |
| `GRPC_TOOLSET_LIMIT_*` | bounded defaults | Parser and rendering budgets; see [Processing budgets](#processing-budgets). |

The application has no accounts or built-in authentication. Put it behind your
own access control, TLS, request-body limits, and egress policy.

GitHub Actions (`.github/workflows/docker-publish.yml`) runs only when a `v*` tag is pushed. It builds a `linux/amd64` image and pushes it to Docker Hub with the **same tag as the Git tag** (for example, `v1.2.3`). Configure the repository secrets `DOCKERHUB_USERNAME` and `DOCKERHUB_TOKEN` (access token) before the first push. The image name defaults to `<DOCKERHUB_USERNAME>/grpc-toolset`; set the repository variable `DOCKERHUB_IMAGE` to override the full name.

### Processing budgets

The web result paths use bounded product defaults so large or adversarial inputs do not create unbounded field tables or output strings:

- decoded payload: `8 MiB`; submitted text: `16 MiB` characters;
- metadata inspection: `8 MiB` submitted text and aggregate decoded `-bin` bytes; each metadata line/value is bounded by the field-byte limit, with shared field, row, work and time budgets;
- browser-local wire mode: shared parser limits of `8 MiB` decoded bytes, `4096` fields/rows, `12` nesting levels, `512 KiB` rendered rows, `4,000,000` work units, and a `750 ms` worker timeout;
- pasted metadata: `256` non-empty lines per inspection; configurable with `GRPC_TOOLSET_LIMIT_METADATA_LINES`;
- two-payload comparison: `8 MiB` combined decoded bytes, with shared field, row, rendered-output, work and time budgets;
- decompressed output across all frames: `8 MiB`; maximum per-frame expansion ratio: `1000:1`;
- gRPC-Web trailers: `64 KiB` and `256` header lines per request;
- each schema source: `256 KiB` characters; workspace total: `512 KiB` characters across up to 4 files; submitted JSON: `1 MiB` characters;
- FileDescriptorSet input: bounded by the `8 MiB` payload limit and the same 4-file workspace limit;
- frames: `128`; parsed fields and result rows: `4096` each; nesting depth: `12`;
- one length-delimited field preview: `64 KiB` and `4096` display characters;
- rendered row text: `512 KiB`; hexdump and base64 output: `256 KiB` each;
- cooperative processing budget: `4,000,000` work units and `750 ms` at checked loop boundaries.

When a budget is reached, parsing stops expanding, already processed rows remain visible, and the UI shows a bilingual limit notice with the processed scope and next step. JSON is never shown as an incomplete document. The time budget is cooperative: synchronous schema compiler and reflection-library calls are not forcibly interrupted in the middle of a call.

Each numeric default can be overridden with the matching `GRPC_TOOLSET_LIMIT_*` environment variable: `INPUT_CHARS`, `PAYLOAD_BYTES`, `DECOMPRESSED_BYTES`, `DECOMPRESSION_RATIO`, `TRAILER_BYTES`, `TRAILER_LINES`, `METADATA_LINES`, `FIELD_BYTES`, `SCHEMA_CHARS`, `SCHEMA_TOTAL_CHARS`, `SCHEMA_FILES`, `JSON_CHARS`, `FRAMES`, `FIELDS`, `ROWS`, `DEPTH`, `FIELD_CHARS`, `RENDERED_CHARS`, `HEXDUMP_CHARS`, `BASE64_CHARS`, and `WORK_UNITS`. `GRPC_TOOLSET_LIMIT_TIME_MS` overrides the cooperative time budget; set it to `0` to disable that checkpoint.

## Benchmarks

The project includes a Criterion benchmark for protobuf serialization, deserialization, wire parsing, and the wire-result rendering pipeline. Run the default release benchmarks with:

```sh
cargo bench --bench protobuf
```

The default payload sizes are `64 KiB`, `1 MiB`, and `8 MiB`. To include the `32 MiB`, `128 MiB`, and `256 MiB` stress cases, set `GRPC_TOOLSET_BENCH_LARGE`:

```sh
GRPC_TOOLSET_BENCH_LARGE=1 cargo bench --bench protobuf
```

Run one benchmark group or size with a Criterion filter, for example:

```sh
cargo bench --bench protobuf -- 'schema_decode/1 MiB'
cargo bench --bench protobuf -- 'wire_render_pipeline/8 MiB'
```

The benchmark uses a synthetic `bytes payload = 1` schema. The large cases can use substantial memory, especially for the rendering pipeline, which also builds field rows, a complete hexdump, and base64 output. It is a performance probe for the current processing core, not a replacement for the 32 MiB web request limit.

### Language

The site supports Chinese and English. On the first visit, it uses the browser's `Accept-Language` header to choose a default language. Chinese (`zh`) and English (`en`) are supported, and the language can also be switched manually from the top bar. The selection is written to the current URL's `lang` parameter, for example `/?lang=en`.

## Project structure

```text
src/
├── main.rs            Router assembly (assets / runtime / discover + body limit)
├── i18n.rs            Chinese/English negotiation, switching, and text selection
├── layout.rs          Root layout: top bar, navigation, and document shell
├── style.rs           Stylesheet served directly as the /app.css route
├── components.rs      Result components (metrics, banners, and field tables)
├── pages/
│   ├── home.rs        Overview: wire-type reference and gRPC framing guide
│   ├── wire.rs        Schema-free decoder page + result shard
│   └── schema.rs      Schema codec page + deserialization / serialization shards
└── pb/
    ├── codec.rs       Hex / base64 text <-> bytes and hexdump
    ├── frame.rs       gRPC length-prefixed framing
  ├── limits.rs      Shared processing and rendering budgets
    ├── wire.rs        Wire-format parsing and candidate interpretations
    └── schema.rs      protox compilation + prost-reflect dynamic codec
  benches/
  └── protobuf.rs        Criterion benchmarks for schema and wire processing
```

## Implementation notes

- **The dependency is pinned to the Topcoat `0.9.0` release on crates.io.**
- **Schema compilation stays in memory:** a custom `FileResolver` maps the submitted workspace files; only built-in `google/protobuf/*`
  imports use `GoogleFileResolver`. The resolver does not read arbitrary local paths or network URLs.
- **Interaction follows the "page-owned signals -> shard arguments" pattern.** Only the result panel is re-rendered on the server,
  so the input area and its in-progress content remain untouched.
- Typing alone does not make a request: draft signals are read and written in the browser. A server re-render happens only when a button is clicked
  or a select changes the submitted value.

## Known limitations

- **Zero-argument shards cannot re-render:** the Topcoat client always sends `args: []`, while the server deserializes a zero-argument shard as `()`
  (expecting JSON `null`) and returns 400. Each shard therefore has at least one argument in this project.
- Compressed frames (flag 1) are decompressed only when `gzip` is explicitly selected; other message encodings are not supported.
- gRPC-Web inspection accepts pasted Binary/Text response bodies; it does not call services or interpret trailer values.
- Schema-free parsing is heuristic: multiple candidate interpretations may be shown at once, and the true type must be determined from business context.
- The runtime endpoint sends page signals (source, payload, and JSON) back to the server; the request body limit has been raised to 32 MiB.

## Contributing

Read [CONTRIBUTING.md](CONTRIBUTING.md) for toolchain setup, the exact CI checks,
browser tests, and contribution licensing. Use [SUPPORT.md](SUPPORT.md) for
questions and the issue forms for reproducible bugs.

## Security

Do not open public issues for vulnerabilities. Use GitHub private vulnerability
reporting as described in [SECURITY.md](SECURITY.md). The intended data boundary
and logging checklist are in [docs/DATA_HANDLING.md](docs/DATA_HANDLING.md).

## License

MIT. See [LICENSE](LICENSE). Distributed binaries and container images also include [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md); the Docker image keeps both files under `/usr/share/licenses/grpc-toolset/`.
