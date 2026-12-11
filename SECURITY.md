# Security Policy

## Supported versions

| Version | Supported |
| --- | --- |
| 0.1.x | Yes |
| Older | No |

## Reporting a vulnerability

Please use GitHub's private vulnerability reporting:

<https://github.com/zhuyanxi/grpc-toolset/security/advisories/new>

If the private advisory form is unavailable, contact the maintainer `@zhuyanxi`
through GitHub and ask for a private channel before sharing details.

Do **not** open a public issue for a suspected vulnerability. Do not attach real
payloads, `.proto` files, tokens, customer data, or production traffic. Use
synthetic data that reproduces the issue and redact identifiers.

A useful report includes:

- affected version, commit, and deployment method (binary, container, or source);
- operating system and architecture;
- the smallest synthetic input and the observed result;
- expected impact, such as denial of service, allowlist bypass, or data exposure;
- whether the issue is reproducible on a clean deployment.

## Scope

In scope:

- memory, CPU, or time exhaustion in the wire, frame, schema, metadata, or PCAP parsers;
- bypass of the outbound RPC target/method allowlist, TLS verification, or rate limits;
- disclosure of payloads, schemas, tokens, raw IPs, or decoded values through logs, exports, errors, or the monitoring page;
- container or systemd configuration weaknesses that weaken the documented isolation;
- authentication or authorization issues in the optional outbound RPC flow.

Out of scope:

- vulnerabilities in Topcoat or other upstream dependencies; report those upstream, but tell us if the impact is specific to this project;
- misconfiguration of an operator's reverse proxy, CDN, WAF, or egress firewall;
- social engineering and physical access;
- findings that require submitting real secrets or production data.

See [docs/DATA_HANDLING.md](docs/DATA_HANDLING.md) for the intended data boundary
and the logging checklist.

## Response process

We aim to acknowledge reports within three business days, provide an initial
assessment within ten business days, and coordinate disclosure after a fix is
available. These are best-effort targets for a small project, not a commercial SLA.

## Safe harbor

We will not pursue legal action for good-faith security research that stays
within the scope above, avoids privacy violations, avoids service disruption,
and gives us a reasonable opportunity to fix the issue before public disclosure.
