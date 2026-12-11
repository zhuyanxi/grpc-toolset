#!/usr/bin/env python3
"""Generate THIRD_PARTY_NOTICES.md from cargo-about JSON output.

Prerequisites:
    cargo install cargo-about --locked --features cli

The script scans both the server binary dependency graph and the separate
browser WASM crate, merges duplicate crates and license texts, and writes a
deterministic Markdown notice file suitable for release archives and container
images. Run it from the repository root:

    python3 scripts/generate-third-party-notices.py
"""

from __future__ import annotations

import hashlib
import html
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "THIRD_PARTY_NOTICES.md"
MANIFESTS = {
    "server": ROOT / "Cargo.toml",
    "wasm": ROOT / "local-wire-wasm" / "Cargo.toml",
}
SELF_PACKAGES = {"grpc-toolset", "grpc-toolset-local-wire"}


def run_about(manifest: Path, label: str) -> dict:
    command = [
        "cargo",
        "about",
        "generate",
        "--format",
        "json",
        "--locked",
        "--manifest-path",
        str(manifest),
    ]
    result = subprocess.run(command, cwd=ROOT, capture_output=True, text=True)
    if result.returncode != 0:
        sys.stderr.write(result.stderr)
        raise SystemExit(f"cargo-about failed for {label}; is cargo-about installed?")
    return json.loads(result.stdout)


def crate_key(package: dict) -> str:
    return package["id"]


def table_cell(value: str) -> str:
    return value.replace("|", r"\|").replace("\n", " ")


def normalize_license_text(value: str) -> str:
    """Normalize line endings and trailing spaces without changing legal text."""
    lines = value.replace("\r\n", "\n").replace("\r", "\n").split("\n")
    return "\n".join(line.rstrip() for line in lines).strip()


def main() -> None:
    components: dict[str, dict] = {}
    texts: dict[tuple[str, str], dict] = {}

    for label, manifest in MANIFESTS.items():
        data = run_about(manifest, label)
        for entry in data["crates"]:
            package = entry["package"]
            if package["name"] in SELF_PACKAGES:
                continue
            key = crate_key(package)
            component = components.setdefault(
                key,
                {
                    "name": package["name"],
                    "version": package["version"],
                    "license": entry.get("license") or "see license text",
                    "repository": package.get("repository") or "",
                    "targets": set(),
                },
            )
            component["targets"].add(label)

        for license_entry in data["licenses"]:
            text = normalize_license_text(license_entry["text"])
            if not text:
                continue
            text_key = (license_entry["id"], hashlib.sha256(text.encode()).hexdigest())
            group = texts.setdefault(
                text_key,
                {
                    "id": license_entry["id"],
                    "name": license_entry["name"],
                    "text": text,
                    "used_by": set(),
                },
            )
            for used in license_entry["used_by"]:
                package = used["crate"]
                if package["name"] in SELF_PACKAGES:
                    continue
                group["used_by"].add((package["name"], package["version"]))

    components = {k: v for k, v in components.items() if v["targets"]}
    texts = {k: v for k, v in texts.items() if v["used_by"]}

    if not components:
        raise SystemExit("no third-party components found")

    component_rows = []
    for component in sorted(
        components.values(), key=lambda c: (c["name"].casefold(), c["version"])
    ):
        targets = " + ".join(
            name for name in ("server", "wasm") if name in component["targets"]
        )
        source = (
            f"[repository]({component['repository']})"
            if component["repository"]
            else f"[crates.io](https://crates.io/crates/{component['name']})"
        )
        component_rows.append(
            "| {name} | {version} | {license} | {targets} | {source} |".format(
                name=table_cell(component["name"]),
                version=table_cell(component["version"]),
                license=table_cell(component["license"]),
                targets=targets,
                source=source,
            )
        )

    text_blocks = []
    totals: dict[str, int] = {}
    for group in texts.values():
        totals[group["id"]] = totals.get(group["id"], 0) + 1
    variants: dict[str, int] = {}
    for _, group in sorted(
        texts.items(),
        key=lambda item: (
            item[1]["id"].casefold(),
            sorted(item[1]["used_by"])[0][0].casefold(),
            item[1]["text"][:80],
        ),
    ):
        used_by = ", ".join(
            f"{name} {version}" for name, version in sorted(group["used_by"])
        )
        variants[group["id"]] = variants.get(group["id"], 0) + 1
        variant = (
            f" — text variant {variants[group['id']]} of {totals[group['id']]}"
            if totals[group["id"]] > 1
            else ""
        )
        text_blocks.append(
            f"### {group['name']} (`{group['id']}`){variant}\n\n"
            f"Used by: {used_by}\n\n"
            f"<pre>\n{html.escape(group['text'], quote=False)}\n</pre>\n"
        )

    output = [
        "# Third-Party Notices",
        "",
        "gRPC Toolset is licensed under the MIT License; see [LICENSE](LICENSE).",
        "This file lists third-party Rust crates in the dependency graphs of the",
        "server binary and of the browser-local WASM module embedded in that binary,",
        "together with the license texts that apply to them.",
        "",
        "Generated by `scripts/generate-third-party-notices.py` using `cargo-about`.",
        "Do not edit by hand; regenerate after dependency changes.",
        "",
        "## Components",
        "",
        "| Component | Version | License | Used by | Source |",
        "| --- | --- | --- | --- | --- |",
        *component_rows,
        "",
        "## License texts",
        "",
        *text_blocks,
    ]
    OUTPUT.write_text("\n".join(output).rstrip() + "\n")
    print(
        f"wrote {OUTPUT.relative_to(ROOT)}: "
        f"{len(components)} components, {len(texts)} license texts"
    )


if __name__ == "__main__":
    main()
