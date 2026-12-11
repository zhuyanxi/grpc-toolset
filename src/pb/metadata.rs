//! Bounded inspection of pasted gRPC HTTP headers and trailers.

use std::collections::HashMap;

use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD},
};

use crate::{
    i18n::Language,
    pb::limits::{LimitKind, LimitReport, ResourceBudget},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MetadataSource {
    Headers,
    Trailers,
}

impl MetadataSource {
    pub fn label(self, language: Language) -> &'static str {
        match self {
            Self::Headers => language.text("Headers", "Headers"),
            Self::Trailers => language.text("Trailers", "Trailers"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GrpcStatus {
    Missing,
    Multiple(usize),
    Known { code: u8, name: &'static str },
    Unknown(String),
}

impl GrpcStatus {
    pub fn label(&self, language: Language) -> String {
        match self {
            Self::Missing => language
                .text(
                    "缺少 grpc-status（不视为成功）",
                    "Missing grpc-status (not assumed successful)",
                )
                .to_owned(),
            Self::Multiple(count) => format!(
                "{} ({count})",
                language.text(
                    "grpc-status 重复，结果不明确",
                    "Multiple grpc-status values; ambiguous"
                )
            ),
            Self::Known { code, name } => format!("{name} ({code})"),
            Self::Unknown(value) => format!(
                "{}: {}",
                language.text("未知 grpc-status", "Unknown grpc-status"),
                if value.is_empty() {
                    language.text("空值", "empty")
                } else {
                    value
                }
            ),
        }
    }

    pub fn class(&self) -> &'static str {
        match self {
            Self::Known { code: 0, .. } => "metadata-status-ok",
            Self::Known { .. } => "metadata-status-error",
            Self::Missing | Self::Multiple(_) | Self::Unknown(_) => "metadata-status-unknown",
        }
    }
}

#[derive(Debug, Clone)]
pub struct MetadataField {
    pub source: MetadataSource,
    pub name: String,
    pub occurrence: usize,
    pub value: String,
    pub note: String,
}

#[derive(Debug, Clone)]
pub struct MetadataIssue {
    pub line: usize,
    pub description: String,
}

#[derive(Debug, Clone)]
pub struct MetadataInspection {
    pub grpc_status: GrpcStatus,
    pub http_statuses: Vec<String>,
    pub fields: Vec<MetadataField>,
    pub issues: Vec<MetadataIssue>,
    pub complete: bool,
    pub processed_lines: usize,
    pub decoded_binary_bytes: usize,
    pub limit: Option<LimitReport>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Ignore,
    Headers,
    Trailers,
}

impl MetadataInspection {
    fn empty() -> Self {
        Self {
            grpc_status: GrpcStatus::Missing,
            http_statuses: Vec::new(),
            fields: Vec::new(),
            issues: Vec::new(),
            complete: true,
            processed_lines: 0,
            decoded_binary_bytes: 0,
            limit: None,
        }
    }
}

pub fn inspect_with_budget(
    input: &str,
    language: Language,
    budget: &mut ResourceBudget,
) -> MetadataInspection {
    let mut result = MetadataInspection::empty();
    if let Err(report) = budget.check_input_chars(input.chars().count()) {
        return limited(result, report);
    }
    if let Err(report) = budget.check_payload_bytes(input.len()) {
        return limited(result, report);
    }

    let mut section = Section::Trailers;
    let mut occurrences = HashMap::<(MetadataSource, String), usize>::new();
    let mut grpc_status_values = Vec::new();
    let mut binary_bytes = 0usize;

    for (line_index, raw_line) in input.split('\n').enumerate() {
        let line_number = line_index + 1;
        if budget.checkpoint(raw_line.len().saturating_add(1)).is_err() {
            result.complete = false;
            break;
        }
        result.processed_lines = line_number;

        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if section != Section::Ignore && line.len() > budget.limits().max_field_bytes {
            budget.mark_limit(
                LimitKind::FieldBytes,
                budget.limits().max_field_bytes,
                line.len(),
                line_index,
            );
            result.complete = false;
            break;
        }

        if line.trim().is_empty() {
            if section == Section::Headers {
                section = Section::Trailers;
            }
            continue;
        }
        if budget
            .reserve_metadata_line()
            .and_then(|()| budget.checkpoint(1))
            .is_err()
        {
            result.complete = false;
            break;
        }
        if let Some(next_section) = section_heading(line) {
            section = next_section;
            continue;
        }
        if is_grpcurl_preamble(line) {
            section = Section::Ignore;
            continue;
        }

        if let Some(code) = http_status_line(line) {
            section = Section::Headers;
            if !reserve_field(&mut result, budget) {
                break;
            }
            if !push_field(
                &mut result,
                MetadataSource::Headers,
                "http-status".to_owned(),
                "http-status".to_owned(),
                code.clone(),
                String::new(),
                &mut occurrences,
                language,
                budget,
            ) {
                break;
            }
            result.http_statuses.push(code);
            continue;
        }
        if let Some(value) = explicit_http_status(line) {
            section = Section::Headers;
            if !reserve_field(&mut result, budget) {
                break;
            }
            let Some(code) = http_status_code(value) else {
                if !push_issue(
                    &mut result,
                    line_number,
                    language.text("HTTP status 格式无效", "Invalid HTTP status"),
                    budget,
                ) {
                    break;
                }
                continue;
            };
            if !push_field(
                &mut result,
                MetadataSource::Headers,
                "http-status".to_owned(),
                "http-status".to_owned(),
                code.clone(),
                String::new(),
                &mut occurrences,
                language,
                budget,
            ) {
                break;
            }
            result.http_statuses.push(code);
            continue;
        }

        if section == Section::Ignore {
            continue;
        }
        if !reserve_field(&mut result, budget) {
            break;
        }

        if line
            .chars()
            .any(|character| character.is_control() && character != '\t')
        {
            if !push_issue(
                &mut result,
                line_number,
                language.text("字段包含控制字符", "Field contains control characters"),
                budget,
            ) {
                break;
            }
            continue;
        }

        let Some((original_name, raw_value)) = split_header(line) else {
            if !push_issue(
                &mut result,
                line_number,
                language.text("缺少字段分隔符", "Missing field separator"),
                budget,
            ) {
                break;
            }
            continue;
        };
        if !valid_header_name(&original_name) {
            if !push_issue(
                &mut result,
                line_number,
                language.text("字段名格式无效", "Invalid metadata field name"),
                budget,
            ) {
                break;
            }
            continue;
        }

        let value = raw_value.trim_matches(|character| character == ' ' || character == '\t');
        if value.len() > budget.limits().max_field_bytes {
            budget.mark_limit(
                LimitKind::FieldBytes,
                budget.limits().max_field_bytes,
                value.len(),
                result.fields.len(),
            );
            result.complete = false;
            break;
        }

        let normalized_name = original_name.to_ascii_lowercase();
        let is_grpc_status = normalized_name == "grpc-status";
        let is_http_status = normalized_name == ":status" || normalized_name == "http-status";
        let source = if normalized_name == ":status" || normalized_name == "http-status" {
            MetadataSource::Headers
        } else {
            section_source(section)
        };
        let sensitive = is_sensitive_name(&normalized_name);
        let mut note = String::new();
        let display_value;

        if normalized_name.ends_with("-bin") {
            let estimated_bytes = estimate_base64_decoded_len(value);
            if estimated_bytes > budget.limits().max_field_bytes {
                budget.mark_limit(
                    LimitKind::FieldBytes,
                    budget.limits().max_field_bytes,
                    estimated_bytes,
                    binary_bytes,
                );
                result.complete = false;
                break;
            }
            if binary_bytes.saturating_add(estimated_bytes) > budget.limits().max_payload_bytes {
                budget.mark_limit(
                    LimitKind::PayloadBytes,
                    budget.limits().max_payload_bytes,
                    binary_bytes.saturating_add(estimated_bytes),
                    binary_bytes,
                );
                result.complete = false;
                break;
            }
            if budget.checkpoint(estimated_bytes.max(1)).is_err() {
                result.complete = false;
                break;
            }

            match decode_base64(value) {
                Ok(bytes) => {
                    binary_bytes = binary_bytes.saturating_add(bytes.len());
                    note = language
                        .text("二进制值已隐藏", "Binary value hidden")
                        .to_owned();
                    display_value = if sensitive {
                        language
                            .text("敏感值已隐藏", "Sensitive value hidden")
                            .to_owned()
                    } else {
                        format!(
                            "{} {} · {}",
                            bytes.len(),
                            language.text("字节", "bytes"),
                            language.text("值已隐藏", "value hidden")
                        )
                    };
                }
                Err(()) => {
                    note = language.text("Base64 无效", "Invalid Base64").to_owned();
                    display_value = language
                        .text("Base64 无效；值已隐藏", "Invalid Base64; value hidden")
                        .to_owned();
                    if !push_issue(
                        &mut result,
                        line_number,
                        language.text(
                            "二进制 metadata 的 Base64 无效",
                            "Invalid Base64 in binary metadata",
                        ),
                        budget,
                    ) {
                        break;
                    }
                }
            }
        } else if normalized_name == "grpc-message" {
            match percent_decode(value) {
                Ok(decoded) => {
                    note = language
                        .text("grpc-message 已解码", "grpc-message decoded")
                        .to_owned();
                    display_value = decoded;
                }
                Err(()) => {
                    note = language
                        .text("百分号编码无效", "Invalid percent encoding")
                        .to_owned();
                    display_value = language
                        .text("编码无效；值已隐藏", "Invalid encoding; value hidden")
                        .to_owned();
                    if !push_issue(
                        &mut result,
                        line_number,
                        language.text(
                            "grpc-message 百分号编码无效",
                            "Invalid percent encoding in grpc-message",
                        ),
                        budget,
                    ) {
                        break;
                    }
                }
            }
        } else if sensitive {
            note = language
                .text("敏感值已隐藏", "Sensitive value hidden")
                .to_owned();
            display_value = note.clone();
        } else {
            display_value = value.to_owned();
        }

        if !push_field(
            &mut result,
            source,
            original_name,
            normalized_name,
            display_value,
            note,
            &mut occurrences,
            language,
            budget,
        ) {
            break;
        }
        if is_grpc_status && source == MetadataSource::Trailers {
            grpc_status_values.push(value.to_owned());
        }
        if is_http_status && let Some(code) = http_status_code(value) {
            result.http_statuses.push(code);
        } else if is_http_status
            && !push_issue(
                &mut result,
                line_number,
                language.text("HTTP status 格式无效", "Invalid HTTP status"),
                budget,
            )
        {
            break;
        }
    }

    result.grpc_status = match grpc_status_values.as_slice() {
        [] => GrpcStatus::Missing,
        [value] => parse_grpc_status(value),
        values => GrpcStatus::Multiple(values.len()),
    };
    result.limit = budget.report();
    result.complete &= result.limit.is_none();
    result.decoded_binary_bytes = binary_bytes;
    result
}

fn limited(mut result: MetadataInspection, report: LimitReport) -> MetadataInspection {
    result.complete = false;
    result.limit = Some(report);
    result
}

fn reserve_field(result: &mut MetadataInspection, budget: &mut ResourceBudget) -> bool {
    if budget
        .reserve_field()
        .and_then(|()| budget.checkpoint(1))
        .is_err()
    {
        result.complete = false;
        false
    } else {
        true
    }
}

#[allow(clippy::too_many_arguments)]
fn push_field(
    result: &mut MetadataInspection,
    source: MetadataSource,
    name: String,
    normalized_name: String,
    value: String,
    note: String,
    occurrences: &mut HashMap<(MetadataSource, String), usize>,
    language: Language,
    budget: &mut ResourceBudget,
) -> bool {
    let key = (source, normalized_name);
    let occurrence = occurrences.entry(key).or_default();
    *occurrence += 1;
    let estimated_chars = name.len() + value.len() + note.len() + source.label(language).len() + 32;
    if budget.reserve_row(estimated_chars).is_err() {
        result.complete = false;
        return false;
    }
    result.fields.push(MetadataField {
        source,
        name,
        occurrence: *occurrence,
        value,
        note,
    });
    true
}

fn push_issue(
    result: &mut MetadataInspection,
    line: usize,
    description: &str,
    budget: &mut ResourceBudget,
) -> bool {
    if budget.reserve_row(description.len() + 24).is_err() {
        result.complete = false;
        return false;
    }
    result.issues.push(MetadataIssue {
        line,
        description: description.to_owned(),
    });
    true
}

fn section_heading(line: &str) -> Option<Section> {
    let normalized = line
        .trim()
        .trim_end_matches(':')
        .trim()
        .to_ascii_lowercase();
    match normalized.as_str() {
        "headers" | "http headers" | "response headers" | "response headers received" => {
            Some(Section::Headers)
        }
        "trailers" | "grpc trailers" | "response trailers" | "response trailers received" => {
            Some(Section::Trailers)
        }
        "response contents"
        | "response body"
        | "request contents"
        | "request metadata to send"
        | "resolved method descriptor" => Some(Section::Ignore),
        _ => None,
    }
}

fn is_grpcurl_preamble(line: &str) -> bool {
    let normalized = line.trim().to_ascii_lowercase();
    normalized == "(empty)" || normalized == "(no response)"
}

fn section_source(section: Section) -> MetadataSource {
    match section {
        Section::Headers => MetadataSource::Headers,
        Section::Trailers | Section::Ignore => MetadataSource::Trailers,
    }
}

fn http_status_line(line: &str) -> Option<String> {
    let lower = line.to_ascii_lowercase();
    if !lower.starts_with("http/") {
        return None;
    }
    line.split_whitespace().nth(1).and_then(http_status_code)
}

fn explicit_http_status(line: &str) -> Option<&str> {
    let (name, value) = line.split_once(':')?;
    name.trim()
        .eq_ignore_ascii_case("http status")
        .then_some(value.trim())
}

fn http_status_code(value: &str) -> Option<String> {
    let code = value.split_whitespace().next()?;
    code.parse::<u16>()
        .is_ok_and(|status| (100..=599).contains(&status))
        .then(|| code.to_owned())
}

fn split_header(line: &str) -> Option<(String, &str)> {
    if let Some(pseudo_header) = line.strip_prefix(':') {
        let (name, value) = pseudo_header.split_once(':')?;
        Some((format!(":{name}"), value))
    } else {
        let (name, value) = line.split_once(':')?;
        Some((name.trim().to_owned(), value))
    }
}

fn valid_header_name(name: &str) -> bool {
    if name == ":status" {
        return true;
    }
    !name.is_empty()
        && name.len() <= 128
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte))
}

fn is_sensitive_name(name: &str) -> bool {
    matches!(
        name,
        "authorization" | "proxy-authorization" | "www-authenticate" | "cookie" | "set-cookie"
    ) || [
        "auth",
        "token",
        "secret",
        "password",
        "credential",
        "session",
        "certificate",
        "private-key",
        "api-key",
        "api_key",
    ]
    .iter()
    .any(|sensitive_part| name.contains(sensitive_part))
}

fn estimate_base64_decoded_len(value: &str) -> usize {
    let unpadded_length = value.trim_end_matches('=').len();
    let groups = unpadded_length / 4;
    let remainder = unpadded_length % 4;
    groups.saturating_mul(3).saturating_add(match remainder {
        2 => 1,
        3 => 2,
        1 => 1,
        _ => 0,
    })
}

fn decode_base64(value: &str) -> Result<Vec<u8>, ()> {
    STANDARD
        .decode(value)
        .or_else(|_| STANDARD_NO_PAD.decode(value))
        .or_else(|_| URL_SAFE.decode(value))
        .or_else(|_| URL_SAFE_NO_PAD.decode(value))
        .map_err(|_| ())
}

fn percent_decode(value: &str) -> Result<String, ()> {
    let input = value.as_bytes();
    let mut decoded = Vec::with_capacity(input.len());
    let mut index = 0;
    while index < input.len() {
        if input[index] == b'%' {
            if index + 2 >= input.len() {
                return Err(());
            }
            let high = hex_value(input[index + 1]).ok_or(())?;
            let low = hex_value(input[index + 2]).ok_or(())?;
            decoded.push((high << 4) | low);
            index += 3;
        } else {
            decoded.push(input[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).map_err(|_| ())
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn parse_grpc_status(value: &str) -> GrpcStatus {
    let trimmed = value.trim();
    if let Ok(code) = trimmed.parse::<u8>()
        && let Some(name) = grpc_status_name(code)
    {
        return GrpcStatus::Known { code, name };
    }
    let normalized = trimmed.to_ascii_uppercase().replace('-', "_");
    for code in 0..=16 {
        if grpc_status_name(code).is_some_and(|name| name == normalized) {
            return GrpcStatus::Known {
                code,
                name: grpc_status_name(code).unwrap_or("UNKNOWN"),
            };
        }
    }
    GrpcStatus::Unknown(trimmed.to_owned())
}

fn grpc_status_name(code: u8) -> Option<&'static str> {
    Some(match code {
        0 => "OK",
        1 => "CANCELLED",
        2 => "UNKNOWN",
        3 => "INVALID_ARGUMENT",
        4 => "DEADLINE_EXCEEDED",
        5 => "NOT_FOUND",
        6 => "ALREADY_EXISTS",
        7 => "PERMISSION_DENIED",
        8 => "RESOURCE_EXHAUSTED",
        9 => "FAILED_PRECONDITION",
        10 => "ABORTED",
        11 => "OUT_OF_RANGE",
        12 => "UNIMPLEMENTED",
        13 => "INTERNAL",
        14 => "UNAVAILABLE",
        15 => "DATA_LOSS",
        16 => "UNAUTHENTICATED",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::field_reassign_with_default)]

    use super::*;
    use crate::pb::limits::ResourceLimits;

    fn inspect(input: &str) -> MetadataInspection {
        inspect_with_budget(input, Language::English, &mut ResourceBudget::unbounded())
    }

    #[test]
    fn separates_http_status_from_grpc_status_and_decodes_message() {
        let result = inspect(
            "HTTP/2 200 OK\ncontent-type: application/grpc\n\ngrpc-status: 14\ngrpc-message: upstream%20unavailable",
        );
        assert_eq!(result.http_statuses, ["200"]);
        assert_eq!(
            result.grpc_status,
            GrpcStatus::Known {
                code: 14,
                name: "UNAVAILABLE"
            }
        );
        assert!(result.fields.iter().any(|field| {
            field.name == "grpc-message" && field.value == "upstream unavailable"
        }));
        assert!(result.fields.iter().any(|field| {
            field.name == "grpc-status" && field.source == MetadataSource::Trailers
        }));
    }

    #[test]
    fn missing_unknown_and_duplicate_grpc_status_are_not_success() {
        let missing = inspect("HTTP status: 200\ncontent-type: application/grpc");
        assert_eq!(missing.grpc_status, GrpcStatus::Missing);
        assert!(
            missing
                .grpc_status
                .label(Language::English)
                .contains("not assumed successful")
        );

        assert_eq!(missing.http_statuses, ["200"]);
        assert!(missing.issues.is_empty());

        let unknown = inspect("grpc-status: 99");
        assert_eq!(unknown.grpc_status, GrpcStatus::Unknown("99".to_owned()));

        let duplicate = inspect("grpc-status: 0\ngrpc-status: 14");
        assert_eq!(duplicate.grpc_status, GrpcStatus::Multiple(2));
        assert_eq!(duplicate.fields[1].occurrence, 2);
    }

    #[test]
    fn masks_sensitive_values_and_never_displays_binary_bytes() {
        let result = inspect(
            "authorization: Bearer private-token\ncookie: session=private-cookie\nx-secret: private-secret\nwww-authenticate: Basic private-challenge\nx-data-bin: c2VjcmV0",
        );
        let rendered = result
            .fields
            .iter()
            .map(|field| field.value.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        assert!(!rendered.contains("private-token"));
        assert!(!rendered.contains("private-cookie"));
        assert!(!rendered.contains("private-secret"));
        assert!(!rendered.contains("private-challenge"));
        assert!(!rendered.contains("secret"));
        assert!(
            result
                .fields
                .iter()
                .all(|field| field.value.contains("hidden"))
        );
        assert_eq!(result.decoded_binary_bytes, 6);
    }

    #[test]
    fn status_summary_only_uses_rows_that_fit_the_output_budget() {
        let mut limits = ResourceLimits::default();
        limits.max_rows = 1;
        limits.max_duration = None;
        let mut budget = ResourceBudget::new(limits);
        let result = inspect_with_budget(
            "grpc-status: 14\ngrpc-status: 0",
            Language::English,
            &mut budget,
        );
        assert!(!result.complete);
        assert_eq!(result.fields.len(), 1);
        assert_eq!(
            result.grpc_status,
            GrpcStatus::Known {
                code: 14,
                name: "UNAVAILABLE"
            }
        );
    }

    #[test]
    fn invalid_percent_and_base64_encodings_are_issues_not_valid_values() {
        let result = inspect("grpc-message: bad%2\nx-data-bin: %%%");
        assert_eq!(result.issues.len(), 2);
        assert!(result.fields[0].value.contains("Invalid encoding"));
        assert!(result.fields[1].value.contains("Invalid Base64"));
        assert!(!result.fields[0].value.contains("bad%2"));
        assert!(!result.fields[1].value.contains("%%%"));
    }

    #[test]
    fn reports_partial_results_when_metadata_field_budget_is_exhausted() {
        let mut limits = ResourceLimits::default();
        limits.max_fields = 1;
        limits.max_duration = None;
        let mut budget = ResourceBudget::new(limits);
        let result = inspect_with_budget(
            "content-type: application/grpc\ngrpc-status: 14",
            Language::English,
            &mut budget,
        );
        assert!(!result.complete);
        assert_eq!(result.fields.len(), 1);
        assert_eq!(result.limit.unwrap().kind, LimitKind::FieldCount);
    }

    #[test]
    fn stops_at_the_metadata_line_budget_and_ignores_blank_lines() {
        let mut limits = ResourceLimits::default();
        limits.max_metadata_lines = 1;
        limits.max_duration = None;
        let mut budget = ResourceBudget::new(limits);
        let result = inspect_with_budget(
            "content-type: application/grpc\n\ngrpc-status: 14",
            Language::English,
            &mut budget,
        );
        assert!(!result.complete);
        assert_eq!(result.fields.len(), 1);
        assert_eq!(result.limit.unwrap().kind, LimitKind::MetadataLines);

        let mut limits = ResourceLimits::default();
        limits.max_metadata_lines = 1;
        limits.max_duration = None;
        let mut budget = ResourceBudget::new(limits);
        let result = inspect_with_budget(
            "content-type: application/grpc\n\n",
            Language::English,
            &mut budget,
        );
        assert!(result.complete);
        assert!(result.limit.is_none());
    }
}
