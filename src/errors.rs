use crate::i18n::Language;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    EmptyInput,
    Encoding,
    InvalidWire,
    Truncated,
    Limit,
    SchemaCompile,
    MissingMessage,
    JsonMapping,
    Compression,
    GrpcWeb,
    Unknown,
}

#[derive(Debug, Clone)]
pub struct ActionableError {
    pub kind: ErrorKind,
    detail: String,
}

impl ActionableError {
    pub fn from_detail(detail: impl Into<String>) -> Self {
        let detail = detail.into();
        let haystack = detail.to_ascii_lowercase();
        let kind = if detail.contains("输入为空") || haystack.contains("input is empty") {
            ErrorKind::EmptyInput
        } else if detail.contains("结果已受限")
            || haystack.contains("result limited")
            || haystack.contains("output exceeded")
            || detail.contains("超限")
        {
            ErrorKind::Limit
        } else if detail.contains("schema 中没有消息") || haystack.contains("schema has no message")
        {
            ErrorKind::MissingMessage
        } else if detail.contains("schema 编译")
            || haystack.contains("schema compilation")
            || haystack.contains("protox")
        {
            ErrorKind::SchemaCompile
        } else if detail.contains("JSON")
            || haystack.contains("json parsing")
            || haystack.contains("json mapping")
        {
            ErrorKind::JsonMapping
        } else if detail.contains("压缩")
            || haystack.contains("compressed")
            || haystack.contains("gzip")
            || haystack.contains("decompress")
        {
            ErrorKind::Compression
        } else if detail.contains("无效的线类型")
            || haystack.contains("invalid wire type")
            || haystack.contains("field number 0")
        {
            ErrorKind::InvalidWire
        } else if detail.contains("截断")
            || detail.contains("不足")
            || haystack.contains("truncated")
            || haystack.contains("ran out of bytes")
            || haystack.contains("incomplete frame")
        {
            ErrorKind::Truncated
        } else if detail.contains("hex")
            || detail.contains("base64")
            || detail.contains("十六进制")
            || haystack.contains("decoding failed")
        {
            ErrorKind::Encoding
        } else if haystack.contains("grpc-web") || haystack.contains("trailer") {
            ErrorKind::GrpcWeb
        } else {
            ErrorKind::Unknown
        };

        Self { kind, detail }
    }

    pub fn title(&self, language: Language) -> &'static str {
        match self.kind {
            ErrorKind::EmptyInput => language.text("输入为空", "Input is empty"),
            ErrorKind::Encoding => language.text("编码格式错误", "Encoding error"),
            ErrorKind::InvalidWire => {
                language.text("protobuf 线格式无效", "Invalid protobuf wire format")
            }
            ErrorKind::Truncated => language.text("载荷不完整", "Incomplete payload"),
            ErrorKind::Limit => language.text("结果已受限", "Result limited"),
            ErrorKind::SchemaCompile => {
                language.text("Schema 编译失败", "Schema compilation failed")
            }
            ErrorKind::MissingMessage => {
                language.text("目标消息不存在", "Target message not found")
            }
            ErrorKind::JsonMapping => language.text("JSON 映射错误", "JSON mapping error"),
            ErrorKind::Compression => language.text("压缩帧处理失败", "Compressed frame error"),
            ErrorKind::GrpcWeb => language.text("gRPC-Web 帧错误", "gRPC-Web frame error"),
            ErrorKind::Unknown => language.text("无法处理输入", "Input could not be processed"),
        }
    }

    pub fn reason(&self, language: Language) -> &'static str {
        match self.kind {
            ErrorKind::EmptyInput => language.text(
                "工具没有收到可处理的消息内容。",
                "The tool did not receive message content to process.",
            ),
            ErrorKind::Encoding => language.text(
                "输入不是可识别的 hex 或 base64，或与选定编码不匹配。",
                "The input is not valid hex or base64, or does not match the selected encoding.",
            ),
            ErrorKind::InvalidWire => language.text(
                "字段 tag 或线类型不符合 protobuf 线格式。",
                "A field tag or wire type does not follow the protobuf wire format.",
            ),
            ErrorKind::Truncated => language.text(
                "消息或 gRPC 帧在应有的字节之前结束。",
                "The message or gRPC frame ended before all expected bytes arrived.",
            ),
            ErrorKind::Limit => language.text(
                "结果触发了产品处理或展示上限；部分结果不代表完整消息。",
                "The result reached a processing or display budget; a partial result is not complete.",
            ),
            ErrorKind::SchemaCompile => language.text(
                "Schema 语法、import 或定义无法通过内存编译。",
                "The schema syntax, imports, or definitions could not compile in memory.",
            ),
            ErrorKind::MissingMessage => language.text(
                "当前 Schema 中没有这个目标消息名。",
                "The current schema does not define this target message.",
            ),
            ErrorKind::JsonMapping => language.text(
                "JSON 语法或字段类型与当前 Schema 映射不匹配。",
                "The JSON syntax or field types do not match the current schema mapping.",
            ),
            ErrorKind::Compression => language.text(
                "压缩标志不包含算法信息；只有明确选择匹配的 gzip 才会解压。",
                "The compression flag does not identify the algorithm; decompression requires explicitly selecting the matching gzip encoding.",
            ),
            ErrorKind::GrpcWeb => language.text(
                "gRPC-Web 数据帧或 trailer 结构无效，或触发了对应资源上限。",
                "The gRPC-Web data frame or trailer is malformed or reached its resource budget.",
            ),
            ErrorKind::Unknown => language.text(
                "底层解析没有生成可展示的完整结果。",
                "The underlying parser did not produce a complete displayable result.",
            ),
        }
    }

    pub fn action(&self, language: Language) -> &'static str {
        match self.kind {
            ErrorKind::EmptyInput => language.text(
                "粘贴合成的 hex/base64 内容后重新提交。",
                "Paste synthetic hex/base64 content and submit again.",
            ),
            ErrorKind::Encoding => language.text(
                "检查分隔符、padding 和输入编码选择；不要混用两种编码。",
                "Check separators, padding, and the encoding selector; do not mix encodings.",
            ),
            ErrorKind::InvalidWire => language.text(
                "检查字段号和 tag；没有 Schema 时请把结果当作候选解释。",
                "Check field numbers and tags; without a schema, treat readings as candidates.",
            ),
            ErrorKind::Truncated => language.text(
                "补齐载荷或切换裸消息/分帧视角，确认长度前缀与实际字节一致。",
                "Complete the payload or switch raw/framed views and verify the length prefix.",
            ),
            ErrorKind::Limit => language.text(
                "缩小载荷、减少嵌套，或查看当前已处理的局部结果。",
                "Reduce the payload or nesting, or inspect the processed partial result.",
            ),
            ErrorKind::SchemaCompile => language.text(
                "检查括号、package、import、重复定义，并从消息列表选择目标。",
                "Check braces, package/imports, duplicate definitions, and choose a listed message.",
            ),
            ErrorKind::MissingMessage => language.text(
                "从已定义消息列表选择全限定名称，或修正目标消息名。",
                "Choose a fully qualified name from the defined-message list.",
            ),
            ErrorKind::JsonMapping => language.text(
                "检查字段名、枚举值、数字类型和 repeated/map 的 JSON 结构。",
                "Check field names, enum values, numeric types, and repeated/map JSON shape.",
            ),
            ErrorKind::Compression => language.text(
                "确认 gRPC 消息编码；若为 gzip，请选择 gzip 后重新解析。",
                "Confirm the gRPC message encoding; select gzip and decode again if it uses gzip.",
            ),
            ErrorKind::GrpcWeb => language.text(
                "确认 Binary/Text 模式、5 字节帧长度和 trailer 的 name: value 格式。",
                "Check Binary/Text mode, 5-byte frame lengths, and trailer name: value syntax.",
            ),
            ErrorKind::Unknown => language.text(
                "展开技术详情核对原因，修正输入后重新提交。",
                "Open technical details, verify the cause, correct the input, and resubmit.",
            ),
        }
    }

    pub fn technical_detail(&self) -> String {
        let mut detail = self.detail.trim().chars().take(512).collect::<String>();
        if self.detail.chars().count() > 512 {
            detail.push_str("...");
        }
        detail
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::field_reassign_with_default)]

    use super::*;

    #[test]
    fn classifies_common_failures() {
        assert_eq!(
            ActionableError::from_detail("Varint ran out of bytes before it ended").kind,
            ErrorKind::Truncated
        );
        assert_eq!(
            ActionableError::from_detail("JSON parsing failed: bad value").kind,
            ErrorKind::JsonMapping
        );
        assert_eq!(
            ActionableError::from_detail("Schema has no message `demo.Missing`").kind,
            ErrorKind::MissingMessage
        );
        assert_eq!(
            ActionableError::from_detail("The gRPC-Web trailer format is invalid").kind,
            ErrorKind::GrpcWeb
        );
    }

    #[test]
    fn localized_copy_has_actionable_guidance_without_raw_detail() {
        let error = ActionableError::from_detail("raw parser detail");
        let title = error.title(Language::English);
        let action = error.action(Language::English);

        assert_eq!(title, "Input could not be processed");
        assert!(action.contains("technical details"));
        assert!(!action.contains("raw parser detail"));
    }
}
