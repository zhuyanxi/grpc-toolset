//! protobuf / gRPC 载荷的解析内核。
//!
//! 三个层次：
//! - [`codec`]：把用户粘贴的 hex / base64 文本还原成字节。
//! - [`frame`]：gRPC 长度前缀分帧。
//! - [`wire`]：无 schema 的线格式解析（启发式推断字段类型）。
//! - [`schema`]：基于 `.proto` 源码的动态反射编解码。

pub mod codec;
pub mod diff;
pub mod frame;
pub mod limits;
pub mod metadata;
pub mod schema;
pub mod schema_diff;
pub mod wire;

/// 一个字段的候选解释，用于在界面上并列展示多种解码可能。
#[derive(Debug, Clone)]
pub struct Reading {
    pub label: String,
    pub value: String,
    /// 是否为启发式推断出的首选类型。
    pub primary: bool,
}

impl Reading {
    pub fn new(label: impl Into<String>, value: impl Into<String>, primary: bool) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
            primary,
        }
    }
}
