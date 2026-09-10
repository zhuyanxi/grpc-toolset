//! gRPC 长度前缀分帧。
//!
//! gRPC over HTTP/2 的每个消息前面有 5 字节前缀：
//! `1 字节压缩标志 + 4 字节大端长度`，其后是 Message-Encoding 指定的压缩载荷
//! （本工具只处理未压缩的 `identity` 帧，压缩帧会提示但不解压）。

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

impl Frame {
    pub fn ok(&self) -> bool {
        self.problem.is_none()
    }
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
pub fn parse_frames(bytes: &[u8]) -> Vec<Frame> {
    let mut frames = Vec::new();
    let mut pos = 0;

    while pos + 5 <= bytes.len() {
        let flag = bytes[pos];
        let declared_len =
            u32::from_be_bytes([bytes[pos + 1], bytes[pos + 2], bytes[pos + 3], bytes[pos + 4]]);

        let start = pos + 5;
        let available = bytes.len() - start;
        let want = declared_len as usize;

        let problem = if want > available {
            Some(format!(
                "声明长度 {want} 字节，但实际只有 {available} 字节，载荷被截断"
            ))
        } else if !matches!(flag, 0 | 1) {
            Some(format!("压缩标志位为 {flag:#04x}，不是合法的 0 或 1"))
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
            return frames;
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
            problem: Some("不足 5 字节，无法按 gRPC 帧解析，已按裸消息处理".to_owned()),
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
                "尾部还有 {} 字节，不足一个完整的 5 字节帧头",
                bytes.len() - pos
            )),
        });
    }

    frames
}
