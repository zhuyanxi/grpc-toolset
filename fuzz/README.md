# Fuzz targets

The wire and PCAP parsers accept untrusted input, so they are fuzzed through the
same JSON entry point used by the browser-local WASM mode. Run them with a
nightly toolchain:

```sh
cargo install cargo-fuzz --locked
cargo +nightly fuzz run wire -- -max_len=65536
cargo +nightly fuzz run pcap -- -max_len=65536
```

Use synthetic payloads only. Do not add real captures, production traffic, or
customer data to the corpus. The weekly GitHub Actions workflow runs each target
for a short bounded session; it is a smoke test, not a substitute for longer
local fuzzing.
