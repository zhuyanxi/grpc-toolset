//! 访问监控页：概况、趋势、热门页面与异常访问。
//!
//! 数据源只有本地 Parquet 文件；聚合由进程内 DuckDB 完成，不连任何服务。

use topcoat::{
    Result,
    context::Cx,
    router::page,
    runtime::{Event, shard, signal},
    view::{View, view},
};

use crate::{
    access_analytics::{self, Report, TrendPoint},
    access_log::{self, LOG_DIR, RETENTION_DAYS},
    components::banner,
    i18n::{Language, language_from_request},
};

const RANGES: [(&str, &str, &str); 3] = [
    ("1h", "近 1 小时", "Last hour"),
    ("24h", "近 24 小时", "Last 24 hours"),
    ("7d", "近 7 天", "Last 7 days"),
];

#[page("/monitor")]
async fn monitor_page(cx: &Cx) -> Result<impl View> {
    let language = language_from_request(cx);
    let language_code = signal(cx, || language.code().to_owned());
    let range = signal(cx, || "1h".to_owned());
    let refresh = signal(cx, || 0.0);

    Ok(view! {
        <div class="page-head">
            <h1 class="page-title">
                (language.text("访问监控", "Access monitoring"))
            </h1>
            <p class="page-sub">
                (language.text(
                    "站点将访问元数据临时写成 Parquet 分区文件，再由本地 DuckDB 聚合。仅统计方法与路径等元数据，不保存载荷、原始 IP 或 Header 值。",
                    "The site writes request metadata into temporary Parquet partitions and aggregates them with local DuckDB. Only metadata is stored: no payloads, raw IPs, or header values."
                ))
            </p>
        </div>

        <section class="panel">
            <div class="panel-head">
                <h2 class="panel-title">(language.text("查询范围", "Query range"))</h2>
                <span class="panel-tag">"duckdb"</span>
                <div class="panel-actions">
                    <select
                        class="select select-inline"
                        aria-label=(language.text("时间范围", "Time range"))
                        :value=$(range.get())
                        @change=$(|e: Event| range.set(e.target.value))
                    >
                        for (key, zh, en) in RANGES {
                            <option value=(key)>(language.text(zh, en))</option>
                        }
                    </select>
                    <button
                        class="btn btn-sm"
                        @click=$(|_e| refresh.set(refresh.get() + 1.0))
                    >
                        (language.text("刷新", "Refresh"))
                    </button>
                </div>
            </div>
            <div class="panel-body">
                <div class="banner banner-info">
                    (language.text(
                        "数据目录：var/access-logs/dt=YYYY-MM-DD/hour=HH/part-*.parquet；按 UTC 分区，页面时间按 UTC+8 显示。保留 7 天，无需任何数据库服务。",
                        "Data: var/access-logs/dt=YYYY-MM-DD/hour=HH/part-*.parquet. UTC partitions, UTC+8 labels, 7-day retention, no database service."
                    ))
                </div>
            </div>
        </section>

        <div class="sect">
            dashboard(
                language: $(language_code.get()),
                range: $(range.get()),
                refresh: $(refresh.get()),
            )
        </div>
    })
}

#[shard]
async fn dashboard(language: String, range: String, refresh: f64) -> Result<impl View> {
    let _ = refresh;
    let language = Language::from_code(&language);

    // 用单一 view! 表达成功 / 失败两种状态，避免 impl View 类型分叉。
    let (failed, error, report) = match access_log::global_log() {
        None => (
            true,
            language
                .text(
                    "访问日志写入器未初始化。",
                    "The access log writer is not initialized.",
                )
                .to_owned(),
            access_analytics::Report::default(),
        ),
        Some(log) => match access_analytics::load(log.dir(), &range, log.pending()) {
            Ok(report) => (false, String::new(), report),
            Err(err) => (true, err, access_analytics::Report::default()),
        },
    };

    let failure_title = language.text("监控查询失败", "Monitoring query failed");
    let trend = fill_trend(&report);
    let peak = trend
        .iter()
        .map(|point| point.count)
        .max()
        .unwrap_or(1)
        .max(1);
    let range_label = RANGES
        .iter()
        .find(|(key, _, _)| *key == report.range_key)
        .map(|(_, zh, en)| language.text(zh, en))
        .unwrap_or("");

    Ok(view! {
        if failed {
            banner(tone: "err", title: failure_title, body: error)
        }

        if !failed {
        <div class="stack">
            <section class="panel">
                <div class="panel-head">
                    <h2 class="panel-title">(language.text("访问概况", "Overview"))</h2>
                    <span class="panel-tag">(range_label)</span>
                </div>
                <div class="panel-body">
                    if !report.available {
                        <div class="empty">
                            (language.text(
                                "还没有落盘的访问记录。缓冲区每 10 秒或每 256 条写一次 Parquet，稍后再刷新。",
                                "No flushed records yet. Parquet is written every 10 seconds or 256 events; refresh shortly."
                            ))
                        </div>
                    }
                    if report.available {
                        <dl class="kv">
                            <div><dt>(language.text("请求数", "Requests"))</dt><dd>(report.overview.requests)</dd></div>
                            <div><dt>(language.text("独立来源", "Unique visitors"))</dt><dd>(report.overview.visitors)</dd></div>
                            <div><dt>(language.text("平均耗时", "Avg latency"))</dt><dd>(format!("{} ms", report.overview.avg_ms))</dd></div>
                            <div><dt>"P95"</dt><dd>(format!("{} ms", report.overview.p95_ms))</dd></div>
                            <div><dt>(language.text("错误数", "Errors"))</dt><dd>(report.overview.errors)</dd></div>
                            <div><dt>(language.text("错误率", "Error rate"))</dt><dd>(format!("{:.2}%", report.overview.error_rate))</dd></div>
                            <div><dt>(language.text("Parquet 分片", "Parquet files"))</dt><dd>(report.file_count)</dd></div>
                            <div><dt>(language.text("待落盘", "Buffered"))</dt><dd>(report.pending)</dd></div>
                        </dl>
                        <p class="hint">
                            (language.text("统计区间：", "Window: "))
                            (access_log::display_ts(report.overview.first_ts))
                            " → "
                            (access_log::display_ts(report.overview.last_ts))
                            " · "
                            (language.text("保留天数：", "Retention: "))
                            (RETENTION_DAYS)
                            " " (language.text("天", "days"))
                            " · " (LOG_DIR)
                        </p>
                    }
                </div>
            </section>

            <section class="panel">
                <div class="panel-head">
                    <h2 class="panel-title">(language.text("访问趋势", "Traffic trend"))</h2>
                    <span class="panel-tag">(format!("{} min/bar", report.bucket / 60_000))</span>
                </div>
                <div class="panel-body">
                    if trend.is_empty() {
                        <div class="empty">(language.text("该区间没有数据", "No data in this range"))</div>
                    }
                    if !trend.is_empty() {
                        <div class="trend-chart">
                            for point in trend {
                                <div class="trend-col" title=(format!("{} · {} req · {} err", access_log::display_ts(point.bucket), point.count, point.errors))>
                                    <div class=(bar_class(&point, peak)) style=(format!("height:{}px", bar_height(point.count, peak)))></div>
                                    <span class="trend-label">(short_label(point.bucket, report.bucket))</span>
                                </div>
                            }
                        </div>
                    }
                </div>
            </section>

            <div class="split">
                <section class="panel">
                    <div class="panel-head">
                        <h2 class="panel-title">(language.text("热门页面", "Top pages"))</h2>
                        <span class="panel-tag">"route_kind = page"</span>
                    </div>
                    <div class="panel-body">
                        if report.top_pages.is_empty() {
                            <div class="empty">(language.text("该区间没有页面访问", "No page views in this range"))</div>
                        }
                        if !report.top_pages.is_empty() {
                            <div class="table-wrap">
                                <table class="ftable">
                                    <thead><tr>
                                        <th>(language.text("路径", "Path"))</th>
                                        <th>(language.text("请求", "Requests"))</th>
                                        <th>(language.text("来源", "Visitors"))</th>
                                        <th>(language.text("均耗时", "Avg"))</th>
                                        <th>(language.text("错误", "Errors"))</th>
                                    </tr></thead>
                                    <tbody>
                                        for page in report.top_pages {
                                            <tr>
                                                <td class="path">(page.path)</td>
                                                <td class="num">(page.count)</td>
                                                <td class="val">(page.visitors)</td>
                                                <td class="wire">(format!("{} ms", page.avg_ms))</td>
                                                <td class=(error_class(page.errors))>(page.errors)</td>
                                            </tr>
                                        }
                                    </tbody>
                                </table>
                            </div>
                        }
                    </div>
                </section>

                <section class="panel">
                    <div class="panel-head">
                        <h2 class="panel-title">(language.text("异常访问", "Anomalies"))</h2>
                        <span class="panel-tag">"4xx / 5xx / slow / burst"</span>
                    </div>
                    <div class="panel-body">
                        <p class="sect-label">
                            (language.text("错误按路径聚合", "Errors by path"))
                        </p>
                        if report.errors.is_empty() {
                            <div class="empty">(language.text("该区间没有错误响应", "No error responses in this range"))</div>
                        }
                        if !report.errors.is_empty() {
                            <div class="table-wrap">
                                <table class="ftable">
                                    <thead><tr>
                                        <th>(language.text("路径", "Path"))</th>
                                        <th>"HTTP"</th>
                                        <th>(language.text("次数", "Count"))</th>
                                        <th>(language.text("来源", "Visitors"))</th>
                                    </tr></thead>
                                    <tbody>
                                        for row in report.errors {
                                            <tr>
                                                <td class="path">(row.path)</td>
                                                <td class="num">(row.status)</td>
                                                <td class="val">(row.count)</td>
                                                <td class="val">(row.visitors)</td>
                                            </tr>
                                        }
                                    </tbody>
                                </table>
                            </div>
                        }

                        <p class="sect-label sect-gap">
                            (language.text("慢请求（≥ 1 秒）", "Slow requests (≥ 1s)"))
                        </p>
                        if report.slow.is_empty() {
                            <div class="empty">(language.text("没有慢请求", "No slow requests"))</div>
                        }
                        if !report.slow.is_empty() {
                            <div class="table-wrap">
                                <table class="ftable">
                                    <thead><tr>
                                        <th>(language.text("路径", "Path"))</th>
                                        <th>"HTTP"</th>
                                        <th>(language.text("耗时", "Latency"))</th>
                                        <th>(language.text("时间", "Time"))</th>
                                        <th>"IP"</th>
                                    </tr></thead>
                                    <tbody>
                                        for row in report.slow {
                                            <tr>
                                                <td class="path">(row.path)</td>
                                                <td class="num">(row.status)</td>
                                                <td class="badge badge-warn">(format!("{} ms", row.duration_ms))</td>
                                                <td class="raw">(access_log::display_ts(row.ts_ms))</td>
                                                <td class="raw">(row.ip_hash)</td>
                                            </tr>
                                        }
                                    </tbody>
                                </table>
                            </div>
                        }

                        <p class="sect-label sect-gap">
                            (language.text("高频来源（哈希 IP）", "High-frequency sources (hashed IP)"))
                        </p>
                        if report.bursts.is_empty() {
                            <div class="empty">(language.text("没有超过阈值的来源", "No source exceeded the threshold"))</div>
                        }
                        if !report.bursts.is_empty() {
                            <div class="table-wrap">
                                <table class="ftable">
                                    <thead><tr>
                                        <th>"IP"</th>
                                        <th>(language.text("请求", "Requests"))</th>
                                        <th>(language.text("路径数", "Paths"))</th>
                                        <th>(language.text("最近", "Last seen"))</th>
                                    </tr></thead>
                                    <tbody>
                                        for row in report.bursts {
                                            <tr>
                                                <td class="raw">(row.ip_hash)</td>
                                                <td class="num">(row.count)</td>
                                                <td class="val">(row.paths)</td>
                                                <td class="raw">(access_log::display_ts(row.last_ts))</td>
                                            </tr>
                                        }
                                    </tbody>
                                </table>
                            </div>
                        }
                    </div>
                </section>
            </div>
        </div>
        }
    })
}

/// DuckDB 只返回有数据的桶；这里补齐零值桶，避免趋势图出现假斜率。
fn fill_trend(report: &Report) -> Vec<TrendPoint> {
    if !report.available {
        return Vec::new();
    }

    let bucket = report.bucket.max(1);
    let first = report.since.div_euclid(bucket);
    let last = access_log::now_ms().div_euclid(bucket);
    let mut by_bucket: std::collections::BTreeMap<i64, TrendPoint> = report
        .trend
        .iter()
        .map(|point| (point.bucket, point.clone()))
        .collect();

    let mut out = Vec::new();
    let mut current = first;
    while current <= last && out.len() < 96 {
        let value = by_bucket.remove(&current).unwrap_or(TrendPoint {
            bucket: current * bucket,
            count: 0,
            errors: 0,
        });
        out.push(value);
        current += 1;
    }
    out
}

fn bar_height(count: i64, peak: i64) -> i64 {
    if count == 0 {
        return 2;
    }
    (8 + 112 * count / peak.max(1)).clamp(8, 120)
}

fn bar_class(point: &TrendPoint, peak: i64) -> &'static str {
    if point.errors > 0 && point.count * 2 >= peak {
        "trend-bar trend-bar-error"
    } else if point.count * 4 >= peak {
        "trend-bar trend-bar-peak"
    } else {
        "trend-bar"
    }
}

fn short_label(bucket_ms: i64, bucket: i64) -> String {
    let text = access_log::display_ts(bucket_ms);
    if bucket >= 3_600_000 {
        text.get(11..16).unwrap_or(&text).to_owned()
    } else {
        text.get(14..16).unwrap_or(&text).to_owned()
    }
}

fn error_class(errors: i64) -> &'static str {
    if errors > 0 { "num err-text" } else { "wire" }
}
