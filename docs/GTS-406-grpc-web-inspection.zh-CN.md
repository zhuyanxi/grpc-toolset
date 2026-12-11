# GTS-406：检查 gRPC-Web 二进制与文本响应体

| 字段 | 内容 |
| --- | --- |
| Issue type | Story |
| Status | approved |
| Epic | 证据驱动的产品扩展（[现有 backlog](internal/JIRA_STORIES.zh-CN.md)） |
| Priority | P2 候选；扩展排序：高（2/6） |
| 建议工作量 | 8 SP，排期前校准 |
| Labels | `grpc-web`, `wire`, `i18n`, `security` |
| 依赖 | GTS-103 资源预算；GTS-301 浏览器回归；扩展需求证据；GTS-401 仅在解压压缩消息时需要 |

**用户故事**

作为拿到 gRPC-Web 响应体的开发者，我希望区分消息帧与 trailer 帧，并查看文本模式中实际承载的字节，以便定位编码或响应尾部问题。

**当前实现**

- `/wire` 提供明确的 gRPC-Web Binary / Text 模式；只分析用户粘贴的响应体，不抓取 URL、不向目标服务发请求。
- 帧解析区分数据标志 `0x00/0x01` 与 trailer 标志 `0x80`；压缩 trailer `0x81` 和保留标志会明确拒绝。
- Text 模式支持连续的独立 padding base64 块；在逐块解码时应用输入、载荷和工作预算。
- Trailer 校验 header 名称与格式，只显示名称和值字节数，不保存或展示值；raw hexdump/base64 只包含数据帧。
- Trailer 默认限 `64 KiB` 和 `256` 行，可用 `GRPC_TOOLSET_LIMIT_TRAILER_BYTES` 与 `GRPC_TOOLSET_LIMIT_TRAILER_LINES` 调整。压缩数据帧仍需按 GTS-401 显式选择 gzip。

**当前基线与交付范围**

- Binary 与 Text 模式和普通 gRPC / 裸消息模式通过显式选择隔离；摘要分别显示协议模式和帧数。
- Trailer 仅展示有界、安全的字段名和值长度；`grpc-status` 等字段的业务语义解释仍由 GTS-410 负责。
- gRPC-Web raw hexdump/base64 仅输出数据帧，不包含 trailer payload。

**建议 Sub-tasks**

1. 定义 Binary/Text 模式，增加按 5 字节帧头区分数据、trailer 和压缩标志的 parser。
2. 实现有界 Text 解码及 trailer header 名称/值长度 overview，复用 `ResourceBudget` 限制帧、trailer 字节/行和处理工作量。
3. 在 `/wire` 展示中英文协议模式、数据帧字段、压缩状态和脱敏 trailer overview；raw hexdump/base64 排除 trailer bytes。
4. 使用正常、分块 base64、非法 base64、保留标志、压缩 trailer、截断和超限样例覆盖单元与浏览器回归。

**验收标准**

- 含两个数据帧及一个 `0x80` trailer 帧的 Binary 响应会独立显示三帧；只解析前两帧的 protobuf 字段。
- 同等内容以 Text 模式提交（含带 padding 的连续 base64 块）得到相同帧序列；非法 base64、保留标志和截断帧不会伪装为完整结果。
- trailer overview 只包含校验后的字段名和值长度；敏感值不会进入 DOM、raw hexdump/base64、日志、分析或错误详情。
- 超出 trailer 字节/行预算时显示部分状态，限制被计入共享 processing budget；不展示未完整解析的 header 行。
- 普通 gRPC、裸消息和 gzip 数据帧行为不回归；390 px、1018 px 和桌面视口均能区分数据帧与 trailer。

**验证状态**

- `parse_grpc_web_frames_with_budget`、分块 Text 解码及脱敏 trailer parser 已有合成单元测试。
- Playwright 覆盖 Binary/Text 帧一致性、raw 输出不含 trailer、非法 base64、中英文模式文案和目标视口；trailer 行预算通过限额测试验证。

**不在范围内**

- 浏览器跨域调用 gRPC-Web 服务、流式响应实时订阅、任意 HTTP 抓包导入。
- 对所有 trailer 字段解释业务语义或自动推断压缩算法。