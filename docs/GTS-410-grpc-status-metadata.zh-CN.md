# GTS-410：检查 gRPC 状态、Headers 与 Trailers

| 字段 | 内容 |
| --- | --- |
| Issue type | Story |
| Status | approved |
| Epic | 证据驱动的产品扩展（[现有 backlog](internal/JIRA_STORIES.zh-CN.md)） |
| Priority | P2 候选；扩展排序：中（1/3） |
| 建议工作量 | 5 SP，排期前校准 |
| Labels | `grpc`, `metadata`, `status`, `privacy` |
| 依赖 | GTS-101 数据处理说明；GTS-103 资源预算；GTS-301 浏览器回归；扩展需求证据 |

**用户故事**

作为排查调用失败的开发者，我希望粘贴脱敏后的 gRPC headers/trailers 并查看 `grpc-status`、`grpc-message` 与 metadata，以便在解析消息之外找到调用失败的线索。

**当前实现**

- 新增独立 `/metadata` 粘贴检查页；接受按行分隔的 Headers/Trailers、HTTP 状态行、`Headers:` / `Trailers:` 和 grpcurl 的 `Response headers/trailers received:` 分段，未分段输入默认按 Trailers 处理。不发起 RPC，也不读取服务端日志。
- 独立显示 HTTP status 与 trailer `grpc-status`；映射 0–16 状态码，支持规范状态名；缺失、未知与重复状态均不判为成功。
- 字段名大小写不敏感，保留来源和重复序号；`grpc-message` 做严格百分号/UTF-8 解码；`-bin` 做有界 Base64 校验并只显示字节数，不显示解码内容。
- `authorization`、`proxy-authorization`、`www-authenticate`、Cookie、含 auth/token/secret/password/credential/session/certificate 等敏感名称的值，以及所有 `-bin` 内容均隐藏；不暴露畸形输入原文。
- 草稿仅在提交后发送；解析使用 `ResourceBudget` 限制文本、非空行数、单字段、累计二进制解码、字段/结果行、工作量和时间，不保存输入或结果。

**建议 Sub-tasks**

1. 建立可复用、受限的 headers/trailers 行解析和状态模型。
2. 接入独立双语 Metadata 检查页、来源/重复字段表与敏感值隐藏。
3. 增加 HTTP/gRPC 状态映射、grpc-message 和 binary metadata 解释。
4. 覆盖格式错误、重复值、预算与三档视口回归。

**验收标准**

- 给定含 `grpc-status: 14` 和编码后的 `grpc-message` 的合成 trailer，显示 `UNAVAILABLE`、解码结果与 Trailer 来源；HTTP 200 且无 gRPC status 仍显示缺失。
- 给定 headers 和 trailers，来源/重复字段清晰可见；非法编码不会导致崩溃，也不会被当作有效的结构化元数据。
- `authorization`、`cookie` 和敏感 `-bin` 字段默认不可见；用户操作后仍不会被写入日志、URL、指标或浏览器持久化存储。
- 超出文本、字段、结果行、Base64 解码或工作预算时显示受限状态与已处理范围，不展示伪装成完整的结果。
- 中英文和 390 px、1018 px、桌面视口均可阅读状态来源与错误，不影响原有 wire/schema 页面。

**不在范围内**

- 向服务端发起真实 RPC、处理认证凭据、通用日志文件导入。
- gRPC-Web trailer 帧解析（见 GTS-406；本 Story 可复用其解析后的字段）。