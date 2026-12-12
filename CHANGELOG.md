# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.1] - 2026-12-12

### Added

- MIT license and third-party notices are now shipped inside the container image
  under `/usr/share/licenses/grpc-toolset/`.
- `SECURITY.md`, contribution guidance, and issue/PR templates.
- Continuous integration for formatting, Clippy, tests, and dependency updates.
- `/healthz` liveness endpoint, plus `--version` and `--help` CLI flags.
- Tagged releases now publish a `linux/amd64` tarball, `SHA256SUMS`, and license
  files.
- A `cargo-fuzz` harness for the local wire and PCAP parsers.

### Changed

- Documentation now distinguishes pseudonymized IP hashes from anonymized data.
- The binary export Dockerfile is now `Dockerfile.export`; the runtime image stays
  at `deploy/Dockerfile`.
- Release builds use thin LTO, one codegen unit, and symbol stripping.
- Health probes no longer enter the `/monitor` access statistics.

### Removed

- The ineffective `RUST_LOG` setting. The application writes limited diagnostics
  to stderr and does not install a tracing subscriber.

### Security

- Added a vulnerability disclosure process for parser, outbound RPC, and data
  handling issues.

## [0.1.0] - 2026-12-11

### Added

- Schema-free `/wire` decoding with gRPC framing, gRPC-Web trailer inspection,
  payload comparison, and an optional browser-local WASM parser.
- `/schema` in-memory `.proto` compilation, FileDescriptorSet import,
  serialization/deserialization, and schema compatibility comparison.
- `/metadata` gRPC status and metadata inspection with sensitive-value redaction.
- Optional outbound unary and server-streaming RPC against an explicit target and
  method allowlist.
- Unlisted `/monitor` page backed by local Parquet files and DuckDB.
- Standalone binary, `linux/amd64` container image, and Ubuntu + Caddy deployment
  templates.

[Unreleased]: https://github.com/zhuyanxi/grpc-toolset/compare/v0.1.1...HEAD
[0.1.1]: https://github.com/zhuyanxi/grpc-toolset/releases/tag/v0.1.1
[0.1.0]: https://github.com/zhuyanxi/grpc-toolset/releases/tag/v0.1.0
