# GTS-409：比较两版 Schema 的兼容性风险

| 字段 | 内容 |
| --- | --- |
| Issue type | Story |
| Status | approved |
| Epic | 证据驱动的产品扩展（[现有 backlog](internal/JIRA_STORIES.zh-CN.md)） |
| Priority | P2 候选；扩展排序：高（6/6） |
| 建议工作量 | 8 SP，排期前校准 |
| Labels | `schema`, `compatibility`, `diff`, `i18n` |
| 依赖 | GTS-103 资源预算；GTS-301 浏览器回归；扩展需求证据；GTS-404 仅在比较多文件源码时需要 |

**用户故事**

作为准备升级 `.proto` 的开发者，我希望看到两版消息定义中可能破坏 wire 或 JSON 使用方的变更，以便在部署前核查字段号和类型的风险。

**当前实现**

- `/schema` 提供旧版/新版两个独立源码草稿；点击 Compare 后提交至同一个有界 descriptor 比较器，不依赖当前已应用 Schema。
- 按源文件中的消息全名、字段号及 enum number 匹配；报告新增/删除/复用、wire kind、protobuf kind、cardinality、map、oneof、presence、packed、源码名/JSON 名变化及枚举 number 变更。
- 风险分为 potential wire risk、JSON/source-level change 和 manual review；结果给出旧/新定义与规则原因，并明确不构成跨语言或双向兼容保证。
- 两份输入先检查合并源码预算，再使用同一 `ResourceBudget` 编译和产生结果；编译失败或任一预算命中时不生成“未检测到变更”。不拉取 Git、Registry 或线上 Schema。

**建议 Sub-tasks**

1. 使用既有 `prost-reflect` descriptor 元数据完成有界消息、字段与枚举索引。
2. 实现 wire kind、field kind、cardinality、map、oneof、presence、packed、JSON 名与 enum number 规则。
3. 接入双语比较面板、accessible 可折叠 finding 和错误时 fail-closed 状态。
4. 用合成 Schema 覆盖相同定义、字段号复用、rename、类型/cardinality/map/oneof/presence 与枚举变化，并验证窄屏布局。

**验收标准**

- 同一份可编译 Schema 得到“未检测到变更”；wire kind 改变、字段号复用、enum number 复用及重编号产生可追溯规则项。
- 同号 rename 明确显示 JSON 名风险且不单独宣称 wire 不兼容；新增/删除只作规则提示，不直接判安全或失败。
- 任一版本编译失败或资源预算命中均无兼容性结论，显示安全双语错误/限制说明。
- 源码草稿仅在 Compare 提交后发送，不进入 URL 或持久化；E2E 覆盖结果和 390/1018/1440 px 无横向溢出。

**不在范围内**

- 提供绝对兼容保证、分析所有语言运行时/业务语义、发布到 Schema Registry。
- 对具体二进制 payload 做差异比较（见 GTS-408）。