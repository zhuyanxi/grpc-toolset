//! gRPC 长度前缀分帧。
//!
//! gRPC over HTTP/2 的每个消息前面有 5 字节前缀：
//! `1 字节压缩标志 + 4 字节大端长度`，其后是 Message-Encoding 指定的压缩载荷
//! （处理 `identity` 帧；gzip 帧须显式选择算法并受解压资源预算限制）。

use std::io::Read;

use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD},
};

use crate::{
    i18n::Language,
    pb::limits::{LimitReport, ResourceBudget},
};

/// 一个 gRPC 消息帧。
#[derive(Debug, Clone)]
pub struct Frame {
    pub index: usize,
    /// 帧在原始字节流中的起始偏移。
    pub offset: usize,
    /// 压缩标志位（0 = identity，1 = 已压缩）。
    pub compressed: bool,
    /// Whether this gRPC-Web frame contains trailers rather than protobuf data.
    pub is_trailer: bool,
    /// 头部声明的长度。
    pub declared_len: u32,
    pub payload: Vec<u8>,
    /// 帧被截断或长度不匹配时的说明。
    pub problem: Option<String>,
}

/// 猜测字节流是否为 gRPC 分帧格式。
///
/// 判据：至少 5 字节、首字节为 0 或 1、后续 4 字节大端长度恰好等于剩余字节数。
pub fn looks_framed(bytes: &[u8]) -> bool {
    if bytes.len() < 5 {
        return false;
    }
    if !matches!(bytes[0], 0 | 1) {
        return false;
    }

    let declared = u32::from_be_bytes([bytes[1], bytes[2], bytes[3], bytes[4]]) as usize;
    declared == bytes.len() - 5
}

/// 按 gRPC 分帧解析字节流。
///
/// 始终返回至少一个帧：即使输入并非合法分帧，也会把整段作为一帧返回并附带说明，
/// 方便用户在“分帧”与“裸消息”两种视角间切换。
#[allow(dead_code)]
pub fn parse_frames(bytes: &[u8], language: Language) -> Vec<Frame> {
    let mut budget = ResourceBudget::unbounded();
    parse_frames_with_budget(bytes, language, &mut budget).frames
}

pub struct FrameParseResult {
    pub frames: Vec<Frame>,
    pub limit: Option<LimitReport>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrailerHeader {
    pub name: String,
    pub value_bytes: usize,
}

pub struct TrailerParseResult {
    pub headers: Vec<TrailerHeader>,
    pub problem: Option<String>,
    pub limit: Option<LimitReport>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum GzipError {
    InvalidData,
    Limit(LimitReport),
}

impl GzipError {
    pub fn message(&self, language: Language) -> String {
        match self {
            Self::InvalidData => language
                .text(
                    "gzip 数据无效、损坏或不完整，无法解压。",
                    "The gzip data is invalid, corrupt, or incomplete and could not be decompressed.",
                )
                .to_owned(),
            Self::Limit(report) => report.message(language),
        }
    }

    pub fn limit(&self) -> Option<LimitReport> {
        match self {
            Self::InvalidData => None,
            Self::Limit(report) => Some(*report),
        }
    }
}

/// 解压单帧 gzip 消息，并在逐块读取时遵守共享输出、膨胀比和时间预算。
pub fn decompress_gzip_with_budget(
    bytes: &[u8],
    budget: &mut ResourceBudget,
) -> Result<Vec<u8>, GzipError> {
    let mut decoder = flate2::read::MultiGzDecoder::new(bytes);
    let mut output = Vec::new();
    let mut chunk = [0u8; 8192];

    loop {
        budget.checkpoint(1).map_err(GzipError::Limit)?;
        let remaining = budget.decompressed_bytes_remaining(bytes.len(), output.len());
        let read_capacity = remaining.saturating_add(1).min(chunk.len()).max(1);
        let count = decoder
            .read(&mut chunk[..read_capacity])
            .map_err(|_| GzipError::InvalidData)?;
        budget.checkpoint(1).map_err(GzipError::Limit)?;
        if count == 0 {
            break;
        }

        budget
            .reserve_decompressed_bytes(bytes.len(), output.len(), count)
            .map_err(GzipError::Limit)?;
        output.extend_from_slice(&chunk[..count]);
    }

    Ok(output)
}

/// Decode a gRPC-Web text body, including independently padded base64 chunks.
pub fn decode_grpc_web_text_with_budget(
    input: &str,
    language: Language,
    budget: &mut ResourceBudget,
) -> Result<Vec<u8>, String> {
    budget
        .check_input_chars(input.chars().count())
        .map_err(|report| report.message(language))?;

    let encoded: Vec<u8> = input
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    let mut output = Vec::new();
    let mut start = 0;

    while start < encoded.len() {
        let padding_start = encoded[start..]
            .iter()
            .position(|byte| *byte == b'=')
            .map(|offset| start + offset);
        let end = if let Some(padding_start) = padding_start {
            let mut end = padding_start;
            while end < encoded.len() && encoded[end] == b'=' {
                end += 1;
            }
            end
        } else {
            encoded.len()
        };
        let chunk = &encoded[start..end];
        if chunk.is_empty() {
            return Err(language
                .text(
                    "gRPC-Web Text 包含无效的 base64 padding。",
                    "The gRPC-Web Text body contains invalid base64 padding.",
                )
                .to_owned());
        }

        let padded = chunk.contains(&b'=');
        let expected_len = if padded {
            if !chunk.len().is_multiple_of(4) {
                return Err(invalid_grpc_web_text(language));
            }
            let padding = chunk.iter().rev().take_while(|byte| **byte == b'=').count();
            (chunk.len() / 4).saturating_mul(3).saturating_sub(padding)
        } else {
            match chunk.len() % 4 {
                1 => return Err(invalid_grpc_web_text(language)),
                remainder => (chunk.len() / 4)
                    .saturating_mul(3)
                    .saturating_add(remainder.saturating_mul(3) / 4),
            }
        };
        let total_expected = output.len().saturating_add(expected_len);
        budget
            .check_payload_bytes(total_expected)
            .map_err(|report| report.message(language))?;
        budget
            .checkpoint(chunk.len())
            .map_err(|report| report.message(language))?;

        let decoded = if padded {
            STANDARD.decode(chunk)
        } else {
            STANDARD_NO_PAD.decode(chunk)
        }
        .map_err(|_| invalid_grpc_web_text(language))?;
        if decoded.len() != expected_len {
            return Err(invalid_grpc_web_text(language));
        }
        output.extend_from_slice(&decoded);
        start = end;
    }

    Ok(output)
}

fn invalid_grpc_web_text(language: Language) -> String {
    language
        .text(
            "gRPC-Web Text 不是合法的 base64 响应体。",
            "The gRPC-Web Text body is not a valid base64 response body.",
        )
        .to_owned()
}

pub fn parse_trailer_headers_with_budget(
    bytes: &[u8],
    language: Language,
    budget: &mut ResourceBudget,
) -> TrailerParseResult {
    let allowed = budget.reserve_trailer_bytes(bytes.len());
    let mut headers = Vec::new();
    let mut limit = if allowed < bytes.len() {
        budget.report()
    } else {
        None
    };
    let mut problem = limit.map(|report| report.message(language));
    let parse_len = if allowed < bytes.len() {
        bytes[..allowed]
            .iter()
            .rposition(|byte| *byte == b'\n')
            .map_or(0, |index| index + 1)
    } else {
        allowed
    };

    for raw_line in bytes[..parse_len].split(|byte| *byte == b'\n') {
        let line = raw_line.strip_suffix(b"\r").unwrap_or(raw_line);
        if line.is_empty() {
            continue;
        }
        if let Err(report) = budget.checkpoint(1) {
            problem = Some(report.message(language));
            limit = Some(report);
            break;
        }
        if let Err(report) = budget.reserve_trailer_line() {
            problem = Some(report.message(language));
            limit = Some(report);
            break;
        }

        let Some(separator) = line.iter().position(|byte| *byte == b':') else {
            problem = Some(invalid_trailer_line(language));
            break;
        };
        let name = &line[..separator];
        if name.is_empty()
            || name.len() > 128
            || !name.iter().all(|byte| is_header_name_byte(*byte))
        {
            problem = Some(invalid_trailer_line(language));
            break;
        }

        let value = &line[separator + 1..];
        if value
            .iter()
            .any(|byte| (*byte < b' ' && *byte != b'\t') || *byte == 0x7f)
        {
            problem = Some(invalid_trailer_line(language));
            break;
        }
        let value_start = value
            .iter()
            .position(|byte| *byte != b' ' && *byte != b'\t')
            .unwrap_or(value.len());
        let value_end = value
            .iter()
            .rposition(|byte| *byte != b' ' && *byte != b'\t')
            .map_or(value_start, |index| index + 1);
        headers.push(TrailerHeader {
            name: name
                .iter()
                .map(u8::to_ascii_lowercase)
                .map(char::from)
                .collect(),
            value_bytes: value_end.saturating_sub(value_start),
        });
    }

    TrailerParseResult {
        headers,
        problem,
        limit,
    }
}

fn is_header_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte)
}

fn invalid_trailer_line(language: Language) -> String {
    language
        .text(
            "gRPC-Web trailer 格式无效；只显示已验证的字段名。",
            "The gRPC-Web trailer format is invalid; only validated header names are shown.",
        )
        .to_owned()
}

pub fn parse_frames_with_budget(
    bytes: &[u8],
    language: Language,
    budget: &mut ResourceBudget,
) -> FrameParseResult {
    parse_frames_with_protocol(bytes, language, budget, false)
}

pub fn parse_grpc_web_frames_with_budget(
    bytes: &[u8],
    language: Language,
    budget: &mut ResourceBudget,
) -> FrameParseResult {
    parse_frames_with_protocol(bytes, language, budget, true)
}

fn parse_frames_with_protocol(
    bytes: &[u8],
    language: Language,
    budget: &mut ResourceBudget,
    grpc_web: bool,
) -> FrameParseResult {
    if budget.check_payload_bytes(bytes.len()).is_err() {
        return FrameParseResult {
            frames: Vec::new(),
            limit: budget.report(),
        };
    }

    let mut frames = Vec::new();
    let mut pos = 0;

    while pos + 5 <= bytes.len() {
        if budget.checkpoint(1).is_err() || budget.reserve_frame().is_err() {
            return FrameParseResult {
                frames,
                limit: budget.report(),
            };
        }

        let flag = bytes[pos];
        let is_trailer = grpc_web && matches!(flag, 0x80 | 0x81);
        let compressed = if is_trailer { flag & 1 == 1 } else { flag == 1 };
        let declared_len = u32::from_be_bytes([
            bytes[pos + 1],
            bytes[pos + 2],
            bytes[pos + 3],
            bytes[pos + 4],
        ]);

        let start = pos + 5;
        let available = bytes.len() - start;
        let want = declared_len as usize;

        let problem = if want > available {
            Some(format!(
                "{} {want} {}, {} {available} {}, {}",
                language.text("声明长度", "Declared length"),
                language.text("字节", "bytes"),
                language.text("但实际只有", "but only"),
                language.text("字节", "bytes available"),
                language.text("载荷被截断", "payload truncated")
            ))
        } else if if grpc_web {
            !matches!(flag, 0x00 | 0x01 | 0x80 | 0x81)
        } else {
            !matches!(flag, 0x00 | 0x01)
        } {
            Some(format!(
                "{} {flag:#04x}; {}",
                language.text("压缩标志位为", "Compression flag is"),
                if grpc_web {
                    language.text(
                        "不是合法的 gRPC-Web 数据帧或 trailer 标志",
                        "expected a valid gRPC-Web data or trailer flag",
                    )
                } else {
                    language.text("不是合法的 0 或 1", "expected 0 or 1")
                }
            ))
        } else if is_trailer && compressed {
            Some(
                language
                    .text(
                        "压缩的 gRPC-Web trailer 帧不受支持。",
                        "Compressed gRPC-Web trailer frames are not supported.",
                    )
                    .to_owned(),
            )
        } else {
            None
        };

        let end = (start + want).min(bytes.len());
        frames.push(Frame {
            index: frames.len(),
            offset: pos,
            compressed,
            is_trailer,
            declared_len,
            payload: bytes[start..end].to_vec(),
            problem: problem.clone(),
        });

        if problem.is_some() {
            return FrameParseResult {
                frames,
                limit: budget.report(),
            };
        }

        pos = end;
    }

    if frames.is_empty() {
        frames.push(Frame {
            index: 0,
            offset: 0,
            compressed: false,
            is_trailer: false,
            declared_len: bytes.len() as u32,
            payload: bytes.to_vec(),
            problem: Some(
                language
                    .text(
                        "不足 5 字节，无法按 gRPC 帧解析，已按裸消息处理",
                        "Fewer than 5 bytes; unable to parse gRPC framing, so the input is treated as a raw message",
                    )
                    .to_owned(),
            ),
        });
    } else if pos < bytes.len() {
        // 尾部残留不足一个帧头。
        frames.push(Frame {
            index: frames.len(),
            offset: pos,
            compressed: false,
            is_trailer: false,
            declared_len: 0,
            payload: bytes[pos..].to_vec(),
            problem: Some(format!(
                "{} {} {}, {}",
                language.text("尾部还有", "The tail contains"),
                bytes.len() - pos,
                language.text("字节", "bytes"),
                language.text(
                    "不足一个完整的 5 字节帧头",
                    "which is less than a complete 5-byte frame header"
                )
            )),
        });
    }

    FrameParseResult {
        frames,
        limit: budget.report(),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::field_reassign_with_default)]

    use super::*;
    use crate::pb::limits::{LimitKind, ResourceLimits};
    use flate2::{Compression, write::GzEncoder};
    use std::io::Write;

    fn gzip(bytes: &[u8]) -> Vec<u8> {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(bytes).expect("write gzip input");
        encoder.finish().expect("finish gzip stream")
    }

    fn grpc_web_frame(flag: u8, payload: &[u8]) -> Vec<u8> {
        let mut frame = Vec::with_capacity(payload.len() + 5);
        frame.push(flag);
        frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        frame.extend_from_slice(payload);
        frame
    }

    #[test]
    fn parses_grpc_web_data_and_trailer_flags_separately() {
        let data = grpc_web_frame(0x00, b"\x0a\x01x");
        let trailer = grpc_web_frame(0x80, b"grpc-status: 0\r\n");
        let bytes = [data, trailer].concat();
        let mut budget = ResourceBudget::default();

        let parsed = parse_grpc_web_frames_with_budget(&bytes, Language::English, &mut budget);

        assert_eq!(parsed.frames.len(), 2);
        assert!(!parsed.frames[0].is_trailer);
        assert!(!parsed.frames[0].compressed);
        assert!(parsed.frames[1].is_trailer);
        assert!(!parsed.frames[1].compressed);
        assert!(parsed.frames.iter().all(|frame| frame.problem.is_none()));
    }

    #[test]
    fn rejects_compressed_trailers_and_reserved_flags() {
        for flag in [0x81, 0x02, 0x82] {
            let bytes = grpc_web_frame(flag, b"grpc-status: 0\r\n");
            let mut budget = ResourceBudget::default();
            let parsed = parse_grpc_web_frames_with_budget(&bytes, Language::English, &mut budget);
            assert!(parsed.frames[0].problem.is_some(), "flag {flag:#04x}");
        }
    }

    #[test]
    fn decodes_independently_padded_grpc_web_text_chunks() {
        let binary = [
            grpc_web_frame(0x00, b"\x0a\x01x"),
            grpc_web_frame(0x80, b"grpc-status: 0\r\n"),
        ]
        .concat();
        let text = binary
            .chunks(5)
            .map(|chunk| STANDARD.encode(chunk))
            .collect::<String>();
        let mut budget = ResourceBudget::default();

        let decoded = decode_grpc_web_text_with_budget(&text, Language::English, &mut budget)
            .expect("each padded base64 chunk should decode independently");

        assert_eq!(decoded, binary);
    }

    #[test]
    fn rejects_invalid_grpc_web_text_base64() {
        let mut budget = ResourceBudget::default();
        let error = decode_grpc_web_text_with_budget("abcde=", Language::English, &mut budget)
            .expect_err("invalid base64 should fail");

        assert!(error.contains("valid base64"));
    }

    #[test]
    fn trailer_overview_keeps_names_and_lengths_but_not_values() {
        let mut budget = ResourceBudget::default();
        let parsed = parse_trailer_headers_with_budget(
            b"grpc-status: 0\r\nauthorization: Bearer secret\r\n",
            Language::English,
            &mut budget,
        );

        assert_eq!(parsed.headers.len(), 2);
        assert_eq!(parsed.headers[0].name, "grpc-status");
        assert_eq!(parsed.headers[0].value_bytes, 1);
        assert_eq!(parsed.headers[1].name, "authorization");
        assert_eq!(parsed.headers[1].value_bytes, 13);
        assert!(parsed.problem.is_none());
    }

    #[test]
    fn caps_trailer_bytes_and_lines() {
        let mut limits = ResourceLimits::default();
        limits.max_trailer_bytes = 128;
        limits.max_trailer_lines = 1;
        limits.max_duration = None;
        let mut budget = ResourceBudget::new(limits);
        let parsed = parse_trailer_headers_with_budget(
            b"first: a\r\nsecond: b\r\nthird: c\r\n",
            Language::English,
            &mut budget,
        );

        assert_eq!(parsed.headers.len(), 1);
        assert!(
            parsed
                .problem
                .as_deref()
                .is_some_and(|problem| problem.contains("trailer line count"))
        );
        assert_eq!(
            budget.report().expect("trailer line limit").kind,
            LimitKind::TrailerLines
        );

        let mut limits = ResourceLimits::default();
        limits.max_trailer_bytes = 4;
        limits.max_duration = None;
        let mut budget = ResourceBudget::new(limits);
        let parsed = parse_trailer_headers_with_budget(
            b"grpc-status: 0\r\n",
            Language::English,
            &mut budget,
        );
        assert!(
            parsed
                .problem
                .as_deref()
                .is_some_and(|problem| problem.contains("trailer bytes"))
        );
        assert_eq!(
            budget.report().expect("trailer byte limit").kind,
            LimitKind::TrailerBytes
        );
    }

    #[test]
    fn malformed_trailers_do_not_expose_raw_lines() {
        let mut budget = ResourceBudget::default();
        let parsed = parse_trailer_headers_with_budget(
            b"secret-token-without-colon\r\n",
            Language::English,
            &mut budget,
        );

        let problem = parsed.problem.expect("malformed line should be rejected");
        assert!(problem.contains("format is invalid"));
        assert!(!problem.contains("secret-token"));
    }

    #[test]
    fn limits_the_number_of_frames() {
        let bytes = vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let mut limits = ResourceLimits::default();
        limits.max_frames = 1;
        limits.max_duration = None;
        let mut budget = ResourceBudget::new(limits);

        let parsed = parse_frames_with_budget(&bytes, Language::English, &mut budget);

        assert_eq!(parsed.frames.len(), 1);
        assert_eq!(
            parsed.limit.expect("frame limit").kind,
            LimitKind::FrameCount
        );
    }

    #[test]
    fn decompresses_gzip_payload() {
        let expected = b"\x0a\x05hello";
        let compressed = gzip(expected);
        let mut limits = ResourceLimits::default();
        limits.max_duration = None;
        let mut budget = ResourceBudget::new(limits);

        let decoded =
            decompress_gzip_with_budget(&compressed, &mut budget).expect("valid gzip payload");

        assert_eq!(decoded, expected);
        assert!(!budget.is_limited());
    }

    #[test]
    fn rejects_corrupt_gzip_payload() {
        let mut compressed = gzip(b"payload");
        let last = compressed.last_mut().expect("gzip trailer");
        *last ^= 0xff;
        let mut limits = ResourceLimits::default();
        limits.max_duration = None;
        let mut budget = ResourceBudget::new(limits);

        let error =
            decompress_gzip_with_budget(&compressed, &mut budget).expect_err("corrupt checksum");

        assert_eq!(error, GzipError::InvalidData);
    }

    #[test]
    fn caps_total_decompressed_bytes_across_frames() {
        let compressed = gzip(b"123456");
        let mut limits = ResourceLimits::default();
        limits.max_decompressed_bytes = 10;
        limits.max_decompression_ratio = usize::MAX;
        limits.max_duration = None;
        let mut budget = ResourceBudget::new(limits);

        decompress_gzip_with_budget(&compressed, &mut budget).expect("first frame");
        let error = decompress_gzip_with_budget(&compressed, &mut budget)
            .expect_err("second frame exceeds shared budget");

        assert_eq!(
            error.limit().expect("decompressed-byte limit").kind,
            LimitKind::DecompressedBytes
        );
        assert_eq!(error.limit().expect("decompressed-byte limit").processed, 6);
    }

    #[test]
    fn caps_per_frame_decompression_ratio() {
        let compressed = gzip(&[b'x'; 64]);
        let mut limits = ResourceLimits::default();
        limits.max_decompressed_bytes = usize::MAX;
        limits.max_decompression_ratio = 1;
        limits.max_duration = None;
        let mut budget = ResourceBudget::new(limits);

        let error = decompress_gzip_with_budget(&compressed, &mut budget)
            .expect_err("expansion ratio should be limited");

        let report = error.limit().expect("ratio limit");
        assert_eq!(report.kind, LimitKind::DecompressedBytes);
        assert_eq!(report.limit, compressed.len());
    }
}
