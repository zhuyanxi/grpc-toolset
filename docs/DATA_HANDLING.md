# Data Handling and Logging Checklist

This checklist is part of the public-beta data boundary for gRPC Toolset. It applies to the Rust process, reverse proxy, CDN/WAF, error reporting, tracing, metrics, and analytics configuration used to deploy the site.

## User-facing boundary

- Server-mode payloads, pasted headers/trailers, `.proto` source, FileDescriptorSet bytes, and JSON are sent to the server only when the user submits an action. Browser-local wire mode sends no payload or derived result to the application; the page and WASM code still load over the network.
- The Schema page's real outbound unary RPC is disabled unless `GRPC_TOOLSET_RPC_TARGETS` contains a valid deployment allowlist. On an explicit Send action, the applied descriptor set, request JSON, and optional Bearer token pass through this server to one configured target over verified TLS. The application accepts no user-supplied endpoint or DNS name and does not persist the credential, request, or response; deployment proxies and observability sinks must also exclude request bodies.
- Server-streaming RPC uses the same default-disabled target/method allowlist. An explicit Start sends one bounded request to this server; SSE response messages are forwarded incrementally, and browser cancellation or page navigation drops the upstream stream. The application does not store stream messages or trailer values; reverse proxies and observability sinks must exclude both request and response bodies.
- The application has no accounts, history, team workspace, or server-side file storage.
- The application does not intentionally persist payloads, schemas, JSON, decoded field values, hexdumps, or encoded output.
- Result downloads are generated locally from the displayed output and do not trigger another submission; downloaded files may still contain sensitive debugging data and must be handled securely.
- Users must redact secrets, PII, customer data, identifiers, and unsanitized production traffic before submission.

## Fields that must not be logged or captured

- HTTP or Topcoat runtime request bodies;
- form signal values, including payload, schema, message name, and JSON;
- RPC authorization metadata, outbound request JSON, remote response JSON, and remote status text;
- streamed RPC response messages and trailer/status values;
- decoded field values, raw bytes, hexdumps, hex output, and base64 output;
- clipboard contents, error contexts containing input, and user-provided query parameters;
- full request-body captures in access logs, error reports, traces, APM snapshots, or analytics events.

## Allowed operational metadata

Use only bounded metadata needed to operate the service, such as route category, status code, duration, request-size bucket, response-size bucket, and a fixed error or resource-limit category. Do not derive labels or metric names from user input. Define retention and access permissions for every enabled log or metric sink.

## Deployment review

- [ ] Rust application logs do not include request bodies or input values.
- [ ] Reverse proxy access and error logs have request-body logging disabled.
- [ ] CDN/WAF inspection, sampling, and replay features exclude request bodies.
- [ ] Error reporting and tracing scrub request bodies, signal arguments, and input-bearing query strings.
- [ ] Outbound RPC remains disabled unless the deployment allowlist and egress policy have been reviewed; configured targets use fixed public IPv4 addresses and TLS hostname verification.
- [ ] Server-streaming RPC uses the same target allowlist and closes upstream work on browser cancellation, page departure, or any stream budget limit.
- [ ] Metrics and analytics use bounded categories and contain no payload-derived labels.
- [ ] A synthetic marker is sent through success, failure, and oversized-request checks; no configured sink contains the marker.
- [ ] Log retention, access permissions, and incident handling are documented by the deployment owner.

## Self-hosting

Run the application locally or behind a trusted proxy when the data cannot be sent to a public service:

```sh
HOST=127.0.0.1 PORT=8080 cargo run
```

For a public origin, set `GRPC_TOOLSET_PUBLIC_URL` and verify that the proxy still excludes all fields above. `GRPC_TOOLSET_ICP_NUMBER` is optional and does not change data handling.

---

# 数据处理与日志检查清单

本清单是 gRPC Toolset 公测数据边界的一部分，适用于 Rust 进程、反向代理、CDN/WAF、错误上报、trace、指标和分析服务配置。

## 面向用户的边界

- 服务端模式下，载荷、粘贴的 Headers/Trailers、`.proto` 源码、FileDescriptorSet 字节和 JSON 仅在用户提交后发送。wire 浏览器本地模式不会向应用发送载荷或派生结果；页面和 WASM 代码仍需联网加载。
- Schema 页的真实 outbound unary RPC 仅在 `GRPC_TOOLSET_RPC_TARGETS` 含有效部署 allowlist 时启用。用户明确点击发送后，已应用的 descriptor set、请求 JSON 和可选 Bearer token 会经本站发送到一个通过 TLS 校验的配置目标。应用不接受用户输入 endpoint/DNS 名，也不持久化凭据、请求或响应；部署代理和观测系统仍必须排除请求正文。
- 服务端流式 RPC 复用同一默认关闭的目标/方法 allowlist。用户明确点击开始后，一条有界请求发送到本站；SSE 响应逐条转发，浏览器取消或离页时会 drop 上游流。应用不存储流式消息或 trailer 值；反向代理和观测系统必须排除请求与响应正文。
- 应用没有账号、历史记录、团队空间或服务端文件存储。
- 应用不会主动持久化载荷、Schema、JSON、解析字段值、hexdump 或编码输出。
- 结果下载由浏览器根据当前展示内容本地生成，不会再次提交；下载文件仍可能包含敏感调试数据，必须妥善保管。
- 用户必须在提交前脱敏密钥、PII、客户数据、身份标识和未脱敏生产流量。

## 禁止记录或采集的字段

- HTTP 或 Topcoat runtime 请求正文；
- 表单 signal 值，包括载荷、Schema、消息名和 JSON；
- RPC authorization metadata、outbound 请求 JSON、远端响应 JSON 和远端状态文本；
- 流式 RPC 响应消息以及 trailer/status 值；
- 解析字段值、原始字节、hexdump、hex 输出和 base64 输出；
- 剪贴板内容、包含输入片段的错误上下文，以及用户提供的 query 参数；
- access log、错误上报、trace、APM 快照或分析事件中的完整请求正文。

## 允许的运维元数据

只使用运营服务所需且有界的元数据，例如路由类别、状态码、耗时、请求大小分桶、响应大小分桶和固定的错误/资源限制类别。不得根据用户输入生成标签或指标名。每个日志或指标存储都必须定义保留期限和访问权限。

## 部署检查

- [ ] Rust 应用日志不包含请求正文或输入值。
- [ ] 反向代理 access/error log 已关闭请求正文记录。
- [ ] CDN/WAF 的检查、采样和回放功能排除请求正文。
- [ ] 错误上报和 trace 已清理请求正文、signal 参数和包含输入的 query 字符串。
- [ ] 只有完成 allowlist 与出口策略评审后才启用 outbound RPC；目标使用固定公网 IPv4，并校验 TLS 主机名。
- [ ] 服务端流式 RPC 复用相同目标 allowlist，并在浏览器取消、离页或任一流预算达到时关闭上游工作。
- [ ] 指标和分析只使用有界类别，不包含由载荷生成的标签。
- [ ] 使用一枚合成识别标记执行成功、失败和超大请求检查；所有配置的数据接收端均不含该标记。
- [ ] 部署负责人已记录日志保留期限、访问权限和事故处理方式。

## 自托管

数据不能发送到公共服务时，请在本地或可信反向代理后运行：

```sh
HOST=127.0.0.1 PORT=8080 cargo run
```

公网部署时设置 `GRPC_TOOLSET_PUBLIC_URL`，并验证代理仍排除上述所有字段。`GRPC_TOOLSET_ICP_NUMBER` 为可选配置，不改变数据处理边界。