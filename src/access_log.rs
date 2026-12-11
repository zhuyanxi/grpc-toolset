//! 访问日志采集：pathless Layer 覆盖全部请求，元数据先缓冲，再按分区写成 Parquet。
//!
//! 只记录请求元数据（方法、归一化路径、状态、耗时、IP 哈希等），
//! 不记录请求体、载荷、Schema、Header 值或原始 IP。

use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use arrow::{
    array::{ArrayRef, BooleanArray, Int32Array, Int64Array, StringArray},
    datatypes::{DataType, Field, Schema},
    record_batch::RecordBatch,
};
use parquet::{arrow::ArrowWriter, basic::Compression, file::properties::WriterProperties};
use sha2::{Digest, Sha256};
use topcoat::{
    context::Cx,
    router::{
        Body, Layer, LayerFuture, Next, Path as RoutePath,
        error::{MethodNotAllowedError, NotFoundError},
        request::{client_ip, headers, method, remote_addr, uri},
    },
};

/// 相对项目根目录的临时日志目录。
pub const LOG_DIR: &str = "var/access-logs";
/// 保留天数，超出后按 `dt=` 分区整目录清理。
pub const RETENTION_DAYS: i64 = 7;
/// 缓冲达到该条数立即落盘。
const FLUSH_ROWS: usize = 256;
/// 距上次落盘超过该时长也落盘，避免低频站点长时间没有数据。
const FLUSH_EVERY: Duration = Duration::from_secs(10);

/// 一条访问记录，对应 Parquet 的一行。
#[derive(Debug, Clone)]
pub struct Event {
    pub ts_ms: i64,
    pub method: String,
    pub path: String,
    pub route_kind: &'static str,
    pub status: i32,
    pub duration_ms: i64,
    pub ip_hash: String,
    pub ua_family: String,
    pub referer_kind: String,
    pub language: String,
}

/// Parquet schema。字段顺序即列顺序，DuckDB 侧按列名读取。
fn schema() -> Schema {
    Schema::new(vec![
        Field::new("ts_ms", DataType::Int64, false),
        Field::new("method", DataType::Utf8, false),
        Field::new("path", DataType::Utf8, false),
        Field::new("route_kind", DataType::Utf8, false),
        Field::new("status", DataType::Int32, false),
        Field::new("duration_ms", DataType::Int64, false),
        Field::new("ip_hash", DataType::Utf8, false),
        Field::new("ua_family", DataType::Utf8, false),
        Field::new("referer_kind", DataType::Utf8, false),
        Field::new("language", DataType::Utf8, false),
        Field::new("is_error", DataType::Boolean, false),
    ])
}

#[derive(Default)]
struct State {
    buffer: Vec<Event>,
    last_flush: Option<Instant>,
    sequence: u64,
    last_prune_day: Option<String>,
}

/// 线程安全的访问日志写入器，供 Layer 与后台定时刷新任务共享。
pub struct AccessLog {
    dir: PathBuf,
    salt: String,
    state: Mutex<State>,
}

impl AccessLog {
    /// 初始化目录、读取（或创建）IP 哈希盐，并做一次过期分区清理。
    ///
    /// # Errors
    /// 目录无法创建或盐文件无法读写时返回错误。
    pub fn open() -> io::Result<Arc<Self>> {
        let dir = PathBuf::from(LOG_DIR);
        fs::create_dir_all(&dir)?;

        let salt_path = dir.join(".salt");
        let salt = match fs::read_to_string(&salt_path) {
            Ok(value) if !value.trim().is_empty() => value.trim().to_owned(),
            _ => {
                let seed = format!("gts-{}:{}-{}", std::process::id(), now_ms(), rand_token());
                let value = hex::encode(Sha256::digest(seed.as_bytes()))[..32].to_owned();
                fs::write(&salt_path, &value)?;
                value
            }
        };

        let log = Arc::new(Self {
            dir,
            salt,
            state: Mutex::new(State::default()),
        });

        if let Err(err) = log.prune() {
            eprintln!("access-log: 清理过期分区失败：{err}");
        }

        Ok(log)
    }

    /// 追加一条记录，必要时触发落盘。
    pub fn record(&self, event: Event) {
        let should_flush = {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            state.buffer.push(event);
            let due = state
                .last_flush
                .is_none_or(|last| last.elapsed() >= FLUSH_EVERY);
            state.buffer.len() >= FLUSH_ROWS || due
        };

        if should_flush && let Err(err) = self.flush() {
            eprintln!("access-log: 写入 Parquet 失败：{err}");
        }
    }

    /// 把缓冲中的记录写成一个新的 Parquet 分片。
    ///
    /// 先写 `.tmp` 再原子改名，读侧（DuckDB）永远不会看到半个文件。
    pub fn flush(&self) -> io::Result<()> {
        let batch = {
            let Ok(mut state) = self.state.lock() else {
                return Ok(());
            };
            if state.buffer.is_empty() {
                return Ok(());
            }
            build_batch(std::mem::take(&mut state.buffer))
        };

        let ts_ms = batch
            .column(0)
            .as_any()
            .downcast_ref::<Int64Array>()
            .map(|arr| arr.value(0))
            .unwrap_or_else(now_ms);

        let (date, hour, _, _) = utc_parts(ts_ms);
        let partition = self
            .dir
            .join(format!("dt={date}"))
            .join(format!("hour={hour}"));
        fs::create_dir_all(&partition)?;

        let mut state = self
            .state
            .lock()
            .map_err(|_| io::Error::other("access-log state lock poisoned"))?;
        state.sequence += 1;
        let sequence = state.sequence;
        drop(state);

        let stem = format!("part-{date}T{hour}-{sequence:06}");
        let tmp = partition.join(format!("{stem}.tmp"));
        let final_path = partition.join(format!("{stem}.parquet"));

        {
            let file = File::create(&tmp)?;
            let props = WriterProperties::builder()
                .set_compression(Compression::SNAPPY)
                .build();
            let mut writer = ArrowWriter::try_new(file, batch.schema(), Some(props))
                .map_err(io::Error::other)?;
            writer.write(&batch).map_err(io::Error::other)?;
            writer.close().map_err(io::Error::other)?;
        }

        fs::rename(&tmp, &final_path)?;

        let mut state = self
            .state
            .lock()
            .map_err(|_| io::Error::other("access-log state lock poisoned"))?;
        state.last_flush = Some(Instant::now());

        self.prune_if_due(&mut state);
        Ok(())
    }

    fn prune_if_due(&self, state: &mut State) {
        let (today, _, _, _) = utc_parts(now_ms());
        if state.last_prune_day.as_deref() == Some(today.as_str()) {
            return;
        }
        state.last_prune_day = Some(today.clone());
        if let Err(err) = self.prune_until(&today) {
            eprintln!("access-log: 清理过期分区失败：{err}");
        }
    }

    fn prune(&self) -> io::Result<()> {
        let (today, _, _, _) = utc_parts(now_ms());
        self.prune_until(&today)
    }

    fn prune_until(&self, today: &str) -> io::Result<()> {
        let cutoff = shift_date(today, -RETENTION_DAYS);
        let entries = fs::read_dir(&self.dir)?;

        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if let Some(date) = name.strip_prefix("dt=") {
                // `YYYY-MM-DD` 可按字典序比较，避免引入 chrono。
                if date.len() == 10
                    && date < cutoff.as_str()
                    && let Err(err) = fs::remove_dir_all(&path)
                {
                    eprintln!("access-log: 删除 {name} 失败：{err}");
                }
            }
        }

        Ok(())
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn hash_ip(&self, ip: &str) -> String {
        let digest = Sha256::digest(format!("{}:{}", self.salt, ip).as_bytes());
        hex::encode(digest)[..16].to_owned()
    }

    pub fn pending(&self) -> usize {
        self.state
            .lock()
            .map(|state| state.buffer.len())
            .unwrap_or(0)
    }
}

fn build_batch(events: Vec<Event>) -> RecordBatch {
    let is_error: Vec<bool> = events.iter().map(|e| e.status >= 400).collect();

    let columns: Vec<ArrayRef> = vec![
        Arc::new(Int64Array::from(
            events.iter().map(|e| e.ts_ms).collect::<Vec<_>>(),
        )),
        Arc::new(StringArray::from(
            events.iter().map(|e| e.method.as_str()).collect::<Vec<_>>(),
        )),
        Arc::new(StringArray::from(
            events.iter().map(|e| e.path.as_str()).collect::<Vec<_>>(),
        )),
        Arc::new(StringArray::from(
            events.iter().map(|e| e.route_kind).collect::<Vec<_>>(),
        )),
        Arc::new(Int32Array::from(
            events.iter().map(|e| e.status).collect::<Vec<_>>(),
        )),
        Arc::new(Int64Array::from(
            events.iter().map(|e| e.duration_ms).collect::<Vec<_>>(),
        )),
        Arc::new(StringArray::from(
            events
                .iter()
                .map(|e| e.ip_hash.as_str())
                .collect::<Vec<_>>(),
        )),
        Arc::new(StringArray::from(
            events
                .iter()
                .map(|e| e.ua_family.as_str())
                .collect::<Vec<_>>(),
        )),
        Arc::new(StringArray::from(
            events
                .iter()
                .map(|e| e.referer_kind.as_str())
                .collect::<Vec<_>>(),
        )),
        Arc::new(StringArray::from(
            events
                .iter()
                .map(|e| e.language.as_str())
                .collect::<Vec<_>>(),
        )),
        Arc::new(BooleanArray::from(is_error)),
    ];

    RecordBatch::try_new(Arc::new(schema()), columns).expect("列数与 schema 一致")
}

/// 覆盖所有请求的采集层。
pub struct AccessLogLayer {
    log: Arc<AccessLog>,
}

impl AccessLogLayer {
    pub fn new(log: Arc<AccessLog>) -> Self {
        Self { log }
    }
}

impl Layer for AccessLogLayer {
    fn path(&self) -> Option<&RoutePath> {
        None
    }

    fn handle<'a>(&'a self, cx: &'a Cx, body: Body, next: Next<'a>) -> LayerFuture<'a> {
        Box::pin(async move {
            let started = Instant::now();

            let method_name = method(cx).as_str().to_owned();
            let raw_path = uri(cx).path().to_owned();
            // Liveness probes are high-frequency operational traffic, not user visits.
            if raw_path == "/healthz" {
                return next.run(cx, body).await;
            }
            let (path, route_kind) = normalize_path(&raw_path);

            let request_headers = headers(cx).clone();
            let ua_family = classify_ua(header_value(&request_headers, "user-agent"));
            let referer_kind = classify_referer(
                header_value(&request_headers, "referer"),
                header_value(&request_headers, "host"),
            );
            let language = header_value(&request_headers, "accept-language")
                .map(|value| {
                    value
                        .split([',', ';', '-'])
                        .next()
                        .unwrap_or("")
                        .trim()
                        .to_ascii_lowercase()
                })
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| "unknown".to_owned());

            let ip = client_ip(cx)
                .or_else(|| remote_addr(cx).map(|addr| addr.ip()))
                .map(|addr| addr.to_string())
                .unwrap_or_else(|| "unknown".to_owned());
            let ip_hash = self.log.hash_ip(&ip);

            let result = next.run(cx, body).await;
            // 未匹配路由 / 方法不允许在 Topcoat 里是 Err，而不是 Response，
            // 这里还原成真实状态码，避免把 404 误记成 500。
            let status = match &result {
                Ok(response) => i32::from(response.status().as_u16()),
                Err(err) if err.is::<NotFoundError>() => 404,
                Err(err) if err.is::<MethodNotAllowedError>() => 405,
                Err(_) => 500,
            };

            self.log.record(Event {
                ts_ms: now_ms(),
                method: method_name,
                path,
                route_kind,
                status,
                duration_ms: i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX),
                ip_hash,
                ua_family,
                referer_kind,
                language,
            });

            result
        })
    }
}

fn header_value<'a>(headers: &'a topcoat::router::HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

/// 归一化路径：去掉动态片段，让「热门页面」的聚合不被 UUID / 哈希文件名稀释。
fn normalize_path(path: &str) -> (String, &'static str) {
    // 真实请求里 uri().path() 已不含 query，这里再做一次防御性剥离。
    let path = path.split('?').next().unwrap_or(path);

    const PAGES: [&str; 7] = [
        "/",
        "/wire",
        "/schema",
        "/metadata",
        "/privacy",
        "/monitor",
        "/app.css",
    ];

    if path.starts_with("/_topcoat/runtime/shards/") {
        return ("/_topcoat/runtime/shards/{shard}".to_owned(), "shard");
    }
    if path.starts_with("/_topcoat/assets/") || path.starts_with("/_grpc_toolset/") {
        return (path.to_owned(), "asset");
    }
    if path.starts_with("/api/") || path.ends_with("/rpc") || path.contains("/rpc/") {
        return (path.to_owned(), "api");
    }
    if PAGES.contains(&path) {
        let kind = if path == "/app.css" { "asset" } else { "page" };
        return (path.to_owned(), kind);
    }

    (path.to_owned(), "other")
}

fn classify_ua(ua: Option<&str>) -> String {
    let Some(ua) = ua else {
        return "unknown".to_owned();
    };
    let lower = ua.to_ascii_lowercase();

    for (needle, family) in [
        ("bot", "bot"),
        ("crawler", "bot"),
        ("spider", "bot"),
        ("curl", "curl"),
        ("wget", "curl"),
        ("python", "script"),
        ("postman", "script"),
        ("go-http-client", "script"),
        ("edg/", "edge"),
        ("chrome/", "chrome"),
        ("firefox/", "firefox"),
        ("safari/", "safari"),
    ] {
        if lower.contains(needle) {
            return family.to_owned();
        }
    }

    "other".to_owned()
}

fn classify_referer(referer: Option<&str>, host: Option<&str>) -> String {
    let Some(referer) = referer else {
        return "none".to_owned();
    };
    match (host, referer) {
        (Some(host), value) if value.contains(host) => "internal".to_owned(),
        _ => "external".to_owned(),
    }
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

/// 页面展示用的本地时间（UTC+8），日志分区本身仍按 UTC 命名。
pub fn display_ts(ts_ms: i64) -> String {
    let (date, hour, minute, _) = utc_parts(ts_ms + 8 * 3_600_000);
    if date.is_empty() {
        return "-".to_owned();
    }
    format!("{date} {hour}:{minute}")
}

static GLOBAL_LOG: OnceLock<Arc<AccessLog>> = OnceLock::new();

/// 把初始化好的写入器挂到进程级单例，页面与 Layer 共享同一实例。
pub fn install_global(log: Arc<AccessLog>) {
    let _ = GLOBAL_LOG.set(log);
}

pub fn global_log() -> Option<&'static Arc<AccessLog>> {
    GLOBAL_LOG.get()
}

/// 毫秒时间戳 → UTC 的日期、小时、分钟、秒。
fn utc_parts(ts_ms: i64) -> (String, String, String, String) {
    let secs = ts_ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let daytime = secs.rem_euclid(86_400);

    // Howard Hinnant 的 civil_from_days，纯整数运算，无需 chrono。
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    if month <= 2 {
        year += 1;
    }

    let date = format!("{year:04}-{month:02}-{day:02}");
    let hour = format!("{:02}", daytime / 3600);
    let minute = format!("{:02}", (daytime % 3600) / 60);
    let second = format!("{:02}", daytime % 60);

    (date, hour, minute, second)
}

fn shift_date(date: &str, days: i64) -> String {
    let parts: Vec<i64> = date.split('-').filter_map(|p| p.parse().ok()).collect();
    if parts.len() != 3 {
        return date.to_owned();
    }
    let (year, month, day) = (parts[0], parts[1], parts[2]);
    let z = days_from_civil(year, month, day) + days;

    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    if m <= 2 {
        y += 1;
    }

    format!("{y:04}-{m:02}-{d:02}")
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = year - i64::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn rand_token() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0)
        .wrapping_mul(6364136223846793005)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::field_reassign_with_default)]

    use super::*;

    #[test]
    fn utc_parts_uses_epoch_and_utc() {
        let (date, hour, minute, second) = utc_parts(0);
        assert_eq!(date, "1970-01-01");
        assert_eq!(hour, "00");
        assert_eq!(minute, "00");
        assert_eq!(second, "00");

        let (date, hour, _, _) = utc_parts(1_700_000_000_000);
        assert_eq!(date, "2023-11-14");
        assert_eq!(hour, "22");
    }

    #[test]
    fn shift_date_crosses_month_and_year() {
        assert_eq!(shift_date("2026-03-01", -1), "2026-02-28");
        assert_eq!(shift_date("2024-03-01", -1), "2024-02-29");
        assert_eq!(shift_date("2026-01-01", -1), "2025-12-31");
    }

    #[test]
    fn shard_ids_are_collapsed_for_aggregation() {
        let (path, kind) = normalize_path("/_topcoat/runtime/shards/3c8a56b7-c571-48a3");
        assert_eq!(path, "/_topcoat/runtime/shards/{shard}");
        assert_eq!(kind, "shard");

        let (path, kind) = normalize_path("/wire?lang=en");
        assert_eq!(path, "/wire");
        assert_eq!(kind, "page");

        assert_eq!(normalize_path("/ghost").1, "other");
    }

    #[test]
    fn user_agents_are_coarsened() {
        assert_eq!(classify_ua(Some("Mozilla/5.0 Edg/130.0")), "edge");
        assert_eq!(classify_ua(Some("curl/8.4.0")), "curl");
        assert_eq!(classify_ua(Some("python-requests/2.31")), "script");
        assert_eq!(classify_ua(None), "unknown");
    }
}
