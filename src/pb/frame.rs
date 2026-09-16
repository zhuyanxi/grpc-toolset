//! gRPC 长度前缀分帧。
//!
//! gRPC over HTTP/2 的每个消息前面有 5 字节前缀：
//! `1 字节压缩标志 + 4 字节大端长度`，其后是 Message-Encoding 指定的压缩载荷
//! （本工具只处理未压缩的 `identity` 帧，压缩帧会提示但不解压）。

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

pub fn parse_frames_with_budget(
    bytes: &[u8],
    language: Language,
    budget: &mut ResourceBudget,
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
        } else if !matches!(flag, 0 | 1) {
            Some(format!(
                "{} {flag:#04x}; {}",
                language.text("压缩标志位为", "Compression flag is"),
                language.text("不是合法的 0 或 1", "expected 0 or 1")
            ))
        } else {
            None
        };

        let end = (start + want).min(bytes.len());
        frames.push(Frame {
            index: frames.len(),
            offset: pos,
            compressed: flag == 1,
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
    use super::*;
    use crate::pb::limits::{LimitKind, ResourceLimits};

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
}
