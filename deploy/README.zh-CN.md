# Ubuntu + Caddy 自托管部署

本文说明如何在 Ubuntu 虚拟机上运行 `grpc-toolset` 发布版二进制，并使用 Caddy 负责 HTTPS、反向代理和基础请求边界。

配套文件：

- [`install.sh`](install.sh)：Ubuntu 一键安装、配置和启动脚本。
- [`Caddyfile`](Caddyfile)：Caddy 配置模板。
- [`grpc-toolset.service`](grpc-toolset.service)：systemd 服务单元模板。

本文假设使用一个公网域名，例如 `grpc.example.com`。文中的域名、邮箱和路径都是示例，部署前请替换为实际值。

## 0. 一键部署（推荐）

将整个 `deploy` 目录上传到 Ubuntu 虚拟机，并把 Linux release 二进制一并放入该目录。推荐将二进制命名为 `grpc-toolset`；如果目录中只有一个 Linux ELF 可执行文件，脚本也会自动识别它。

确认 DNS 已将域名指向虚拟机，并确保云安全组和防火墙允许 TCP `80`、`443` 后，在 Ubuntu 上执行：

```sh
cd /path/to/deploy
chmod +x install.sh
sudo ./install.sh --domain grpc.example.com --email admin@example.com
```

如果使用 Release 压缩包，二进制位于压缩包根目录；若它不在当前 `deploy/` 目录内，请加 `--binary ../grpc-toolset`。

脚本会自动完成：

- 安装 Caddy 官方软件源和所需软件；
- 创建 `grpc-toolset` systemd 专用用户与 `/opt/grpc-toolset`；
- 安装上传的二进制并保留上一个版本为 `grpc-toolset.previous`；
- 根据参数渲染 `Caddyfile` 与 systemd service，统一域名、规范 URL、监听端口和路径；
- 校验并安装配置，启动应用和 Caddy，最后检查本机上游是否可用。

脚本不会修改上传目录中的模板文件，已存在的 `/etc/caddy/Caddyfile` 和 systemd service 会先备份为带时间戳的 `.bak.*` 文件。默认二进制路径、端口和安装目录分别是自动识别、`1234`、`/opt/grpc-toolset`。

非交互部署可以显式指定二进制和规范 URL：

```sh
sudo ./install.sh \
  --domain grpc.example.com \
  --email admin@example.com \
  --binary ./grpc-toolset \
  --public-url https://grpc.example.com
```

如需备案号，增加 `--icp-number VALUE`；如需自定义端口或安装目录，增加 `--port PORT`、`--app-dir /absolute/path`。自动 HTTPS 仍要求真实域名的 DNS、TCP `80/443` 和系统时间均正常。

## 1. 部署拓扑

```text
浏览器
  |
  | HTTPS :443 / HTTP :80
  v
Caddy
  |
  | HTTP 127.0.0.1:1234
  v
grpc-toolset 二进制进程
```

应用只绑定虚拟机回环地址 `127.0.0.1:1234`，因此公网只暴露 Caddy 的 `80/443`。Caddy 会自动申请和续期 Let's Encrypt 证书；如果域名或网络环境不满足 ACME 条件，见文末的内网部署说明。

默认部署参数如下：

| 项目 | 示例值 | 说明 |
| --- | --- | --- |
| 域名 | `grpc.example.com` | DNS 的 A/AAAA 记录指向 Ubuntu 虚拟机 |
| 部署用户 | `grpc-toolset` | 只用于运行服务，不允许登录 |
| 应用目录 | `/opt/grpc-toolset` | 只放发布版二进制 |
| 上游地址 | `127.0.0.1:1234` | systemd 与 Caddy 必须一致 |
| 规范 URL | `https://grpc.example.com` | `GRPC_TOOLSET_PUBLIC_URL` 的值 |

## 2. 前置条件

### 2.1 DNS 和网络

在启动 Caddy 前完成以下检查：

1. 为域名配置 A 记录，指向虚拟机公网 IPv4 地址。
2. 如果配置了 AAAA 记录，确认 IPv6 也确实能到达这台虚拟机；错误的 AAAA 记录会导致部分客户端无法访问。
3. 在云平台安全组、虚拟机防火墙和上游网络中放行 TCP `80`、`443`。SSH 端口只对管理来源开放。
4. 不要放行 TCP `1234`。该端口只应从虚拟机本机访问。

使用 UFW 时可以这样配置：

```sh
sudo ufw allow OpenSSH
sudo ufw allow 80/tcp
sudo ufw allow 443/tcp
sudo ufw enable
sudo ufw status verbose
```

### 2.2 构建环境和二进制架构

发布二进制必须和 Ubuntu 虚拟机的 CPU/操作系统匹配。macOS 上直接执行的二进制不能复制到 Ubuntu 上运行；最简单可靠的方式是在目标 Ubuntu 虚拟机中构建，或者使用针对 Linux 的构建机/CI。

在 Ubuntu 中从源码构建时，需要 Rust stable、Git 和编译工具：

```sh
sudo apt update
sudo apt install -y build-essential pkg-config git curl ca-certificates
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
. "$HOME/.cargo/env"
```

然后在项目目录构建：

```sh
cargo build --release
```

生成的 `target/release/grpc-toolset` 已在编译阶段嵌入 Topcoat runtime，不需要额外复制前端 `assets/` 目录。发布机只需要二进制和 systemd 配置，不需要安装 Node.js。

如果在另一台 Linux 构建机编译，可以把二进制上传到虚拟机，例如：

```sh
scp target/release/grpc-toolset ubuntu@YOUR_VM_IP:/tmp/grpc-toolset
```

## 3. 手动部署步骤（不使用脚本时）

以下步骤与 `install.sh` 完成的动作相同，适合需要逐项审批或定制系统策略的环境。

### 3.1 安装 Caddy

以下命令使用 Caddy 官方 Debian/Ubuntu 软件源。若机器已有企业内部 Caddy 软件源，保留现有来源即可，但要确保 Caddy 版本支持 `request_body`、`encode` 和 `reverse_proxy` 指令。

```sh
sudo apt install -y debian-keyring debian-archive-keyring apt-transport-https curl
curl -1sLf 'https://dl.cloudsmith.io/public/caddy/stable/gpg.key' | sudo gpg --dearmor --yes -o /usr/share/keyrings/caddy-stable-archive-keyring.gpg
curl -1sLf 'https://dl.cloudsmith.io/public/caddy/stable/debian.deb.txt' | sudo tee /etc/apt/sources.list.d/caddy-stable.list
sudo apt update
sudo apt install -y caddy
```

安装后 Caddy 的 systemd 服务通常已经存在，配置文件路径为 `/etc/caddy/Caddyfile`。

## 4. 安装二进制和 systemd 服务

### 4.1 创建专用用户和目录

```sh
sudo useradd --system --home-dir /opt/grpc-toolset --shell /usr/sbin/nologin grpc-toolset
sudo install -d -o grpc-toolset -g grpc-toolset -m 0755 /opt/grpc-toolset
```

如果用户已经存在，`useradd` 报告用户已存在时可以忽略，继续执行目录创建命令。

安装发布版二进制：

```sh
sudo install -o grpc-toolset -g grpc-toolset -m 0755 target/release/grpc-toolset /opt/grpc-toolset/grpc-toolset
```

如果二进制在 `/tmp`，把上面的源路径换成 `/tmp/grpc-toolset`。确认文件属于正确架构：

```sh
file /opt/grpc-toolset/grpc-toolset
```

### 4.2 配置环境变量

先把服务模板安装到 systemd 配置目录：

```sh
sudo install -o root -g root -m 0644 \
  deploy/grpc-toolset.service /etc/systemd/system/grpc-toolset.service
sudoedit /etc/systemd/system/grpc-toolset.service
```

至少替换这一行中的域名：

```ini
Environment=GRPC_TOOLSET_PUBLIC_URL=https://grpc.example.com
```

`GRPC_TOOLSET_PUBLIC_URL` 必须是规范的 HTTPS 来源，不要加结尾 `/`。它用于生成 canonical URL、Open Graph URL 和 `sitemap.xml`；未设置时，`/sitemap.xml` 会返回 `503`，这是应用为避免生成错误绝对 URL 的保护行为。

如需展示备案号，再取消并修改服务文件中的 `GRPC_TOOLSET_ICP_NUMBER` 示例行。没有该配置时不要填占位符。

服务模板默认设置：

- `HOST=127.0.0.1`：应用不直接接受公网连接；
- `PORT=1234`：与 Caddyfile 的 upstream 一致；
- 应用只向 stderr 输出少量诊断信息，没有可调日志级别；
- `MemoryMax=512M`：为单个服务进程设置基础内存上限，可按实际流量调整。

受控 unary 与服务端流式 outbound RPC 默认关闭。模板只引用可选的 `/etc/grpc-toolset/rpc-targets.env`；该文件不存在或未设置 `GRPC_TOOLSET_RPC_TARGETS` 时，页面不能发起真实调用。只有完成部署方安全/滥用评审并配置出口网络策略后，才创建该文件并写入严格 JSON allowlist。每个目标必须使用公网数值 IPv4、独立 TLS DNS 名和精确方法名；用户不能输入地址。Bearer token 由调用者在页面逐次提供，不要放进 systemd 环境文件。流式调用复用同一目标/方法限制，并在客户端取消或离页时关闭上游连接。

示例文件应由部署配置管理创建，并限制为 `root:root`、模式 `0600`。配置格式和固定地址要求见 [GTS-412](../docs/GTS-412-controlled-unary-grpc-client.zh-CN.md)；流式调用预算与取消行为见 [GTS-413](../docs/GTS-413-server-streaming-rpc.zh-CN.md)。Caddy、WAF、trace 和错误上报仍必须关闭请求及响应正文采集。

加载并启动服务：

```sh
sudo systemctl daemon-reload
sudo systemctl enable --now grpc-toolset
sudo systemctl status grpc-toolset --no-pager
```

先绕过 Caddy 做本机检查：

```sh
curl --fail --silent --show-error http://127.0.0.1:1234/healthz >/dev/null
```

如果检查失败，先查看应用日志和监听状态，不要继续配置证书：

```sh
sudo journalctl -u grpc-toolset -n 100 --no-pager
sudo ss -ltnp | grep ':1234'
```

正常情况下应看到服务监听 `127.0.0.1:1234`，而不是 `0.0.0.0:1234`。

## 5. 配置 Caddy

把配置模板复制到 Caddy 的配置路径：

```sh
sudo install -o root -g root -m 0644 deploy/Caddyfile /etc/caddy/Caddyfile
sudoedit /etc/caddy/Caddyfile
```

修改两个占位值：

1. `admin@example.com` 改成接收证书通知的邮箱。
2. `grpc.example.com` 改成真实域名，并确保该域名的 DNS 已指向本机。

格式化并校验配置：

```sh
sudo caddy fmt --overwrite /etc/caddy/Caddyfile
sudo caddy validate --config /etc/caddy/Caddyfile --adapter caddyfile
```

校验成功后启动或重载 Caddy：

```sh
sudo systemctl enable --now caddy
sudo systemctl reload caddy
sudo systemctl status caddy --no-pager
```

### Caddyfile 的边界说明

配套配置有意不启用访问日志。Caddy 访问日志可能记录 query string，而用户提供的内容不应进入基础设施日志；也不要自行添加记录请求正文、表单字段、Schema、JSON、hexdump 或 base64 的日志格式。

配置中的 `request_body` 将代理层请求体限制为 `32MB`，与应用 `/_topcoat` runtime 的 `32 MiB` 请求上限保持同一数量级。应用内部对载荷、Schema、JSON、字段数量和结果输出还有更细的处理预算；不要为了“放大上传”而只修改 Caddy 限制。

Caddy 的 `reverse_proxy` 会处理标准的 `X-Forwarded-*` 头和协议升级，Topcoat 的运行时请求可以通过同一个 HTTPS 站点转发。配置中的 120 秒超时是代理保护值，不代表应用会把数据保存 120 秒。

## 6. 验证公网访问

将下方域名替换成实际域名：

```sh
curl --fail --silent --show-error -o /dev/null -D - \
  https://grpc.example.com/
curl --fail --silent --show-error -o /dev/null -D - \
  https://grpc.example.com/robots.txt
curl --fail --silent --show-error -o /dev/null -D - \
  https://grpc.example.com/sitemap.xml
```

预期结果：

- 首页返回 `200`，并且由 Caddy 提供 HTTPS 证书；
- `robots.txt` 返回 `200`；
- 已配置 `GRPC_TOOLSET_PUBLIC_URL` 时，`sitemap.xml` 返回 `200`；
- 响应中包含 `Strict-Transport-Security`、`X-Content-Type-Options` 等安全头；
- 外部无法直接连接 `1234`，应用仅通过 Caddy 访问。

随后在浏览器中实际检查 `/wire` 和 `/schema` 的提交、错误提示和中英文切换。测试只使用合成的 payload、Schema 和 JSON。

如果公网请求失败，按顺序查看：

```sh
sudo systemctl status grpc-toolset --no-pager
sudo systemctl status caddy --no-pager
sudo journalctl -u grpc-toolset -n 100 --no-pager
sudo journalctl -u caddy -n 100 --no-pager
sudo ss -ltnp | grep -E ':(80|443|1234)'
```

常见现象：

| 现象 | 优先检查 |
| --- | --- |
| Caddy 返回 `502` | systemd 是否运行、应用是否监听 `127.0.0.1:1234`、Caddyfile upstream 是否一致 |
| 证书申请失败 | A/AAAA 记录、云安全组、UFW、TCP `80/443` 是否从公网可达 |
| `/sitemap.xml` 返回 `503` | systemd 中的 `GRPC_TOOLSET_PUBLIC_URL` 是否为完整 HTTPS URL，然后执行 `daemon-reload` 和重启 |
| 请求体返回 `413` | 是否超过 Caddy `32MB` 或应用的 runtime 上限；不要直接取消限制 |
| 页面可打开但提交失败 | 浏览器开发者工具中的响应状态、应用日志和 Caddy 错误日志；不要把真实 payload 粘进日志或命令行 |

## 7. 发布升级和回滚

每次升级前，在构建机生成新的 release binary，并先检查其架构。推荐先写入临时文件，再原子替换正式文件：

```sh
scp target/release/grpc-toolset ubuntu@YOUR_VM_IP:/tmp/grpc-toolset.new
ssh ubuntu@YOUR_VM_IP 'sudo install -o grpc-toolset -g grpc-toolset -m 0755 /tmp/grpc-toolset.new /opt/grpc-toolset/grpc-toolset.new'
ssh ubuntu@YOUR_VM_IP 'sudo cp -a /opt/grpc-toolset/grpc-toolset /opt/grpc-toolset/grpc-toolset.previous'
ssh ubuntu@YOUR_VM_IP 'sudo mv /opt/grpc-toolset/grpc-toolset.new /opt/grpc-toolset/grpc-toolset && sudo systemctl restart grpc-toolset'
```

重启后执行本机和公网检查。若新版本异常，可以回滚二进制：

```sh
sudo cp -a /opt/grpc-toolset/grpc-toolset.previous /opt/grpc-toolset/grpc-toolset
sudo chown grpc-toolset:grpc-toolset /opt/grpc-toolset/grpc-toolset
sudo chmod 0755 /opt/grpc-toolset/grpc-toolset
sudo systemctl restart grpc-toolset
```

修改 Caddy 配置时始终先执行 `caddy validate`，再执行 `systemctl reload caddy`。Caddy 配置错误时不要直接覆盖一份正在工作的配置。

## 8. 数据和安全边界

应用的行为是：用户点击 Decode、Apply schema、Deserialize 或 Serialize 后，相关 payload、`.proto` 源码和 JSON 会发送到服务端内存中处理。应用没有账号、历史记录或服务端文件存储，但这不等于部署环境不会产生日志、备份或内存转储。

生产环境请保持以下边界：

- 不向公开实例提交密钥、PII、客户数据或未脱敏的生产流量；
- Caddy 不启用访问日志；应用没有可调日志级别，不要依赖 `RUST_LOG` 或长期打开调试输出；
- 不在错误上报、trace、APM、CDN/WAF 或分析工具中采集请求正文和表单信号；
- 继续保留 Caddy、应用和云防火墙的请求大小限制；
- 应用端口只绑定回环地址，安全组和 UFW 都不要暴露 `1234`；
- 排障命令使用合成数据，并在分享日志前检查 URL、query string 和异常上下文。

更完整的数据处理边界见项目根目录的 [`docs/DATA_HANDLING.md`](../docs/DATA_HANDLING.md)。

## 9. 无公网证书的内网部署

如果站点只在内网使用，可以将站点块改为使用 Caddy 内置 CA：

```caddyfile
internal.example.local {
    tls internal
    # 保留 Caddyfile 中的 encode、request_body、header、reverse_proxy 配置
}
```

访问客户端必须信任 Caddy 的本地根证书。内网场景不要把 `internal.example.local` 当作公网 SEO 的规范 HTTPS URL，也不要在没有确认客户端信任链的情况下启用长期 HSTS。公网部署仍应使用可公开解析的域名和自动 HTTPS。
