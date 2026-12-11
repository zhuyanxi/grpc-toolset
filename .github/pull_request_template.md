## Summary

Describe the change and the problem it solves.

## Verification

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo clippy --all-targets -- -D warnings`
- [ ] `cargo test --locked`
- [ ] `cargo deny check` (if dependencies changed)
- [ ] `npm run test:e2e` (if pages, shards, or local WASM changed)

Commands or manual checks run:

```text

```

## Checklist

- [ ] Tests cover the new or changed behavior, or the change is documentation-only.
- [ ] User-facing docs (`README.md`, `README.zh-CN.md`, `docs/`) are updated.
- [ ] `CHANGELOG.md` is updated for user-visible behavior.
- [ ] No real payloads, schemas, tokens, customer data, or production traffic are included.
- [ ] New dependencies are reflected in `THIRD_PARTY_NOTICES.md` if applicable.
- [ ] I agree my contribution is licensed under the MIT License (inbound = outbound).
