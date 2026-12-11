# gRPC Toolset

[English version](README.md)

[![CI](https://github.com/zhuyanxi/grpc-toolset/actions/workflows/ci.yml/badge.svg)](https://github.com/zhuyanxi/grpc-toolset/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Latest release](https://img.shields.io/github/v/release/zhuyanxi/grpc-toolset)](https://github.com/zhuyanxi/grpc-toolset/releases)

基于 [Topcoat](https://github.com/tokio-rs/topcoat) 的 gRPC / protobuf 消息调试与处理站点。
页面由 Rust 服务端渲染；服务端工作流使用 Topcoat signals + shards，`/wire` 可选本地模式则在 Web Worker 中运行同一套有界 Rust parser 的 WebAssembly 构建，无需独立 JavaScript 前端构建。

## 状态

`0.1.x` 为实验性版本，路由、环境变量与数据格式在 1.0 前可能变化。不要把它直接暴露在不可信公网流量下；请配合反向代理、限流与出口控制，并阅读 [SECURITY.md](SECURITY.md) 与 [docs/DATA_HANDLING.md](docs/DATA_HANDLING.md)。文档入口见 [docs/README.md](docs/README.md)。

## 环境要求

- Rust 1.98 或更高（已在 1.99 验证）。`rust-toolchain.toml` 固定了验证过的工具链与 `wasm32-unknown-unknown` target，执行 `rustup show` 即可安装。
- Node.js 20 或更高，用于 Playwright 浏览器回归测试。
- 源码构建支持 Linux 或 macOS；发布的容器镜像仅 `linux/amd64`，其它架构需自行从源码构建。

## 功能

### 路径一 · 无 Schema 反序列化（`/wire`）

没有 proto 也能读。粘贴 hex 或 base64 载荷，按 protobuf 线格式逐字段还原：

- 可选择服务端或浏览器本地处理；本地模式复用共享 Rust parser 的 WASM，只支持裸消息和未压缩 gRPC 帧，不会静默回退服务端；
- 自动识别 gRPC 分帧（`1 字节压缩标志 + 4 字节大端长度`），逐帧剥离后分别解析；
- 显式选择 gzip 后才解压压缩帧，并限制累计解压量和单帧膨胀比；
- 检查粘贴的 gRPC-Web Binary/Text 响应体，区分数据帧与 trailer 帧，且不展示 trailer 值；
- 对每个字段给出**全部候选解释**，而不是拍一个类型：
  - varint → `uint64` / `int64` / zigzag `sint64` / `uint32` / `bool`；
  - 64-bit → `fixed64` / `sfixed64` / `double`；
  - 32-bit → `fixed32` / `sfixed32` / `float`；
  - length-delimited → `string` / `bytes` / 嵌套消息 / packed 重复字段；
- 启发式递归展开嵌套消息与 group，字段路径形如 `3.1`，偏移换算为**绝对偏移**；
- 输出原始字节 hexdump，便于与抓包结果逐字节比对。
- 按帧、字段路径、重复出现序号和原始线格式字节比较两份载荷；启发式嵌套候选会标为“不确定”。
- 可在浏览器本地下载当前 hexdump、base64 和字段行；部分字段导出会附带完整性元数据。

### 路径二 · 有 Schema 的序列化与反序列化（`/schema`）

添加最多 4 个使用规范相对路径的 `.proto` 文件，或导入二进制 FileDescriptorSet，**在内存中编译/加载 Schema（不需要 protoc）**，然后双向转换。源码 import 只会查找已提交的工作区文件和内置 `google/protobuf/*` 标准库：

- 反序列化：`字节 → 结构化字段 → JSON`，还原字段名、枚举名、嵌套消息、`repeated` / `map` / `oneof`，并标出 schema 里不存在的未知字段号；
- 序列化：`JSON → 字节`，输出 hex 与 base64，同时给出字段结构；
- 点击消息列表即可填入目标消息名。
- 没有 `.proto` 源码时，可导入 protoc 或 Buf build 生成的二进制 FileDescriptorSet。
- 可比较两份可独立编译的 `.proto`，按消息名、字段号和枚举数值匹配；结果区分潜在 wire 风险、JSON/源码变化与人工核查，不承诺普遍兼容。
- 可在浏览器本地下载完整 JSON、hex、base64 和字段行；截断的原始输出不会伪装成完整文件。

### 路径三 · gRPC 状态与 Metadata 检查（`/metadata`）

粘贴按行分隔的响应 Headers/Trailers、HTTP 状态行或 grpcurl 的响应 Headers/Trailers 片段。检查器区分 HTTP 与 gRPC 状态，解码百分号编码的 `grpc-message` 并映射已知 `grpc-status`。缺失或重复状态不会被当作成功。Authorization、Cookie、敏感名称字段以及所有 `-bin` 内容均隐藏；二进制 Metadata 只验证 Base64 并统计字节数。

### 访问监控（`/monitor`，不在导航中）

页面未加入顶栏与 sitemap，仅供手动输入路由查看。请求元数据经 pathless Layer 采集，先缓冲再写成 `var/access-logs/dt=.../hour=.../part-*.parquet`，
用静态链接的进程内 DuckDB 聚合，展示访问概况、趋势、热门页面与异常访问。
不保存请求体、载荷、原始 IP 或 Header 值，也不需要任何外部数据库服务。
完整字段、目录结构与查询逻辑见 [GTS-415 访问监控说明](docs/GTS-415-access-monitoring.zh-CN.md)。

## 安装

### 容器镜像

```sh
docker pull <DOCKERHUB_USERNAME>/grpc-toolset:<tag>
docker run --rm -p 1234:1234 \
  -e GRPC_TOOLSET_PUBLIC_URL=https://grpc.example.com \
  -v grpc-toolset-logs:/app/var/access-logs \
  <DOCKERHUB_USERNAME>/grpc-toolset:<tag>
```

镜像仅提供 `linux/amd64`，以非 root 用户运行。详见[容器部署](#容器部署)与 [docs/CONFIGURATION.md](docs/CONFIGURATION.md)。

### 发布二进制

打 tag 的发布流水线会附上 `linux/amd64` tar 包、`SHA256SUMS` 与许可证文件。（`v0.1.0` 早于该流程，请使用容器镜像或从源码构建。）运行前先校验：

```sh
sha256sum -c SHA256SUMS --ignore-missing
tar -xzf grpc-toolset-<tag>-linux-amd64.tar.gz
./grpc-toolset --version
```

### 从源码构建

```sh
git clone https://github.com/zhuyanxi/grpc-toolset.git
cd grpc-toolset
rustup show
cargo build --release --locked
```

使用 `topcoat dev` 时安装匹配的 CLI：`cargo install topcoat-cli@0.9 --locked`。

## 运行

```sh
topcoat dev          # 推荐：自动打包资源 + 热重载，默认 http://127.0.0.1:3000
```

或者直接构建并运行。运行时脚本会在编译阶段嵌入二进制，无需额外复制 `assets/` 目录：

```sh
cargo run
```

发布版本：

```sh
cargo build --release
```

生成的 `target/release/grpc-toolset` 可单独部署运行。

切换端口：`HOST=0.0.0.0 PORT=8080 topcoat dev`

### 浏览器回归测试

启用浏览器本地解析时，先安装 Rust target；Playwright 套件（[tests/e2e/core.spec.mjs](tests/e2e/core.spec.mjs)）会自动在 `http://127.0.0.1:1234` 启动 `cargo run`，只使用合成载荷和 Schema：

```sh
rustup target add wasm32-unknown-unknown
npm install
npx playwright install chromium
GRPC_TOOLSET_LOCAL_WIRE_WASM=1 npm run test:e2e
```

如果之前在未安装 target 时构建过，请在下一次 `cargo run` 或 `cargo build` 设置 `GRPC_TOOLSET_LOCAL_WIRE_WASM=1`，强制 Cargo 重新检查并嵌入 parser。

未安装 Rust target 时，站点仍可构建，但本地模式会禁用并说明原因。浏览器本地模式仍需联网加载页面与 WASM 代码，不代表离线/PWA。

测试覆盖 wire 与 Schema 主流程、双语导航、live region 与表单错误语义、复制和键盘提交、手机字段详情，以及 1440 px、1018 px、390 px 下的页面溢出检查。失败截图和 trace 写入已被 Git 忽略的 `target/playwright`。

### 数据处理与自托管

服务端模式下，点击提交后才会把载荷、Headers/Trailers、`.proto` 源码、FileDescriptorSet 字节和 JSON 发送到服务端。wire 本地模式不会向应用发送载荷或派生结果，只会加载静态页面/WASM 代码。应用没有账号、历史记录或服务端文件存储，但部署基础设施仍可能记录服务端模式请求正文。请勿提交密钥、PII、客户数据或未脱敏生产流量。请阅读站内[数据处理说明](/privacy?lang=zh)和[日志检查清单](docs/DATA_HANDLING.md)。

对于敏感数据，请在你控制的环境中运行 standalone 二进制：

```sh
HOST=127.0.0.1 PORT=8080 cargo run
```

公网部署必须配置反向代理、CDN/WAF、错误上报、trace 和分析服务，不采集请求正文、Schema、JSON、解析字段值、hexdump、base64 输出或用户提供的 query 内容。公网 SEO 路由应将 `GRPC_TOOLSET_PUBLIC_URL` 设置为规范 HTTPS 来源；`GRPC_TOOLSET_ICP_NUMBER` 是可选配置。单机 Ubuntu 部署见 [deploy/README.md](deploy/README.md)（英文）与 [deploy/README.zh-CN.md](deploy/README.zh-CN.md)。

### 容器部署

`deploy/Dockerfile` 用于构建可独立运行的镜像（根目录的 `Dockerfile.export` 仅用于导出静态二进制）。必须从仓库根目录构建，因为编译期需要嵌入运行时脚本和 WASM：

```sh
docker build -f deploy/Dockerfile -t grpc-toolset:local .
docker run --rm --name grpc-toolset -p 1234:1234 \
  -e GRPC_TOOLSET_PUBLIC_URL=https://grpc.example.com \
  -v grpc-toolset-logs:/app/var/access-logs \
  grpc-toolset:local
```

镜像以非 root 用户运行，默认 `HOST=0.0.0.0`、`PORT=1234`，并内置指向 `/healthz` 的健康检查（不计入访问统计）。监控日志写入 `/app/var/access-logs`；需要持久化或在宿主机查看时挂载该目录。其它运行参数通过环境变量传入，例如 `GRPC_TOOLSET_RPC_TARGETS`、`GRPC_TOOLSET_ICP_NUMBER` 和 `GRPC_TOOLSET_LIMIT_*`。发布镜像仅 `linux/amd64`，其它架构需从源码构建。

### 配置

完整说明见 [docs/CONFIGURATION.md](docs/CONFIGURATION.md)。

| 变量 | 默认值 | 用途 |
| --- | --- | --- |
| `HOST` | `127.0.0.1`（二进制）；`0.0.0.0`（镜像） | 监听地址。 |
| `PORT` | `3000`（二进制）；`1234`（镜像） | 监听端口。 |
| `GRPC_TOOLSET_PUBLIC_URL` | 未设置 | 规范 HTTPS 来源，用于 sitemap、canonical 与 JSON-LD。 |
| `GRPC_TOOLSET_ICP_NUMBER` | 未设置 | 可选的页脚备案号。 |
| `GRPC_TOOLSET_RPC_TARGETS` | 未设置（关闭） | 出站 RPC 的 fail-closed JSON allowlist；见 [GTS-412](docs/GTS-412-controlled-unary-grpc-client.zh-CN.md)。 |
| `GRPC_TOOLSET_LIMIT_*` | 有界默认值 | 解析与渲染预算；见[处理预算](#处理预算)。 |

应用没有账号体系或内置认证。请把它放在自己的访问控制、TLS、请求体上限与出口策略之后。

GitHub Actions（`.github/workflows/docker-publish.yml`）**仅在推送 `v*` 标签时触发**，构建 `linux/amd64` 镜像并推送 Docker Hub，镜像标签与 Git 标签完全一致（例如 `v1.2.3`）。推送前需配置仓库 Secrets：`DOCKERHUB_USERNAME` 与 `DOCKERHUB_TOKEN`（Access Token）。镜像名默认为 `<DOCKERHUB_USERNAME>/grpc-toolset`，可通过仓库变量 `DOCKERHUB_IMAGE` 覆盖为完整镜像名。

### 处理预算

网页结果路径使用有界的产品默认值，避免大载荷或恶意构造输入生成无界字段表和输出字符串：

- 解码载荷：`8 MiB`；提交文本：`16 MiB` 字符；
- Metadata 检查：提交文本和累计解码的 `-bin` 字节各限 `8 MiB`；单行/单值受字段字节上限约束，并共享字段、结果行、工作量和时间预算；
- 浏览器本地 wire 模式：共享 parser 限制为解码字节 `8 MiB`、字段/结果行各 `4096`、嵌套深度 `12`、渲染行 `512 KiB`、工作量 `4,000,000`，Web Worker 超时 `750 ms`；
- 粘贴的 Metadata：每次最多 `256` 个非空行，可通过 `GRPC_TOOLSET_LIMIT_METADATA_LINES` 配置；
- 两份载荷比较：解码字节合计 `8 MiB`，并共享字段、结果行、输出、工作量和时间预算；
- 所有帧累计解压输出：`8 MiB`；单帧最大膨胀比：`1000:1`；
- gRPC-Web trailer：每次请求最多 `64 KiB` 和 `256` 行头字段；
- 单个 Schema 源码：`256 KiB` 字符；最多 4 个文件的总源码：`512 KiB` 字符；提交 JSON：`1 MiB` 字符；
- FileDescriptorSet 输入：受 `8 MiB` 载荷上限和相同的 4 文件工作区上限约束；
- 帧数量：`128`；解析字段和结果行：各 `4096`；嵌套深度：`12`；
- 单个 length-delimited 字段预览：`64 KiB` 和 `4096` 个展示字符；
- 结果行文本：`512 KiB`；hexdump 和 base64 输出：各 `256 KiB`；
- 协作式处理预算：`4,000,000` 个工作单元，以及在检查循环边界处累计 `750 ms`。

触发预算后，解析会停止继续展开，已处理的字段行仍会保留，界面显示双语限制说明、已处理范围和下一步建议。JSON 不会以不完整文档形式展示。时间预算是协作式检查：Schema 编译器和反射库的同步调用一旦开始，不会在调用中途被强制打断。

每个数值默认值都可以用对应的 `GRPC_TOOLSET_LIMIT_*` 环境变量覆盖：`INPUT_CHARS`、`PAYLOAD_BYTES`、`DECOMPRESSED_BYTES`、`DECOMPRESSION_RATIO`、`TRAILER_BYTES`、`TRAILER_LINES`、`METADATA_LINES`、`FIELD_BYTES`、`SCHEMA_CHARS`、`SCHEMA_TOTAL_CHARS`、`SCHEMA_FILES`、`JSON_CHARS`、`FRAMES`、`FIELDS`、`ROWS`、`DEPTH`、`FIELD_CHARS`、`RENDERED_CHARS`、`HEXDUMP_CHARS`、`BASE64_CHARS` 和 `WORK_UNITS`。`GRPC_TOOLSET_LIMIT_TIME_MS` 覆盖协作式时间预算，设为 `0` 可关闭该检查点。

## Benchmark

项目内置 Criterion benchmark，用于测试 protobuf 序列化、反序列化、wire 格式解析，以及 wire 结果展示流水线。运行默认的 release benchmark：

```sh
cargo bench --bench protobuf
```

默认 Payload 规格为 `64 KiB`、`1 MiB` 和 `8 MiB`。如果要加入 `32 MiB`、`128 MiB` 和 `256 MiB` 压力测试，设置 `GRPC_TOOLSET_BENCH_LARGE`：

```sh
GRPC_TOOLSET_BENCH_LARGE=1 cargo bench --bench protobuf
```

也可以使用 Criterion 过滤器运行某一组或某一个规格，例如：

```sh
cargo bench --bench protobuf -- 'schema_decode/1 MiB'
cargo bench --bench protobuf -- 'wire_render_pipeline/8 MiB'
```

benchmark 使用合成的 `bytes payload = 1` Schema。大规格测试，尤其是结果展示流水线，可能消耗大量内存，因为它还会生成字段行、完整 hexdump 和 base64 输出。它用于评估当前处理核心，不会改变网页端 32 MiB 请求体上限。

### 语言

站点支持中文和英文。首次访问时会根据浏览器发送的 `Accept-Language` 自动选择语言，当前支持中文（`zh`）和英文（`en`）；也可以通过顶栏手动切换，选择会写入当前 URL 的 `lang` 参数，例如 `/?lang=en`。

## 目录结构

```text
src/
├── main.rs            路由装配（assets / runtime / discover + 请求体上限 + 采集 Layer）
├── access_log.rs      访问元数据缓冲、Parquet 分区写入、保留清理
├── access_analytics.rs 进程内 DuckDB 聚合查询
├── i18n.rs             中英文协商、切换与文案选择
├── layout.rs          根布局：顶栏、导航、文档骨架
├── style.rs           样式，作为 /app.css 路由直接输出
├── components.rs      结果展示组件（指标条、提示条、字段表）
├── pages/
│   ├── home.rs        概览：线类型速查、gRPC 分帧说明
│   ├── wire.rs        无 Schema 解析页 + 结果 shard
│   ├── schema.rs      Schema 编解码页 + 反序列化 / 序列化两个 shard
│   └── monitor.rs     访问监控页 + 聚合结果 shard
└── pb/
    ├── codec.rs       hex / base64 文本 ↔ 字节，hexdump
    ├── frame.rs       gRPC 长度前缀分帧
  ├── limits.rs      共享的处理与渲染预算
    ├── wire.rs        线格式解析与候选解释
    └── schema.rs      protox 编译 + prost-reflect 动态反射编解码
  benches/
  └── protobuf.rs        Schema 和 wire 处理的 Criterion benchmark
```

## 实现要点

- **依赖锁定在 crates.io 发布的 Topcoat `0.9.0`。**
- **Schema 编译走内存，不落盘**：自定义 `FileResolver` 只映射本次提交的工作区文件；`google/protobuf/*`
  交给内置的 `GoogleFileResolver`，不会读取任意本地路径或网络 URL。
- **交互采用「页面持有 signals → 作为参数传给 shard」的写法**。这样只有结果面板在服务端重渲染，
  输入区连同正在编辑的内容不受影响。
- 打字本身不产生请求：草稿信号只在浏览器里读写，服务端从不读取它；只有点击按钮
  或切换下拉框改变「已提交」的值时才会触发重渲染。

## 已知限制

- **零参数的 shard 无法重渲染**：Topcoat 客户端固定发送 `args: []`，而服务端把无参 shard 的
  参数反序列化为 `()`（期望 JSON `null`），会返回 400。本项目因此给每个 shard 至少留一个参数。
- 压缩帧（标志位为 1）仅在显式选择 `gzip` 后解压；暂不支持其他消息编码。
- gRPC-Web 检查只处理用户粘贴的 Binary/Text 响应体，不会调用服务或解释 trailer 值。
- 无 Schema 解析是启发式的：候选解释可能同时出现多个，真实类型需要结合业务上下文判断。
- 运行时端点会把页面里的信号（源码 + 载荷 + JSON）一起回传，请求体上限已放宽到 32 MiB。

## 参与贡献

工具链、CI 检查、浏览器测试与贡献许可说明见 [CONTRIBUTING.md](CONTRIBUTING.md)。提问与支持范围见 [SUPPORT.md](SUPPORT.md)，可复现的问题请使用 issue 表单。

## 安全

不要通过公开 issue 报告漏洞。请按 [SECURITY.md](SECURITY.md) 使用 GitHub 私密漏洞报告。数据边界与日志检查清单见 [docs/DATA_HANDLING.md](docs/DATA_HANDLING.md)。

## 许可证

MIT。详见 [LICENSE](LICENSE)。分发的二进制与容器镜像同时附带 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)；Docker 镜像内这两个文件位于 `/usr/share/licenses/grpc-toolset/`。
