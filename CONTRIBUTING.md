# Contributing to gRPC Toolset

Thanks for considering a contribution. This project is an experimental 0.1.x
toolset, so focused fixes and documentation improvements are especially welcome.

## Prerequisites

- Rust 1.98 or newer. The repository pins a tested toolchain in
  `rust-toolchain.toml`; `rustup show` installs the toolchain and the
  `wasm32-unknown-unknown` target.
- Node.js 20 or newer for the Playwright browser tests.
- Linux or macOS for source builds. The published container image targets
  `linux/amd64` only.

## Setup

```sh
git clone https://github.com/zhuyanxi/grpc-toolset.git
cd grpc-toolset
rustup show
cargo build --locked
npm install
npx playwright install chromium
```

## Checks

Run the same checks as CI before opening a pull request:

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --locked
cargo install cargo-deny --locked  # once
cargo deny check
```

Run the browser regression suite when your change touches pages, shards, or the
local WASM mode:

```sh
npm run test:e2e
```

The suite starts the server on `http://127.0.0.1:1234` with synthetic payloads
only. The `fuzz/` crate contains short fuzz targets for the local wire and PCAP
parsers; see [fuzz/README.md](fuzz/README.md). Do not commit fixtures containing real payloads, schemas, tokens, customer
data, or production traffic.

## Third-party notices

If you add, remove, or upgrade a dependency, regenerate the notices:

```sh
cargo install cargo-about --locked --features cli
python3 scripts/generate-third-party-notices.py
git add THIRD_PARTY_NOTICES.md
```

The generated file is distributed in release archives and container images, so
it must stay in sync with `Cargo.lock`.

## Pull requests

- Keep each pull request focused on one problem.
- Use a clear commit message; Conventional Commits such as `fix(parser): ...`
  or `docs(readme): ...` are preferred but not mandatory.
- Update `README.md` / `README.zh-CN.md`, `docs/`, or `CHANGELOG.md` when behavior
  or configuration changes.
- Describe how you verified the change, including the exact commands.
- Do not include real debugging data in issues, pull requests, screenshots, or
  test fixtures. Redact or replace it with synthetic data.

## Licensing

This project is MIT licensed. By submitting a pull request you confirm that you
have the right to license your contribution under the MIT License
(inbound = outbound). No separate CLA is required.

## Documentation language

- Code comments and identifiers are English.
- User-facing documentation is maintained in English and Chinese where practical.
- Design notes may be written in Chinese, but should include an English summary in
  `docs/README.md`.

## Security

Do not report vulnerabilities in public issues. Follow [SECURITY.md](SECURITY.md)
and use GitHub private vulnerability reporting.
