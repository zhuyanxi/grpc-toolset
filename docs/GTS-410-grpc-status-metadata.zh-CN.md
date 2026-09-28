# GTS-410：检查 gRPC 状态、Headers 与 Trailers

| 字段 | 内容 |
| --- | --- |
| Issue type | Story |
| Status | TODO，待需求证据 |
| Epic | 证据驱动的产品扩展（[现有 backlog](JIRA_STORIES.zh-CN.md)） |
| Priority | P2 候选；扩展排序：中（1/3） |
| 建议工作量 | 5 SP，排期前校准 |
| Labels | `grpc`, `metadata`, `status`, `privacy` |
| 依赖 | GTS-101 数据处理说明；GTS-103 资源预算；GTS-301 浏览器回归；扩展需求证据 |

**用户故事**

作为排查调用失败的开发者，我希望粘贴脱敏后的 gRPC headers/trailers 并查看 `grpc-status`、`grpc-message` 与 metadata，以便在解析消息之外找到调用失败的线索。

**当前基线与交付范围**

- 新增独立的粘贴检查视图，接受清晰分隔的 headers/trailers 文本或受控的 `grpcurl` 风格输出片段；首版不抓取服务端日志，也不发起 RPC。
- 区分 HTTP 状态和 gRPC 的 trailer `grpc-status`；展示已知状态码名称、非零状态及缺失状态，不能把缺失值直接当作成功。
- 有界解析大小写不敏感的字段名、`grpc-message` 百分号编码和 `-bin` metadata 的 base64 字节；未知码及非法编码以原样状态/错误类别提示，不臆造含义。
- 默认遮蔽授权、Cookie 及其他敏感 metadata 值；若允许用户显式查看具体字段，也不把内容写入日志、URL、错误或分析事件。

**建议 Sub-tasks**

1. 定义输入片段格式、header/trailer 分隔和状态码映射；准备成功、非零、未知和缺失状态的合成样例。
2. 实现大小、行数、字段数、二进制解码长度受控的 metadata 解析与敏感键遮蔽规则。
3. 设计中英文状态表与来源提示，说明 `grpc-status` 和 HTTP 状态属于不同层次，链接现有数据处理说明。
4. 对畸形百分号/base64、重复状态字段、截断、敏感值和三档视口进行单元与浏览器验证。

**验收标准**

- 给定含 `grpc-status: 14` 和编码后的 `grpc-message` 的合成 trailer，显示对应状态、解码结果与来源；缺失或未知状态明确标为未知，而不是“成功”。
- 给定 headers 和 trailers，来源/重复字段清晰可见；非法编码不会导致崩溃，也不会被当作有效的结构化元数据。
- `authorization`、`cookie` 和敏感 `-bin` 字段默认不可见；用户操作后仍不会被写入日志、URL、指标或浏览器持久化存储。
- 超出文本、行数或解码预算时显示受限状态与已处理范围，不展示伪装成完整的结果。
- 中英文和 390 px、1018 px、桌面视口均可阅读状态来源与错误，不影响原有 wire/schema 页面。

**不在范围内**

- 向服务端发起真实 RPC、处理认证凭据、通用日志文件导入。
- gRPC-Web trailer 帧解析（见 GTS-406；本 Story 可复用其解析后的字段）。