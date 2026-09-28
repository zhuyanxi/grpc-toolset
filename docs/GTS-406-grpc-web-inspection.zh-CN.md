# GTS-406：检查 gRPC-Web 二进制与文本响应体

| 字段 | 内容 |
| --- | --- |
| Issue type | Story |
| Status | TODO，待需求证据 |
| Epic | 证据驱动的产品扩展（[现有 backlog](JIRA_STORIES.zh-CN.md)） |
| Priority | P2 候选；扩展排序：高（2/6） |
| 建议工作量 | 8 SP，排期前校准 |
| Labels | `grpc-web`, `wire`, `i18n`, `security` |
| 依赖 | GTS-103 资源预算；GTS-301 浏览器回归；扩展需求证据；GTS-401 仅在解压压缩消息时需要 |

**用户故事**

作为拿到 gRPC-Web 响应体的开发者，我希望区分消息帧与 trailer 帧，并查看文本模式中实际承载的字节，以便定位编码或响应尾部问题。

**当前基线与交付范围**

- 当前 [frame.rs](../src/pb/frame.rs) 只按普通 gRPC 消息帧处理 0/1 标志；不能把 gRPC-Web 的 trailer 标志 `0x80` 当成损坏的普通消息。
- `/wire` 提供明确的 gRPC-Web Binary / Text 输入模式；首版处理用户粘贴的完整响应体，不抓取 URL、不向目标服务发请求。
- 对 Text 模式先按 gRPC-Web 文本流规则有界解码 base64（含分块时的填充边界），再按 5 字节帧头区分数据帧与 trailer 帧；保留原始偏移、帧长度和类型。
- 对 trailer 仅展示有界、安全的头字段概览；`grpc-status` 等字段的语义解释由 GTS-410 负责。压缩消息只有在 GTS-401 的算法选择满足时才展开，否则仍标为未解压。

**建议 Sub-tasks**

1. 收集 Binary、Text、分块填充、多消息和 trailer 的合成规范样例，定义与现有裸 protobuf / 标准 gRPC 模式隔离的选择规则。
2. 实现有界的 Text 解码及 gRPC-Web 帧分类；限制帧数、trailer 字节/行数与总展示规模，拒绝非法标志和截断帧。
3. 在 `/wire` 以中英文分别展示数据帧、压缩状态和 trailer 概览；保留现有字段路径与字节偏移的准确性。
4. 增加正常、分块 base64、非法 base64、伪造长度、超限 trailer 和模式切换的单元与浏览器测试。

**验收标准**

- 给定含两个数据帧及一个 `0x80` trailer 帧的合成 Binary 响应，只解析数据帧的 protobuf 字段，并独立显示 trailer 类型、长度与有界内容。
- 同等内容以 Text 模式提交（包括带填充的分块输入）得到相同帧序列；错误模式、非法 base64、保留标志位和截断内容有清晰错误，不伪造完整结果。
- 对压缩数据帧，未配置可用算法时不尝试 protobuf 解析；单次输入和所有解码中间结果受现有预算约束。
- trailer 中的敏感 metadata 值不进入日志、分析或错误信息；超限时提示部分结果而非直接展示无界文本。
- 普通 gRPC 和裸消息模式保持原有行为；390 px、1018 px、桌面视口下可区分消息与 trailer。

**不在范围内**

- 浏览器跨域调用 gRPC-Web 服务、流式响应实时订阅、任意 HTTP 抓包导入。
- 对所有 trailer 字段解释业务语义或自动推断压缩算法。