//! 访问日志聚合：DuckDB 直接读本地 Parquet 分区目录，不依赖任何数据库服务。
//!
//! 每次查询都在进程内开一个内存态 DuckDB 连接；数据文件是只读的，
//! 写入侧用「先写 .tmp 再 rename」保证读侧不会看到半个文件。

use std::{fs, path::Path};

use duckdb::{Connection, params};

use crate::access_log::now_ms;

/// 时间范围键（与页面下拉框的 value 对应）。
pub fn range_ms(key: &str) -> i64 {
    match key {
        "24h" => 24 * 3_600_000,
        "7d" => 7 * 24 * 3_600_000,
        _ => 3_600_000,
    }
}

/// 趋势图分桶宽度：1 小时窗口用 5 分钟，24 小时用 1 小时，7 天用 6 小时。
pub fn bucket_ms(key: &str) -> i64 {
    match key {
        "24h" => 3_600_000,
        "7d" => 6 * 3_600_000,
        _ => 5 * 60_000,
    }
}

/// 高频来源阈值：按窗口长度缩放，避免范围越大越容易误报。
pub fn burst_threshold(key: &str) -> i64 {
    match key {
        "24h" => 300,
        "7d" => 1200,
        _ => 60,
    }
}

#[derive(Debug, Clone, Default)]
pub struct Overview {
    pub requests: i64,
    pub visitors: i64,
    pub avg_ms: i64,
    pub p95_ms: i64,
    pub errors: i64,
    pub error_rate: f64,
    pub first_ts: i64,
    pub last_ts: i64,
}

#[derive(Debug, Clone)]
pub struct TrendPoint {
    pub bucket: i64,
    pub count: i64,
    pub errors: i64,
}

#[derive(Debug, Clone)]
pub struct TopPage {
    pub path: String,
    pub count: i64,
    pub visitors: i64,
    pub avg_ms: i64,
    pub errors: i64,
}

#[derive(Debug, Clone)]
pub struct ErrorRow {
    pub path: String,
    pub status: i32,
    pub count: i64,
    pub visitors: i64,
}

#[derive(Debug, Clone)]
pub struct SlowRow {
    pub path: String,
    pub status: i32,
    pub duration_ms: i64,
    pub ts_ms: i64,
    pub ip_hash: String,
}

#[derive(Debug, Clone)]
pub struct BurstRow {
    pub ip_hash: String,
    pub count: i64,
    pub paths: i64,
    pub last_ts: i64,
}

#[derive(Debug, Clone, Default)]
pub struct Report {
    pub available: bool,
    pub file_count: usize,
    pub pending: usize,
    pub range_key: String,
    pub bucket: i64,
    pub since: i64,
    pub overview: Overview,
    pub trend: Vec<TrendPoint>,
    pub top_pages: Vec<TopPage>,
    pub errors: Vec<ErrorRow>,
    pub slow: Vec<SlowRow>,
    pub bursts: Vec<BurstRow>,
}

/// 汇总一次查询结果。
///
/// # Errors
/// DuckDB 打不开、SQL 执行失败或结果列无法解析时返回错误说明。
pub fn load(dir: &Path, range_key: &str, pending: usize) -> Result<Report, String> {
    let range = range_ms(range_key);
    let bucket = bucket_ms(range_key);
    let since = now_ms().saturating_sub(range);
    let file_count = count_parquet(dir);
    let mut report = Report {
        available: file_count > 0,
        file_count,
        pending,
        range_key: range_key.to_owned(),
        bucket,
        since,
        overview: Overview::default(),
        trend: Vec::new(),
        top_pages: Vec::new(),
        errors: Vec::new(),
        slow: Vec::new(),
        bursts: Vec::new(),
    };

    if file_count == 0 {
        return Ok(report);
    }

    let conn = Connection::open_in_memory().map_err(|e| e.to_string())?;
    let glob = parquet_glob(dir);

    report.overview = overview(&conn, &glob, since)?;
    report.trend = trend(&conn, &glob, since, bucket)?;
    report.top_pages = top_pages(&conn, &glob, since)?;
    report.errors = errors(&conn, &glob, since)?;
    report.slow = slow(&conn, &glob, since)?;
    report.bursts = bursts(&conn, &glob, since, burst_threshold(range_key))?;

    Ok(report)
}

fn parquet_glob(dir: &Path) -> String {
    dir.join("**")
        .join("*.parquet")
        .to_string_lossy()
        .into_owned()
}

fn count_parquet(dir: &Path) -> usize {
    fn walk(dir: &Path, total: &mut usize) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, total);
            } else if path.extension().and_then(|ext| ext.to_str()) == Some("parquet") {
                *total += 1;
            }
        }
    }

    let mut total = 0;
    walk(dir, &mut total);
    total
}

const SOURCE: &str = "read_parquet(?, union_by_name=true, hive_partitioning=true)";

fn overview(conn: &Connection, glob: &str, since: i64) -> Result<Overview, String> {
    let sql = format!(
        "SELECT \
            count(*)::BIGINT, \
            count(DISTINCT ip_hash)::BIGINT, \
            COALESCE(avg(duration_ms)::BIGINT, 0), \
            COALESCE(quantile_cont(duration_ms, 0.95)::BIGINT, 0), \
            count(*) FILTER (WHERE status >= 400)::BIGINT, \
            COALESCE(round(100.0 * count(*) FILTER (WHERE status >= 400) / NULLIF(count(*), 0), 2), 0.0), \
            COALESCE(min(ts_ms), 0), \
            COALESCE(max(ts_ms), 0) \
         FROM {SOURCE} WHERE ts_ms >= ?"
    );

    conn.query_row(&sql, params![glob, since], |row| {
        Ok(Overview {
            requests: row.get(0)?,
            visitors: row.get(1)?,
            avg_ms: row.get(2)?,
            p95_ms: row.get(3)?,
            errors: row.get(4)?,
            error_rate: row.get(5)?,
            first_ts: row.get(6)?,
            last_ts: row.get(7)?,
        })
    })
    .map_err(|e| e.to_string())
}

fn trend(
    conn: &Connection,
    glob: &str,
    since: i64,
    bucket: i64,
) -> Result<Vec<TrendPoint>, String> {
    let sql = format!(
        "SELECT (ts_ms / ?) * ? AS bucket, \
                count(*)::BIGINT AS n, \
                count(*) FILTER (WHERE status >= 400)::BIGINT AS err \
         FROM {SOURCE} \
         WHERE ts_ms >= ? \
         GROUP BY 1 ORDER BY 1"
    );

    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![bucket, bucket, glob, since], |row| {
            Ok(TrendPoint {
                bucket: row.get(0)?,
                count: row.get(1)?,
                errors: row.get(2)?,
            })
        })
        .map_err(|e| e.to_string())?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

fn top_pages(conn: &Connection, glob: &str, since: i64) -> Result<Vec<TopPage>, String> {
    let sql = format!(
        "SELECT path, count(*)::BIGINT AS n, count(DISTINCT ip_hash)::BIGINT AS v, \
                COALESCE(avg(duration_ms)::BIGINT, 0), \
                count(*) FILTER (WHERE status >= 400)::BIGINT AS err \
         FROM {SOURCE} \
         WHERE ts_ms >= ? AND route_kind = 'page' \
         GROUP BY path ORDER BY n DESC LIMIT 12"
    );

    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![glob, since], |row| {
            Ok(TopPage {
                path: row.get(0)?,
                count: row.get(1)?,
                visitors: row.get(2)?,
                avg_ms: row.get(3)?,
                errors: row.get(4)?,
            })
        })
        .map_err(|e| e.to_string())?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

fn errors(conn: &Connection, glob: &str, since: i64) -> Result<Vec<ErrorRow>, String> {
    let sql = format!(
        "SELECT path, status::INT, count(*)::BIGINT AS n, count(DISTINCT ip_hash)::BIGINT \
         FROM {SOURCE} \
         WHERE ts_ms >= ? AND status >= 400 \
         GROUP BY path, status ORDER BY n DESC LIMIT 10"
    );

    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![glob, since], |row| {
            Ok(ErrorRow {
                path: row.get(0)?,
                status: row.get(1)?,
                count: row.get(2)?,
                visitors: row.get(3)?,
            })
        })
        .map_err(|e| e.to_string())?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

fn slow(conn: &Connection, glob: &str, since: i64) -> Result<Vec<SlowRow>, String> {
    let sql = format!(
        "SELECT path, status::INT, duration_ms, ts_ms, ip_hash \
         FROM {SOURCE} \
         WHERE ts_ms >= ? AND duration_ms >= 1000 \
         ORDER BY duration_ms DESC LIMIT 10"
    );

    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![glob, since], |row| {
            Ok(SlowRow {
                path: row.get(0)?,
                status: row.get(1)?,
                duration_ms: row.get(2)?,
                ts_ms: row.get(3)?,
                ip_hash: row.get(4)?,
            })
        })
        .map_err(|e| e.to_string())?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

fn bursts(
    conn: &Connection,
    glob: &str,
    since: i64,
    threshold: i64,
) -> Result<Vec<BurstRow>, String> {
    let sql = format!(
        "SELECT ip_hash, count(*)::BIGINT AS n, count(DISTINCT path)::BIGINT AS p, max(ts_ms) \
         FROM {SOURCE} \
         WHERE ts_ms >= ? \
         GROUP BY ip_hash HAVING count(*) >= ? \
         ORDER BY n DESC LIMIT 10"
    );

    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![glob, since, threshold], |row| {
            Ok(BurstRow {
                ip_hash: row.get(0)?,
                count: row.get(1)?,
                paths: row.get(2)?,
                last_ts: row.get(3)?,
            })
        })
        .map_err(|e| e.to_string())?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}
