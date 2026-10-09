#[derive(Debug, Clone)]
pub struct Reading {
    pub label: String,
    pub value: String,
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

#[path = "../../../src/pb/codec.rs"]
pub mod codec;
#[path = "../../../src/pb/frame.rs"]
pub mod frame;
#[path = "../../../src/pb/limits.rs"]
pub mod limits;
#[path = "../../../src/pb/wire.rs"]
pub mod wire;
