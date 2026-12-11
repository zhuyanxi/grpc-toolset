# Ubuntu + Caddy deployment

This guide runs the release binary on an Ubuntu host and puts Caddy in front for
HTTPS, reverse proxying, and basic request limits. The Chinese guide
[README.zh-CN.md](README.zh-CN.md) contains the full option reference; this page
is the English quick path.

## Topology

```text
browser
  | HTTPS :443 / HTTP :80
  v
Caddy
  | HTTP 127.0.0.1:1234
  v
grpc-toolset
```

## Prerequisites

- Ubuntu with `systemd`; the installer uses `apt-get`.
- A public DNS name pointing at the host.
- TCP `80` and `443` open in the cloud security group and host firewall.
- A Linux amd64 release binary and its `SHA256SUMS`, or a source build from the
  repository root.

## Quick install

Upload this `deploy/` directory and the Linux binary to the host. Verify the
binary before installing:

```sh
sha256sum -c SHA256SUMS --ignore-missing
chmod +x install.sh
sudo ./install.sh --domain grpc.example.com --email admin@example.com
```

When using the release archive, the binary is in the archive root; pass
`--binary ../grpc-toolset` if it is not inside this `deploy/` directory.

The script:

- installs Caddy from its official repository;
- creates the `grpc-toolset` system user and `/opt/grpc-toolset`;
- installs the binary and keeps the previous copy as `grpc-toolset.previous`;
- renders `Caddyfile` and `grpc-toolset.service` from the templates;
- validates both configurations, starts the services, and checks the local
  upstream.

Existing `/etc/caddy/Caddyfile` and systemd unit files are backed up with a
timestamp before replacement. The template files in the upload directory are not
modified.

Non-interactive example:

```sh
sudo ./install.sh \
  --domain grpc.example.com \
  --email admin@example.com \
  --binary ./grpc-toolset \
  --public-url https://grpc.example.com
```

Useful options: `--port`, `--app-dir`, `--binary`, `--public-url`, and
`--icp-number`. The same values can be supplied through `GRPC_TOOLSET_DOMAIN`,
`GRPC_TOOLSET_EMAIL`, `GRPC_TOOLSET_PUBLIC_URL`, `GRPC_TOOLSET_BINARY`,
`GRPC_TOOLSET_PORT`, `GRPC_TOOLSET_APP_DIR`, and `GRPC_TOOLSET_ICP_NUMBER`.

## Configuration

The unit starts the app on `127.0.0.1:1234` with
`GRPC_TOOLSET_PUBLIC_URL=https://grpc.example.com`. Edit
`/etc/systemd/system/grpc-toolset.service` or use a drop-in for other runtime
variables, then run:

```sh
sudo systemctl daemon-reload
sudo systemctl restart grpc-toolset
```

Outbound unary and streaming RPC are disabled by default. To enable them, create
`/etc/grpc-toolset/rpc-targets.env` with a strict JSON allowlist in
`GRPC_TOOLSET_RPC_TARGETS`, then review egress firewall rules, abuse controls,
and billing. Do not put bearer tokens in the environment file. See
[GTS-412](../docs/GTS-412-controlled-unary-grpc-client.zh-CN.md).

## Verification

```sh
curl --fail --silent --show-error https://grpc.example.com/healthz >/dev/null
curl --fail --silent --show-error https://grpc.example.com/ >/dev/null
curl --fail --silent --show-error https://grpc.example.com/sitemap.xml >/dev/null
systemctl status grpc-toolset caddy
```

The app writes monitoring data under `var/access-logs/` relative to
`WorkingDirectory` (`/opt/grpc-toolset`). The unit uses `UMask=027`; keep that
directory readable only by the service account and administrators.

## Container alternative

For a single container, use `deploy/Dockerfile` and mount
`/app/var/access-logs` as a volume. The published image targets `linux/amd64`.
See [Container deployment](../README.md#container-deployment) for the run command.

## Rollback

```sh
sudo systemctl stop grpc-toolset
sudo mv /opt/grpc-toolset/grpc-toolset.previous /opt/grpc-toolset/grpc-toolset
sudo systemctl start grpc-toolset
```

Backups under `/etc/caddy/Caddyfile.bak.*` and
`/etc/systemd/system/grpc-toolset.service.bak.*` can be restored in the same way.
