use std::{
    env,
    time::{Duration, Instant},
};

use crate::i18n::Language;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitKind {
    InputChars,
    PayloadBytes,
    DecompressedBytes,
    SchemaChars,
    SchemaTotalChars,
    SchemaFileCount,
    TrailerBytes,
    TrailerLines,
    MetadataLines,
    JsonChars,
    FieldBytes,
    FrameCount,
    FieldCount,
    RowCount,
    Depth,
    FieldChars,
    RenderedChars,
    HexdumpChars,
    Base64Chars,
    WorkUnits,
    ElapsedTime,
}

impl LimitKind {
    fn label(self, language: Language) -> &'static str {
        match self {
            Self::InputChars => language.text("输入字符数", "input characters"),
            Self::PayloadBytes => language.text("载荷字节数", "payload bytes"),
            Self::DecompressedBytes => {
                language.text("解压后载荷字节数", "decompressed payload bytes")
            }
            Self::SchemaChars => language.text("Schema 字符数", "schema characters"),
            Self::SchemaTotalChars => language.text("Schema 总字符数", "total schema characters"),
            Self::SchemaFileCount => language.text("Schema 文件数", "schema file count"),
            Self::TrailerBytes => language.text("trailer 字节数", "trailer bytes"),
            Self::TrailerLines => language.text("trailer 行数", "trailer line count"),
            Self::MetadataLines => language.text("Metadata 行数", "metadata lines"),
            Self::JsonChars => language.text("JSON 字符数", "JSON characters"),
            Self::FieldBytes => language.text("单字段字节数", "field bytes"),
            Self::FrameCount => language.text("帧数量", "frame count"),
            Self::FieldCount => language.text("解析字段数", "parsed field count"),
            Self::RowCount => language.text("结果行数", "result row count"),
            Self::Depth => language.text("嵌套深度", "nesting depth"),
            Self::FieldChars => language.text("单字段输出字符数", "field output characters"),
            Self::RenderedChars => language.text("结果输出字符数", "rendered output characters"),
            Self::HexdumpChars => language.text("hexdump 字符数", "hexdump characters"),
            Self::Base64Chars => language.text("base64 字符数", "base64 characters"),
            Self::WorkUnits => language.text("处理工作量", "processing work units"),
            Self::ElapsedTime => language.text("处理时间", "processing time"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LimitReport {
    pub kind: LimitKind,
    pub limit: usize,
    pub observed: usize,
    pub processed: usize,
}

impl LimitReport {
    pub fn message(self, language: Language) -> String {
        format!(
            "{}: {} {} / {} ({} {})。{}",
            language.text("结果已受限", "Result limited"),
            self.kind.label(language),
            self.observed,
            self.limit,
            language.text("已处理", "processed"),
            self.processed,
            language.text(
                "请缩小输入、减少嵌套或查看已处理的局部结果。",
                "Reduce the input, lower nesting, or inspect the processed partial result."
            )
        )
    }
}

#[derive(Debug, Clone)]
pub struct ResourceLimits {
    pub max_input_chars: usize,
    pub max_payload_bytes: usize,
    pub max_decompressed_bytes: usize,
    pub max_decompression_ratio: usize,
    pub max_field_bytes: usize,
    pub max_schema_chars: usize,
    pub max_schema_total_chars: usize,
    pub max_schema_files: usize,
    pub max_trailer_bytes: usize,
    pub max_trailer_lines: usize,
    pub max_metadata_lines: usize,
    pub max_json_chars: usize,
    pub max_frames: usize,
    pub max_fields: usize,
    pub max_rows: usize,
    pub max_depth: usize,
    pub max_field_chars: usize,
    pub max_rendered_chars: usize,
    pub max_hexdump_chars: usize,
    pub max_base64_chars: usize,
    pub max_work_units: usize,
    pub max_duration: Option<Duration>,
}

impl ResourceLimits {
    pub fn from_env() -> Self {
        let defaults = Self::default();
        Self {
            max_input_chars: env_usize("GRPC_TOOLSET_LIMIT_INPUT_CHARS", defaults.max_input_chars),
            max_payload_bytes: env_usize(
                "GRPC_TOOLSET_LIMIT_PAYLOAD_BYTES",
                defaults.max_payload_bytes,
            ),
            max_decompressed_bytes: env_usize(
                "GRPC_TOOLSET_LIMIT_DECOMPRESSED_BYTES",
                defaults.max_decompressed_bytes,
            ),
            max_decompression_ratio: env_usize(
                "GRPC_TOOLSET_LIMIT_DECOMPRESSION_RATIO",
                defaults.max_decompression_ratio,
            ),
            max_field_bytes: env_usize("GRPC_TOOLSET_LIMIT_FIELD_BYTES", defaults.max_field_bytes),
            max_schema_chars: env_usize(
                "GRPC_TOOLSET_LIMIT_SCHEMA_CHARS",
                defaults.max_schema_chars,
            ),
            max_schema_total_chars: env_usize(
                "GRPC_TOOLSET_LIMIT_SCHEMA_TOTAL_CHARS",
                defaults.max_schema_total_chars,
            ),
            max_schema_files: env_usize(
                "GRPC_TOOLSET_LIMIT_SCHEMA_FILES",
                defaults.max_schema_files,
            ),
            max_trailer_bytes: env_usize(
                "GRPC_TOOLSET_LIMIT_TRAILER_BYTES",
                defaults.max_trailer_bytes,
            ),
            max_trailer_lines: env_usize(
                "GRPC_TOOLSET_LIMIT_TRAILER_LINES",
                defaults.max_trailer_lines,
            ),
            max_metadata_lines: env_usize(
                "GRPC_TOOLSET_LIMIT_METADATA_LINES",
                defaults.max_metadata_lines,
            ),
            max_json_chars: env_usize("GRPC_TOOLSET_LIMIT_JSON_CHARS", defaults.max_json_chars),
            max_frames: env_usize("GRPC_TOOLSET_LIMIT_FRAMES", defaults.max_frames),
            max_fields: env_usize("GRPC_TOOLSET_LIMIT_FIELDS", defaults.max_fields),
            max_rows: env_usize("GRPC_TOOLSET_LIMIT_ROWS", defaults.max_rows),
            max_depth: env_usize("GRPC_TOOLSET_LIMIT_DEPTH", defaults.max_depth),
            max_field_chars: env_usize("GRPC_TOOLSET_LIMIT_FIELD_CHARS", defaults.max_field_chars),
            max_rendered_chars: env_usize(
                "GRPC_TOOLSET_LIMIT_RENDERED_CHARS",
                defaults.max_rendered_chars,
            ),
            max_hexdump_chars: env_usize(
                "GRPC_TOOLSET_LIMIT_HEXDUMP_CHARS",
                defaults.max_hexdump_chars,
            ),
            max_base64_chars: env_usize(
                "GRPC_TOOLSET_LIMIT_BASE64_CHARS",
                defaults.max_base64_chars,
            ),
            max_work_units: env_usize("GRPC_TOOLSET_LIMIT_WORK_UNITS", defaults.max_work_units),
            max_duration: env_duration_ms("GRPC_TOOLSET_LIMIT_TIME_MS", defaults.max_duration),
        }
    }
}

impl Default for ResourceLimits {
    fn default() -> Self {
        Self {
            max_input_chars: 16 * 1024 * 1024,
            max_payload_bytes: 8 * 1024 * 1024,
            max_decompressed_bytes: 8 * 1024 * 1024,
            max_decompression_ratio: 1000,
            max_field_bytes: 64 * 1024,
            max_schema_chars: 256 * 1024,
            max_schema_total_chars: 512 * 1024,
            max_schema_files: 4,
            max_trailer_bytes: 64 * 1024,
            max_trailer_lines: 256,
            max_metadata_lines: 256,
            max_json_chars: 1024 * 1024,
            max_frames: 128,
            max_fields: 4096,
            max_rows: 4096,
            max_depth: 12,
            max_field_chars: 4096,
            max_rendered_chars: 512 * 1024,
            max_hexdump_chars: 256 * 1024,
            max_base64_chars: 256 * 1024,
            max_work_units: 4_000_000,
            max_duration: Some(Duration::from_millis(750)),
        }
    }
}

#[derive(Debug)]
pub struct ResourceBudget {
    limits: ResourceLimits,
    started: Option<Instant>,
    frames: usize,
    decompressed_bytes: usize,
    trailer_bytes: usize,
    trailer_lines: usize,
    metadata_lines: usize,
    fields: usize,
    rows: usize,
    rendered_chars: usize,
    work_units: usize,
    report: Option<LimitReport>,
}

impl Default for ResourceBudget {
    fn default() -> Self {
        Self::new(ResourceLimits::default())
    }
}

impl ResourceBudget {
    pub fn configured() -> Self {
        Self::new(ResourceLimits::from_env())
    }

    pub fn new(limits: ResourceLimits) -> Self {
        Self::with_clock(limits, Some(Instant::now()))
    }

    pub fn new_without_clock(limits: ResourceLimits) -> Self {
        Self::with_clock(limits, None)
    }

    fn with_clock(limits: ResourceLimits, started: Option<Instant>) -> Self {
        Self {
            limits,
            started,
            frames: 0,
            decompressed_bytes: 0,
            trailer_bytes: 0,
            trailer_lines: 0,
            metadata_lines: 0,
            fields: 0,
            rows: 0,
            rendered_chars: 0,
            work_units: 0,
            report: None,
        }
    }

    #[allow(dead_code)]
    pub fn unbounded() -> Self {
        Self::unbounded_with_depth(usize::MAX)
    }

    #[allow(dead_code)]
    pub fn unbounded_with_depth(max_depth: usize) -> Self {
        Self::new_without_clock(ResourceLimits {
            max_input_chars: usize::MAX,
            max_payload_bytes: usize::MAX,
            max_decompressed_bytes: usize::MAX,
            max_decompression_ratio: usize::MAX,
            max_field_bytes: usize::MAX,
            max_schema_chars: usize::MAX,
            max_schema_total_chars: usize::MAX,
            max_schema_files: usize::MAX,
            max_trailer_bytes: usize::MAX,
            max_trailer_lines: usize::MAX,
            max_metadata_lines: usize::MAX,
            max_json_chars: usize::MAX,
            max_frames: usize::MAX,
            max_fields: usize::MAX,
            max_rows: usize::MAX,
            max_depth,
            max_field_chars: usize::MAX,
            max_rendered_chars: usize::MAX,
            max_hexdump_chars: usize::MAX,
            max_base64_chars: usize::MAX,
            max_work_units: usize::MAX,
            max_duration: None,
        })
    }

    pub fn limits(&self) -> &ResourceLimits {
        &self.limits
    }

    pub fn report(&self) -> Option<LimitReport> {
        self.report
    }

    pub fn is_limited(&self) -> bool {
        self.report.is_some()
    }

    pub fn check_input_chars(&mut self, observed: usize) -> Result<(), LimitReport> {
        self.check(
            LimitKind::InputChars,
            observed,
            self.limits.max_input_chars,
            0,
        )
    }

    pub fn check_payload_bytes(&mut self, observed: usize) -> Result<(), LimitReport> {
        self.check(
            LimitKind::PayloadBytes,
            observed,
            self.limits.max_payload_bytes,
            observed.min(self.limits.max_payload_bytes),
        )
    }

    pub fn check_schema_chars(&mut self, observed: usize) -> Result<(), LimitReport> {
        self.check(
            LimitKind::SchemaChars,
            observed,
            self.limits.max_schema_chars,
            observed.min(self.limits.max_schema_chars),
        )
    }

    pub fn check_schema_total_chars(&mut self, observed: usize) -> Result<(), LimitReport> {
        self.check(
            LimitKind::SchemaTotalChars,
            observed,
            self.limits.max_schema_total_chars,
            observed.min(self.limits.max_schema_total_chars),
        )
    }

    pub fn check_schema_file_count(&mut self, observed: usize) -> Result<(), LimitReport> {
        self.check(
            LimitKind::SchemaFileCount,
            observed,
            self.limits.max_schema_files,
            observed.min(self.limits.max_schema_files),
        )
    }

    pub fn check_json_chars(&mut self, observed: usize) -> Result<(), LimitReport> {
        self.check(
            LimitKind::JsonChars,
            observed,
            self.limits.max_json_chars,
            observed.min(self.limits.max_json_chars),
        )
    }

    pub fn checkpoint(&mut self, units: usize) -> Result<(), LimitReport> {
        let observed = self.work_units.saturating_add(units);
        if observed > self.limits.max_work_units {
            return Err(self.hit(
                LimitKind::WorkUnits,
                self.limits.max_work_units,
                observed,
                self.work_units,
            ));
        }
        self.work_units = observed;

        if let (Some(max_duration), Some(started)) = (self.limits.max_duration, &self.started)
            && started.elapsed() > max_duration
        {
            return Err(self.hit(
                LimitKind::ElapsedTime,
                max_duration.as_millis().try_into().unwrap_or(usize::MAX),
                started
                    .elapsed()
                    .as_millis()
                    .try_into()
                    .unwrap_or(usize::MAX),
                self.work_units,
            ));
        }

        Ok(())
    }

    pub fn reserve_field(&mut self) -> Result<(), LimitReport> {
        let observed = self.fields.saturating_add(1);
        if observed > self.limits.max_fields {
            return Err(self.hit(
                LimitKind::FieldCount,
                self.limits.max_fields,
                observed,
                self.fields,
            ));
        }
        self.fields = observed;
        Ok(())
    }

    pub fn reserve_frame(&mut self) -> Result<(), LimitReport> {
        let observed = self.frames.saturating_add(1);
        if observed > self.limits.max_frames {
            return Err(self.hit(
                LimitKind::FrameCount,
                self.limits.max_frames,
                observed,
                self.frames,
            ));
        }
        self.frames = observed;
        Ok(())
    }

    pub fn reserve_trailer_bytes(&mut self, requested: usize) -> usize {
        let observed = self.trailer_bytes.saturating_add(requested);
        let allowed = requested.min(
            self.limits
                .max_trailer_bytes
                .saturating_sub(self.trailer_bytes),
        );
        if allowed < requested {
            self.hit(
                LimitKind::TrailerBytes,
                self.limits.max_trailer_bytes,
                observed,
                self.trailer_bytes,
            );
        }
        self.trailer_bytes = self.trailer_bytes.saturating_add(allowed);
        allowed
    }

    pub fn reserve_trailer_line(&mut self) -> Result<(), LimitReport> {
        let observed = self.trailer_lines.saturating_add(1);
        if observed > self.limits.max_trailer_lines {
            return Err(self.hit(
                LimitKind::TrailerLines,
                self.limits.max_trailer_lines,
                observed,
                self.trailer_lines,
            ));
        }
        self.trailer_lines = observed;
        Ok(())
    }

    pub fn reserve_metadata_line(&mut self) -> Result<(), LimitReport> {
        let observed = self.metadata_lines.saturating_add(1);
        if observed > self.limits.max_metadata_lines {
            return Err(self.hit(
                LimitKind::MetadataLines,
                self.limits.max_metadata_lines,
                observed,
                self.metadata_lines,
            ));
        }
        self.metadata_lines = observed;
        Ok(())
    }

    pub fn decompressed_bytes_remaining(
        &self,
        compressed_bytes: usize,
        frame_decompressed_bytes: usize,
    ) -> usize {
        let frame_ratio_limit =
            compressed_bytes.saturating_mul(self.limits.max_decompression_ratio);
        self.limits
            .max_decompressed_bytes
            .saturating_sub(self.decompressed_bytes)
            .min(frame_ratio_limit.saturating_sub(frame_decompressed_bytes))
    }

    pub fn reserve_decompressed_bytes(
        &mut self,
        compressed_bytes: usize,
        frame_decompressed_bytes: usize,
        amount: usize,
    ) -> Result<(), LimitReport> {
        let total_observed = self.decompressed_bytes.saturating_add(amount);
        if total_observed > self.limits.max_decompressed_bytes {
            return Err(self.hit(
                LimitKind::DecompressedBytes,
                self.limits.max_decompressed_bytes,
                total_observed,
                self.decompressed_bytes,
            ));
        }

        let ratio_limit = compressed_bytes.saturating_mul(self.limits.max_decompression_ratio);
        let frame_observed = frame_decompressed_bytes.saturating_add(amount);
        if frame_observed > ratio_limit {
            return Err(self.hit(
                LimitKind::DecompressedBytes,
                ratio_limit,
                frame_observed,
                frame_decompressed_bytes,
            ));
        }

        self.decompressed_bytes = total_observed;
        Ok(())
    }

    pub fn reserve_row(&mut self, estimated_chars: usize) -> Result<(), LimitReport> {
        let observed_rows = self.rows.saturating_add(1);
        if observed_rows > self.limits.max_rows {
            return Err(self.hit(
                LimitKind::RowCount,
                self.limits.max_rows,
                observed_rows,
                self.rows,
            ));
        }

        let observed_chars = self.rendered_chars.saturating_add(estimated_chars);
        if observed_chars > self.limits.max_rendered_chars {
            return Err(self.hit(
                LimitKind::RenderedChars,
                self.limits.max_rendered_chars,
                observed_chars,
                self.rendered_chars,
            ));
        }

        self.rows = observed_rows;
        self.rendered_chars = observed_chars;
        Ok(())
    }

    pub fn check_depth(&mut self, depth: usize) -> Result<(), LimitReport> {
        if depth > self.limits.max_depth {
            return Err(self.hit(
                LimitKind::Depth,
                self.limits.max_depth,
                depth,
                self.limits.max_depth,
            ));
        }
        Ok(())
    }

    pub fn cap_output(
        &mut self,
        kind: LimitKind,
        requested: usize,
        current: usize,
        limit: usize,
    ) -> usize {
        let remaining = limit.saturating_sub(current);
        if requested > remaining {
            self.hit(kind, limit, current.saturating_add(requested), current);
            remaining
        } else {
            requested
        }
    }

    pub fn mark_limit(
        &mut self,
        kind: LimitKind,
        limit: usize,
        observed: usize,
        processed: usize,
    ) -> LimitReport {
        self.hit(kind, limit, observed, processed)
    }

    fn check(
        &mut self,
        kind: LimitKind,
        observed: usize,
        limit: usize,
        processed: usize,
    ) -> Result<(), LimitReport> {
        if observed > limit {
            Err(self.hit(kind, limit, observed, processed))
        } else {
            Ok(())
        }
    }

    fn hit(
        &mut self,
        kind: LimitKind,
        limit: usize,
        observed: usize,
        processed: usize,
    ) -> LimitReport {
        let report = LimitReport {
            kind,
            limit,
            observed,
            processed,
        };
        if self.report.is_none() {
            self.report = Some(report);
        }
        self.report.unwrap_or(report)
    }
}

fn env_usize(name: &str, fallback: usize) -> usize {
    env::var(name)
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(fallback)
}

fn env_duration_ms(name: &str, fallback: Option<Duration>) -> Option<Duration> {
    match env::var(name)
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
    {
        Some(0) => None,
        Some(milliseconds) => Some(Duration::from_millis(milliseconds)),
        None => fallback,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::field_reassign_with_default)]

    use super::*;

    #[test]
    fn records_the_first_limit_and_reports_progress() {
        let mut limits = ResourceLimits::default();
        limits.max_rows = 2;
        let mut budget = ResourceBudget::new(limits);

        budget.reserve_row(1).expect("first row should fit");
        budget.reserve_row(1).expect("second row should fit");
        let report = budget.reserve_row(1).expect_err("third row should stop");

        assert_eq!(report.kind, LimitKind::RowCount);
        assert_eq!(report.processed, 2);
        assert!(report.message(Language::English).contains("Result limited"));
    }

    #[test]
    fn unbounded_budget_has_no_practical_limits() {
        let mut budget = ResourceBudget::unbounded();

        budget.check_payload_bytes(64 * 1024 * 1024).unwrap();
        budget.reserve_row(64 * 1024 * 1024).unwrap();
        budget.check_depth(1024).unwrap();
        assert!(!budget.is_limited());
    }
}
