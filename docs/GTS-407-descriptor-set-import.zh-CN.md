# GTS-407：导入已编译的 FileDescriptorSet

| 字段 | 内容 |
| --- | --- |
| Issue type | Story |
| Status | approved |
| Epic | 证据驱动的产品扩展（[现有 backlog](internal/JIRA_STORIES.zh-CN.md)） |
| Priority | P2 候选；扩展排序：高（4/6） |
| 建议工作量 | 8 SP，排期前校准 |
| Labels | `protobuf`, `descriptor`, `schema`, `security` |
| 依赖 | GTS-103 资源预算；GTS-301 浏览器回归；扩展需求证据 |

**用户故事**

作为只有 protoc 或 Buf 编译产物、没有可粘贴 `.proto` 源码的开发者，我希望导入 FileDescriptorSet 并选择其中的消息，以便继续使用现有的 protobuf/JSON 编解码。

**当前实现**

- [schema.rs](../src/pb/schema.rs) 使用 `DescriptorPool::from_file_descriptor_set` 从提交的 FileDescriptorSet 构造反射池，并复用现有消息列表和动态编解码。
- `/schema` 提供 `.proto` 工作区 / FileDescriptorSet 两种显式模式；文件在浏览器本地转为 Base64 草稿，只有点击 Apply 后才发送到服务端处理。
- FileDescriptorSet 必须自包含依赖；不从磁盘、网络或 Buf Registry 获取文件，服务端不保存 descriptor 文件或历史。
- 输入字节、descriptor 文件数、反射工作量和消息列表受现有资源预算限制；损坏、空集合、缺依赖和冲突定义使用不回显 descriptor 内容的错误。

**建议 Sub-tasks**

1. 用 protoc/Buf 生成合成单文件和带 imports 的 descriptor set，确认互操作格式、消息命名与错误分类。
2. 增加文件输入/模式选择与受限的二进制解析路径，将已编译描述符转换为现有反射池及消息列表。
3. 为缺失依赖、损坏数据、空集合、重复文件和超限结果提供中英文提示；更新数据处理说明的上传表述。
4. 添加双向编解码回归、异常输入及刷新后不保留文件的浏览器测试，核验不记录正文。

**验收标准**

- 导入含嵌套消息、枚举和依赖文件的合成 FileDescriptorSet，可选择目标消息并完成 bytes -> JSON 与 JSON -> bytes；原有 `.proto` 流程保持可用。
- 文件缺失依赖、无法解析、无可用消息、超过输入或反射池预算时给出可行动的错误，不出现进程崩溃或伪装的部分 Schema。
- 页面清楚说明文件会在提交后发送到服务端；刷新后不保留文件，服务端不创建可检索的描述符仓库。
- 中英文结果及 390 px、1018 px、桌面视口可访问；错误、日志和测试报告不泄露描述符正文。

**不在范围内**

- 自动从用户仓库、Buf Registry 或远程 URL 获取依赖。
- 编辑或反编译 descriptor set 为可还原的 `.proto` 源码；多文件源码工作区由 GTS-404 负责。