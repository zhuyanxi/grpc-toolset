# GTS-411：提供浏览器本地的无 Schema 解析模式

| 字段 | 内容 |
| --- | --- |
| Issue type | Story |
| Status | approved |
| Epic | 证据驱动的产品扩展（[现有 backlog](internal/JIRA_STORIES.zh-CN.md)） |
| Priority | P2 候选；扩展排序：中（3/3） |
| 建议工作量 | 13 SP，完成技术验证后校准 |
| Labels | `privacy`, `wire`, `browser`, `performance` |
| 依赖 | GTS-101 数据处理说明；GTS-103 资源预算；GTS-301 浏览器回归；技术可行性验证与扩展需求证据 |

**用户故事**

作为无法向公共服务提交生产载荷的开发者，我希望显式选择本地解析模式，在浏览器中检查脱敏的 protobuf 消息，以便不把当前输入发往服务端。

**当前实现**

- `/wire` 显式提供 Server/Local 选择。Server 保留 Topcoat 流程；Local 使用独立纯 DOM 表单和 Web Worker，WASM 直接复用 `src/pb/{codec,frame,wire,limits}.rs`，没有第二套 wire parser。
- 隔离 PoC 使用同一 parser 源码编译到 `wasm32-unknown-unknown`，Node WebAssembly runtime 已验证 FFI 调用；release WASM 模块实测约 `188 KiB`（未压缩）。
- Local 首版支持裸消息和 identity/未压缩的普通 gRPC 帧；gzip、gRPC-Web、WASM target 未安装或 Worker 初始化失败时明确显示不可用/错误，绝不静默提交到服务端。
- Local 输入、选项、解析错误、字段值和派生输出仅留在浏览器；只有 WASM 静态代码 GET，不发 Topcoat runtime POST，不写 URL、localStorage 或 sessionStorage。页面与 WASM 仍需联网，不宣称离线可用。
- 复用解析器限额：输入字符、payload 字节、字段/结果行、深度、渲染字符和工作量；Worker 750 ms 后可被终止，编辑输入时取消旧任务。未安装 `wasm32-unknown-unknown` 的构建仍可运行 Server 模式，但会禁用 Local 选项。

**建议 Sub-tasks**

1. 完成隔离 WASM PoC：共享解析源码在 Node WebAssembly runtime 编译运行，并保留同一 flatten 结果结构。
2. 接入 Server/Local 明确选择、可选构建 target、嵌入 wasm 静态路由、独立 local 表单与结果视图。
3. 实现 worker 超时/取消、不可用状态、显式 server 提交与双语隐私说明。
4. 用 Playwright 拦截 Topcoat runtime POST 和存储，验证本地解析不外发并与服务端模式结果一致。

**验收标准**

- 显式选择本地模式后，提交 raw/identity gRPC 合成载荷可获得与服务端相同 parser 的字段解释；解析请求不产生 Topcoat runtime POST，URL 与浏览器存储均无载荷或派生值。
- 不支持的浏览器、初始化失败或达到资源上限时显示清晰的中英文提示，不自动改用服务端解析；用户必须显式切回服务端模式才能发送输入。
- 多次解析、清空、切换语言/模式及刷新后，浏览器持久化存储、日志与分析事件均没有测试载荷；处理大输入后页面仍可操作。
- Schema 工作区仍明确标为服务端处理，不能让用户误以为全站已完全本地化；本地模式不承诺离线运行。
- 390 px、1018 px 和桌面视口下均可辨识当前模式与隐私提示，键盘及辅助技术可操作。

**不在范围内**

- Schema 编解码的浏览器本地实现、服务端数据迁移或离线 PWA。
- 默认保存历史、将“本地”模式用于 gRPC 服务调用或 PCAP 文件处理。