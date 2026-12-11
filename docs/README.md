# Documentation

User-facing behavior is documented in [README.md](../README.md) and
[README.zh-CN.md](../README.zh-CN.md). This directory keeps the data-boundary
checklist, the configuration reference, and the implementation notes for
individual features.

## Start here

- [Configuration reference](CONFIGURATION.md) — environment variables, defaults,
  and deployment notes.
- [Data handling and logging checklist](DATA_HANDLING.md) — what the app may and
  may not capture. English.
- [Security policy](../SECURITY.md) — private vulnerability reporting.
- [Contributing guide](../CONTRIBUTING.md) — toolchain, checks, and contribution
  licensing.

## Design notes

These notes are implementation records. They may be written in Chinese; the
one-line summary below is the English entry point.

| Note | Summary |
| --- | --- |
| [GTS-401](GTS-401-compressed-grpc-frames.zh-CN.md) | Decompress gRPC frames only with an explicitly selected algorithm. |
| [GTS-402](GTS-402-result-export.zh-CN.md) | Export the current debug result to local files with completeness metadata. |
| [GTS-404](GTS-404-multi-file-schema.zh-CN.md) | Support a bounded multi-file `.proto` workspace. |
| [GTS-406](GTS-406-grpc-web-inspection.zh-CN.md) | Inspect gRPC-Web Binary and Text response bodies without exposing trailer values. |
| [GTS-407](GTS-407-descriptor-set-import.zh-CN.md) | Import a compiled `FileDescriptorSet` without `protoc`. |
| [GTS-408](GTS-408-payload-diff.zh-CN.md) | Compare two protobuf payloads by frame, field path, and wire bytes. |
| [GTS-409](GTS-409-schema-compatibility-diff.zh-CN.md) | Compare two schema versions and classify compatibility risks. |
| [GTS-410](GTS-410-grpc-status-metadata.zh-CN.md) | Inspect gRPC status, headers, and trailers with sensitive values hidden. |
| [GTS-411](GTS-411-local-wire-processing.zh-CN.md) | Run the wire parser locally in a Web Worker via WASM. |
| [GTS-412](GTS-412-controlled-unary-grpc-client.zh-CN.md) | Call an allowlisted unary RPC target with fixed IPv4 and TLS verification. |
| [GTS-413](GTS-413-server-streaming-rpc.zh-CN.md) | Stream server responses through the same target and method allowlist. |
| [GTS-414](GTS-414-pcap-grpc-import.zh-CN.md) | Extract gRPC messages from plaintext PCAP captures. |
| [GTS-415](GTS-415-access-monitoring.zh-CN.md) | Local Parquet access monitoring with an in-process DuckDB query layer. |

## Internal material

Planning and readiness artifacts live under [internal/](internal/). They are
kept for project history and are not user documentation.
