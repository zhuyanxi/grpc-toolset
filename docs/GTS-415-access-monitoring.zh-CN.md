# GTS-415 · 访问监控（Parquet + DuckDB）

## 目标与边界

给站点增加访问监控：请求元数据临时写成 Parquet 分区文件，用进程内 DuckDB 做查询与聚合，
在 `/monitor` 页面展示概况、趋势、热门页面和异常访问。

**不引入额外数据库服务**：没有 PostgreSQL、没有独立 DuckDB 进程、没有 Redis。
DuckDB 以静态链接的内嵌库形式随二进制发布，数据就是本地磁盘上的 Parquet 文件。

**隐私边界**：只采集请求元数据。不写请求体、gRPC 载荷、Schema、JSON、Cookie 或任何 Header 值；
IP 只保留加盐 SHA-256 哈希的前 16 位，不落原始 IP。

---

## 一、需要改动的文件

| 文件 | 改动 |
| --- | --- |
| `Cargo.toml` | 新增 `arrow` / `parquet`（写 Parquet）、`duckdb`（静态链接 + parquet 扩展）、`sha2`（IP 哈希） |
| `src/access_log.rs` | **新增**：事件结构、Parquet schema、缓冲写入器、pathless 采集 Layer、分区保留清理、时间工具 |
| `src/access_analytics.rs` | **新增**：DuckDB 内存连接与六条聚合查询，输出 `Report` |
| `src/pages/monitor.rs` | **新增**：`/monitor` 页面与 `dashboard` shard（范围切换、刷新、四类可视化） |
| `src/components.rs` | 新增通用 `banner` 提示条组件 |
| `src/pages.rs` | 注册 `pub mod monitor` |
| `src/layout.rs` | 顶栏导航新增「访问监控 / Monitoring」 |
| `src/style.rs` | 新增趋势条形图、内联选择器、错误色等样式 |
| `src/main.rs` | 初始化日志写入器、挂进程级单例、启动定时落盘任务、注册采集 Layer |
| `.gitignore` | 忽略 `var/`（本地日志） |
| `docs/GTS-415-access-monitoring.zh-CN.md` | 本文档 |

为什么用 pathless `Layer` 而不是在页面里打点？因为 shard 重渲染、静态资源、RPC 端点都不经过
页面函数；只有包住全部请求的 Layer 才能一次覆盖。

---

## 二、采集字段

Parquet 共 11 列，写字段顺序即列顺序：

| 列 | 类型 | 说明 |
| --- | --- | --- |
| `ts_ms` | Int64 | UTC 毫秒时间戳 |
| `method` | Utf8 | HTTP 方法 |
| `path` | Utf8 | **归一化**后的路径（见下） |
| `route_kind` | Utf8 | `page` / `asset` / `shard` / `api` / `other` |
| `status` | Int32 | 响应状态码；handler 抛错记为 500 |
| `duration_ms` | Int64 | 从进入 Layer 到响应返回/出错的耗时 |
| `ip_hash` | Utf8 | `SHA256(salt + ":" + IP)` 前 16 位 hex；盐持久化在 `.salt` |
| `ua_family` | Utf8 | UA 归类：`chrome`/`edge`/`firefox`/`safari`/`bot`/`curl`/`script`/`other` |
| `referer_kind` | Utf8 | `none` / `internal` / `external` |
| `language` | Utf8 | `Accept-Language` 首选标签，缺失为 `unknown` |
| `is_error` | Boolean | `status >= 400`，便于过滤 |

另外由目录名隐式提供两个 Hive 分区列：`dt`（`YYYY-MM-DD`）、`hour`（`HH`），均为 UTC。

**路径归一化**：shard 的 UUID 路径折叠为 `/_topcoat/runtime/shards/{shard}`；
已注册页面保持原样；资源与 API 保留路径但去掉 query。这样「热门页面」不会被动态 ID 稀释。

---

## 三、Parquet 目录结构

```text
var/access-logs/
├── .salt                                   # IP 哈希盐，首次启动生成
└── dt=2026-12-10/
    └── hour=11/
        ├── part-20261210T110500-000001.parquet
        └── part-20261210T112000-000002.parquet
```

规则：

- 按 UTC 日期 / 小时做 Hive 分区，DuckDB 用 `hive_partitioning=true` 直接读；
- 缓冲区达到 **256 条** 或距上次落盘超过 **10 秒** 时写一个新分片；
- 写 `*.tmp` 后 `rename` 成 `*.parquet`，读侧永远看不到半截文件；
- 保留 **7 天**：每次落盘后按 `dt=` 目录名字典序比较，过期整目录删除；
- 目录相对进程工作目录，站点在哪台机器运行就落在哪台机器的磁盘上；
- `var/` 已加入 `.gitignore`，不会被提交。

---

## 四、DuckDB 查询逻辑

所有查询共享同一个源表达式：

```sql
read_parquet('var/access-logs/**/*.parquet', union_by_name=true, hive_partitioning=true)
WHERE ts_ms >= ?        -- 时间窗下界，由 1h / 24h / 7d 换算
```

`union_by_name` 让后续加列不会破坏旧分片。六个查询：

1. **概况**：`count(*)`、`count(DISTINCT ip_hash)`、`avg(duration_ms)`、
   `quantile_cont(duration_ms, 0.95)`、错误数与错误率、首末时间戳。
2. **趋势**：`(ts_ms / bucket) * bucket` 分桶计数与错误数；
   桶宽 1h→5min、24h→1h、7d→6h。Rust 侧补齐零桶，避免折线假斜率。
3. **热门页面**：`route_kind = 'page'` 分组，按请求数倒序取前 12，附带独立来源、均耗时、错误数。
4. **错误聚合**：`status >= 400` 按路径 + 状态码分组，取前 10。
5. **慢请求**：`duration_ms >= 1000` 按耗时倒序取前 10。
6. **高频来源**：按 `ip_hash` 分组，`HAVING count(*) >= 阈值`（1h→60、24h→300、7d→1200），
   取前 10。

每次查询开一个内存态 `Connection`，无状态、无并发写锁；查询期间写入侧仍在原子改名新分片。

---

## 五、页面展示内容

`/monitor` **不加入顶栏导航、首页入口或 sitemap**，只在手动输入路由时可见；
该页的 `robots` 也设为 `noindex,nofollow`。页面由三块构成：

- **查询范围**：1 小时 / 24 小时 / 7 天切换，手动刷新按钮；下方说明数据目录、时区和保留策略。
- **访问概况**：请求数、独立来源、平均耗时、P95、错误数、错误率、Parquet 分片数、待落盘条数，
  以及实际统计区间。
- **访问趋势**：按桶宽绘制的纯 CSS 柱状图，峰值用紫色、含错误的桶用红色；hover 显示时间与数值。
- **热门页面**：路径 / 请求数 / 来源数 / 均耗时 / 错误数表格。
- **异常访问**：三组表格——错误按路径聚合、慢请求（≥1 秒）、高频来源（哈希 IP）。

中英文文案随站点 `?lang=zh|en` 切换；无数据时显示明确的空状态，不展示 0 值图表误导判断。

---

## 六、已知限制

- 停止进程时，缓冲区里不足 256 条且尚未到 10 秒的记录可能未落盘；定时任务是补偿，不是事务日志。
- 高频来源按「整个所选窗口」计数，不是滚动 60 秒窗口；阈值已按窗口长度缩放以降低误报。
- 不解析 User-Agent 完整信息，只做粗分类；不做 GeoIP。
- DuckDB 静态链接会显著增加二进制体积和首次构建时间；换来的是零外部依赖。
- 原始 IP 不落盘，但 `ip_hash` 是**假名化**而非匿名化：盐 `.salt` 与 Parquet 数据在同一目录，持有两者后 IPv4 只有 2^32 种可能，可枚举复原。`.salt` 必须与数据一起按敏感数据保护，不要把 `ip_hash` 当作不可逆的匿名化承诺。
