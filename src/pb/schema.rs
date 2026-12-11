//! 基于 `.proto` 源码的动态反射编解码。
//!
//! 用 [`protox`] 在内存中编译用户粘贴的 schema（无需 `protoc`），
//! 再用 [`prost_reflect`] 的 `DynamicMessage` 做序列化与反序列化。

use std::{
    collections::HashMap,
    io::{self, Write},
};

use prost::Message as _;
use prost_reflect::{DescriptorPool, DynamicMessage, Kind, ReflectMessage, Value};
use protox::{
    Compiler,
    file::{File, FileResolver, GoogleFileResolver},
};

use crate::{
    i18n::Language,
    pb::limits::{LimitKind, LimitReport, ResourceBudget},
};

/// 编译结果：反射池 + 可处理的消息全名列表。
pub struct Schema {
    pool: DescriptorPool,
    messages: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaSource {
    pub name: String,
    pub source: String,
}

impl SchemaSource {
    pub fn new(name: impl Into<String>, source: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            source: source.into(),
        }
    }
}

impl Schema {
    /// 池中定义的全部消息全名（按名字排序）。
    pub fn messages(&self) -> &[String] {
        &self.messages
    }

    pub fn message(&self, name: &str) -> Option<prost_reflect::MessageDescriptor> {
        self.pool.get_message_by_name(name)
    }

    pub fn services(&self) -> Vec<prost_reflect::ServiceDescriptor> {
        self.pool.services().collect()
    }

    pub fn descriptor_set_bytes(&self) -> Vec<u8> {
        self.pool.encode_to_vec()
    }

    pub(crate) fn messages_in_file(
        &self,
        file_name: &str,
    ) -> Vec<prost_reflect::MessageDescriptor> {
        self.pool
            .all_messages()
            .filter(|message| message.parent_file().name() == file_name && !message.is_map_entry())
            .collect()
    }

    pub(crate) fn enums_in_file(&self, file_name: &str) -> Vec<prost_reflect::EnumDescriptor> {
        self.pool
            .all_enums()
            .filter(|enumeration| enumeration.parent_file().name() == file_name)
            .collect()
    }
}

/// 编译一段 `.proto` 源码。
///
/// # Errors
/// 语法错误、引用未定义类型或导入无法解析时返回 protox 的错误说明。
#[allow(dead_code)]
pub fn compile(source: &str, file_name: &str, language: Language) -> Result<Schema, String> {
    let mut budget = ResourceBudget::unbounded();
    compile_with_budget(source, file_name, language, &mut budget)
}

pub fn compile_with_budget(
    source: &str,
    file_name: &str,
    language: Language,
    budget: &mut ResourceBudget,
) -> Result<Schema, String> {
    compile_sources_with_budget(
        &[SchemaSource::new(file_name, source)],
        file_name,
        language,
        budget,
    )
}

pub fn compile_sources_with_budget(
    sources: &[SchemaSource],
    entry_file: &str,
    language: Language,
    budget: &mut ResourceBudget,
) -> Result<Schema, String> {
    compile_sources_inner(sources, entry_file, language, budget, true)
}

pub(crate) fn compile_for_compatibility_with_budget(
    source: &str,
    file_name: &str,
    language: Language,
    budget: &mut ResourceBudget,
) -> Result<Schema, String> {
    compile_sources_inner(
        &[SchemaSource::new(file_name, source)],
        file_name,
        language,
        budget,
        false,
    )
}

fn compile_sources_inner(
    sources: &[SchemaSource],
    entry_file: &str,
    language: Language,
    budget: &mut ResourceBudget,
    require_message: bool,
) -> Result<Schema, String> {
    if sources.is_empty() {
        return Err(language
            .text("请至少添加一个 .proto 文件", "Add at least one .proto file")
            .to_owned());
    }

    budget
        .check_schema_file_count(sources.len())
        .map_err(|report| report.message(language))?;

    let mut source_map = HashMap::with_capacity(sources.len());
    let mut total_chars = 0usize;
    for file in sources {
        validate_file_name(&file.name, language)?;
        let file_chars = file.source.chars().count();
        budget
            .check_schema_chars(file_chars)
            .map_err(|report| report.message(language))?;
        total_chars = total_chars.saturating_add(file_chars);
        if source_map
            .insert(file.name.clone(), file.source.clone())
            .is_some()
        {
            return Err(format!(
                "{} `{}`",
                language.text("重复的 Schema 文件名", "Duplicate schema file name"),
                file.name
            ));
        }
    }
    budget
        .check_schema_total_chars(total_chars)
        .map_err(|report| report.message(language))?;

    if !source_map.contains_key(entry_file) {
        return Err(format!(
            "{} `{entry_file}`",
            language.text("入口文件不存在", "Entry file not found")
        ));
    }
    if source_map
        .get(entry_file)
        .is_some_and(|source| source.trim().is_empty())
    {
        return Err(language
            .text(
                "入口 .proto 文件不能为空",
                "The entry .proto file cannot be empty",
            )
            .to_owned());
    }

    let resolver = InMemoryResolver {
        sources: source_map,
    };

    let mut compiler = Compiler::with_file_resolver(resolver);
    compiler.include_imports(true);
    compiler.open_file(entry_file).map_err(|e| e.to_string())?;

    let pool = compiler.descriptor_pool();
    budget
        .checkpoint(1)
        .map_err(|report| report.message(language))?;

    schema_from_pool(pool, language, budget, require_message)
}

pub fn compile_descriptor_set_with_budget(
    bytes: &[u8],
    language: Language,
    budget: &mut ResourceBudget,
) -> Result<Schema, String> {
    budget
        .check_payload_bytes(bytes.len())
        .map_err(|report| report.message(language))?;
    budget
        .checkpoint(bytes.len())
        .map_err(|report| report.message(language))?;

    let descriptor_set = prost_types::FileDescriptorSet::decode(bytes).map_err(|_| {
        language
            .text(
                "FileDescriptorSet 无效或损坏。",
                "The FileDescriptorSet is invalid or corrupt.",
            )
            .to_owned()
    })?;
    if descriptor_set.file.is_empty() {
        return Err(language
            .text(
                "FileDescriptorSet 不包含文件。",
                "The FileDescriptorSet contains no files.",
            )
            .to_owned());
    }
    budget
        .check_schema_file_count(descriptor_set.file.len())
        .map_err(|report| report.message(language))?;

    let pool = DescriptorPool::from_file_descriptor_set(descriptor_set).map_err(|_| {
        language
            .text(
                "FileDescriptorSet 无效、缺少依赖或包含冲突定义。",
                "The FileDescriptorSet is invalid, missing dependencies, or contains conflicting definitions.",
            )
            .to_owned()
    })?;
    budget
        .checkpoint(1)
        .map_err(|report| report.message(language))?;
    schema_from_pool(pool, language, budget, true)
}

fn schema_from_pool(
    pool: DescriptorPool,
    language: Language,
    budget: &mut ResourceBudget,
    require_message: bool,
) -> Result<Schema, String> {
    let mut messages = Vec::new();
    for message in pool.all_messages() {
        budget
            .reserve_row(message.full_name().len())
            .map_err(|report| report.message(language))?;
        budget
            .checkpoint(1)
            .map_err(|report| report.message(language))?;
        messages.push(message.full_name().to_owned());
    }
    if messages.is_empty() && require_message {
        return Err(language
            .text(
                "Schema 中没有可用消息",
                "The schema contains no usable messages",
            )
            .to_owned());
    }
    messages.sort();
    Ok(Schema { pool, messages })
}

fn validate_file_name(name: &str, language: Language) -> Result<(), String> {
    let normalized = !name.is_empty()
        && name.ends_with(".proto")
        && !name.starts_with('/')
        && !name.contains('\\')
        && !name.contains(':')
        && !name.chars().any(char::is_whitespace)
        && !name.chars().any(char::is_control)
        && !name.starts_with("google/protobuf/")
        && name
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..");

    if normalized {
        Ok(())
    } else {
        Err(format!(
            "{} `{name}`",
            language.text(
                "Schema 文件名必须是规范的相对 .proto 路径",
                "Schema file names must be normalized relative .proto paths"
            )
        ))
    }
}

/// 用户提交的文件仅从内存映射中解析；未提交的 `google/protobuf/*` 由内置解析器提供。
struct InMemoryResolver {
    sources: HashMap<String, String>,
}

impl FileResolver for InMemoryResolver {
    fn open_file(&self, name: &str) -> Result<File, protox::Error> {
        if let Some(source) = self.sources.get(name) {
            File::from_source(name, source)
        } else if name.starts_with("google/protobuf/") {
            GoogleFileResolver::new().open_file(name)
        } else {
            Err(protox::Error::file_not_found(name))
        }
    }
}

/// 反序列化结果。
#[derive(Debug)]
pub struct Decoded {
    /// 规范 JSON 编码。
    pub json: String,
    /// Whether the JSON is complete rather than the budget placeholder.
    pub json_complete: bool,
    /// 扁平化的字段行。
    pub rows: Vec<Row>,
    /// 消息全名。
    pub message: String,
    /// 无法识别的字段号（可能是 schema 版本不匹配）。
    pub unknown: Vec<u32>,
    pub limit: Option<LimitReport>,
}

/// 序列化结果。
#[derive(Debug)]
pub struct Encoded {
    pub hex: String,
    pub base64: String,
    pub bytes: usize,
    pub rows: Vec<Row>,
    pub message: String,
    pub limit: Option<LimitReport>,
}

/// 按 schema 把字节反序列化为结构化字段。
///
/// # Errors
/// 消息名不存在、字节流损坏或与 schema 不符时返回错误说明。
#[allow(dead_code)]
pub fn decode(
    schema: &Schema,
    message_name: &str,
    bytes: &[u8],
    language: Language,
) -> Result<Decoded, String> {
    let mut budget = ResourceBudget::unbounded();
    decode_with_budget(schema, message_name, bytes, language, &mut budget)
}

pub fn decode_with_budget(
    schema: &Schema,
    message_name: &str,
    bytes: &[u8],
    language: Language,
    budget: &mut ResourceBudget,
) -> Result<Decoded, String> {
    budget
        .check_payload_bytes(bytes.len())
        .map_err(|report| report.message(language))?;

    let descriptor = schema.message(message_name).ok_or_else(|| {
        format!(
            "{} `{message_name}`",
            language.text("schema 中没有消息", "Schema has no message")
        )
    })?;

    let message = DynamicMessage::decode(descriptor.clone(), bytes).map_err(|e| {
        format!(
            "{}: {e}",
            language.text("反序列化失败", "Deserialization failed")
        )
    })?;
    budget
        .checkpoint(1)
        .map_err(|report| report.message(language))?;

    let mut rows = Vec::new();
    push_fields(
        &descriptor,
        &message,
        &mut rows,
        String::new(),
        0,
        language,
        budget,
    );

    let unknown = message
        .unknown_fields()
        .map(|f| f.number())
        .take(budget.limits().max_rows)
        .collect::<Vec<_>>();

    let mut writer = CappedWriter::new(budget.limits().max_json_chars);
    let mut serializer = serde_json::Serializer::pretty(&mut writer);
    let serialization = serde::Serialize::serialize(&message, &mut serializer);
    let json_complete = !writer.truncated;
    let json = if !json_complete {
        budget.mark_limit(
            LimitKind::JsonChars,
            budget.limits().max_json_chars,
            writer.bytes.len().saturating_add(1),
            writer.bytes.len(),
        );
        language
            .text(
                "JSON 输出超过上限，未展示不完整 JSON",
                "JSON output exceeded the limit; incomplete JSON is hidden",
            )
            .to_owned()
    } else {
        serialization.map_err(|e| e.to_string())?;
        String::from_utf8(writer.bytes).map_err(|e| e.to_string())?
    };

    Ok(Decoded {
        json,
        json_complete,
        rows,
        message: descriptor.full_name().to_owned(),
        unknown,
        limit: budget.report(),
    })
}

/// 把 JSON 文本按 schema 序列化为字节。
///
/// # Errors
/// 消息名不存在、JSON 不合法或字段名/类型不匹配时返回错误说明。
#[allow(dead_code)]
pub fn encode(
    schema: &Schema,
    message_name: &str,
    json: &str,
    language: Language,
) -> Result<Encoded, String> {
    let mut budget = ResourceBudget::unbounded();
    encode_with_budget(schema, message_name, json, language, &mut budget)
}

pub fn encode_with_budget(
    schema: &Schema,
    message_name: &str,
    json: &str,
    language: Language,
    budget: &mut ResourceBudget,
) -> Result<Encoded, String> {
    budget
        .check_json_chars(json.chars().count())
        .map_err(|report| report.message(language))?;

    let descriptor = schema.message(message_name).ok_or_else(|| {
        format!(
            "{} `{message_name}`",
            language.text("schema 中没有消息", "Schema has no message")
        )
    })?;

    let mut deserializer = serde_json::Deserializer::from_str(json);
    let message =
        DynamicMessage::deserialize(descriptor.clone(), &mut deserializer).map_err(|e| {
            format!(
                "{}: {e}",
                language.text("JSON 解析失败", "JSON parsing failed")
            )
        })?;
    deserializer.end().map_err(|e| {
        format!(
            "{}: {e}",
            language.text("JSON 解析失败", "JSON parsing failed")
        )
    })?;

    let encoded_len = message.encoded_len();
    if encoded_len > budget.limits().max_payload_bytes {
        let report = budget.mark_limit(
            LimitKind::PayloadBytes,
            budget.limits().max_payload_bytes,
            encoded_len,
            0,
        );
        return Err(report.message(language));
    }
    let bytes = message.encode_to_vec();

    let mut rows = Vec::new();
    push_fields(
        &descriptor,
        &message,
        &mut rows,
        String::new(),
        0,
        language,
        budget,
    );

    Ok(Encoded {
        hex: bounded_hex_output(&bytes, budget),
        base64: crate::pb::codec::to_base64_with_budget(&bytes, budget),
        bytes: bytes.len(),
        rows,
        message: descriptor.full_name().to_owned(),
        limit: budget.report(),
    })
}

struct CappedWriter {
    bytes: Vec<u8>,
    limit: usize,
    truncated: bool,
}

impl CappedWriter {
    fn new(limit: usize) -> Self {
        Self {
            bytes: Vec::with_capacity(limit.min(16 * 1024)),
            limit,
            truncated: false,
        }
    }
}

impl Write for CappedWriter {
    fn write(&mut self, input: &[u8]) -> io::Result<usize> {
        let remaining = self.limit.saturating_sub(self.bytes.len());
        if input.len() > remaining {
            self.bytes.extend_from_slice(&input[..remaining]);
            self.truncated = true;
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "output limit reached",
            ));
        }

        self.bytes.extend_from_slice(input);
        Ok(input.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// 扁平化的字段行。
#[derive(Debug, Clone)]
pub struct Row {
    pub depth: usize,
    pub number: String,
    pub name: String,
    pub kind: String,
    pub cardinality: String,
    pub value: String,
    /// 该字段单独编码后的字节（message / string / bytes 才有）。
    pub payload_hex: Option<String>,
    /// packed / oneof 之类的附加标记，没有则为空串。
    pub note: String,
}

fn push_fields(
    descriptor: &prost_reflect::MessageDescriptor,
    message: &DynamicMessage,
    rows: &mut Vec<Row>,
    prefix: String,
    depth: usize,
    language: Language,
    budget: &mut ResourceBudget,
) {
    for field in descriptor.fields() {
        if budget.checkpoint(1).is_err() {
            return;
        }

        let path = if prefix.is_empty() {
            field.name().to_owned()
        } else {
            format!("{prefix}.{}", field.name())
        };

        let kind = kind_name(&field);
        let cardinality = match field.cardinality() {
            prost_reflect::Cardinality::Repeated => language.text("repeated", "repeated"),
            prost_reflect::Cardinality::Optional => language.text("可选", "optional"),
            prost_reflect::Cardinality::Required => language.text("必需", "required"),
        }
        .to_owned();

        // `get_field` 在字段未设置时返回该类型的默认值，因此要用 `has_field` 区分。
        let set = message.has_field(&field);
        let value = message.get_field(&field);

        let mut note = None;
        if field.is_packed() {
            note = Some("packed".to_owned());
        } else if let Some(oneof) = field.containing_oneof() {
            note = Some(format!("oneof {}", oneof.name()));
        }

        let (text, child) = if set {
            match value.as_ref() {
                Value::Message(nested) => (
                    format!(
                        "{{ {} {} }}",
                        nested.fields().count(),
                        language.text("个字段", "fields")
                    ),
                    Some(nested.clone()),
                ),
                other => (format_value(other, &field, language, budget), None),
            }
        } else {
            (language.text("<未设置>", "<unset>").to_owned(), None)
        };

        let payload_hex = if set {
            payload_hex(Some(value.as_ref()), budget)
        } else {
            None
        };
        let estimate = path.len()
            + kind.len()
            + cardinality.len()
            + text.len()
            + payload_hex.as_ref().map_or(0, String::len)
            + note.as_ref().map_or(0, String::len);
        if budget.reserve_row(estimate).is_err() {
            return;
        }

        rows.push(Row {
            depth,
            number: field.number().to_string(),
            name: field.name().to_owned(),
            kind,
            cardinality,
            value: text,
            payload_hex,
            note: note.unwrap_or_default(),
        });

        if let Some(nested) = child {
            push_fields(
                &nested.descriptor(),
                &nested,
                rows,
                path,
                depth + 1,
                language,
                budget,
            );
        }
    }
}

fn kind_name(field: &prost_reflect::FieldDescriptor) -> String {
    match field.kind() {
        Kind::Message(desc) => format!("message {}", desc.full_name()),
        Kind::Enum(desc) => format!("enum {}", desc.full_name()),
        other => format!("{other:?}").to_lowercase(),
    }
}

fn format_value(
    value: &Value,
    field: &prost_reflect::FieldDescriptor,
    language: Language,
    budget: &mut ResourceBudget,
) -> String {
    let rendered = match value {
        Value::Bool(v) => v.to_string(),
        Value::I32(v) => v.to_string(),
        Value::I64(v) => v.to_string(),
        Value::U32(v) => v.to_string(),
        Value::U64(v) => v.to_string(),
        Value::F32(v) => format!("{v:?}"),
        Value::F64(v) => format!("{v:?}"),
        Value::String(v) => bounded_debug_string(v, budget),
        Value::Bytes(v) => {
            const PREVIEW_BYTES: usize = 48;
            let shown = &v[..v.len().min(PREVIEW_BYTES)];
            let mut text = format!(
                "{} {} · {}",
                v.len(),
                language.text("字节", "bytes"),
                hex::encode(shown)
            );
            if shown.len() < v.len() {
                text.push('…');
            }
            text
        }
        Value::EnumNumber(number) => match field.kind() {
            Kind::Enum(desc) => match desc.get_value(*number) {
                Some(value) => format!("{} ({number})", value.name()),
                None => format!(
                    "{} {number}",
                    language.text("未知枚举值", "Unknown enum value")
                ),
            },
            _ => number.to_string(),
        },
        Value::Message(_) => String::new(),
        Value::List(items) => {
            let shown: Vec<String> = items
                .iter()
                .take(8)
                .map(|item| format_value(item, field, language, budget))
                .collect();
            let more = items.len().saturating_sub(shown.len());
            if more > 0 {
                format!("[{} … +{more}]", shown.join(", "))
            } else {
                format!("[{}]", shown.join(", "))
            }
        }
        Value::Map(entries) => {
            let shown: Vec<String> = entries
                .iter()
                .take(6)
                .map(|(k, v)| {
                    format!(
                        "{}: {}",
                        map_key(k),
                        format_value(v, field, language, budget)
                    )
                })
                .collect();
            let more = entries.len().saturating_sub(shown.len());
            if more > 0 {
                format!("{{{} … +{more}}}", shown.join(", "))
            } else {
                format!("{{{}}}", shown.join(", "))
            }
        }
    };

    cap_field_text(rendered, budget)
}

/// map 键的展示形式。
fn map_key(key: &prost_reflect::MapKey) -> String {
    match key {
        prost_reflect::MapKey::Bool(v) => v.to_string(),
        prost_reflect::MapKey::I32(v) => v.to_string(),
        prost_reflect::MapKey::I64(v) => v.to_string(),
        prost_reflect::MapKey::U32(v) => v.to_string(),
        prost_reflect::MapKey::U64(v) => v.to_string(),
        prost_reflect::MapKey::String(v) => format!("{v:?}"),
    }
}

/// 字段单独编码后的字节，用于展示该字段在线上格式里的原始形态。
fn payload_hex(value: Option<&Value>, budget: &mut ResourceBudget) -> Option<String> {
    let encoded = match value {
        Some(Value::Message(message)) => {
            if message.encoded_len() > 48 {
                if message.encoded_len().saturating_mul(2) > budget.limits().max_field_chars {
                    budget.mark_limit(
                        LimitKind::FieldChars,
                        budget.limits().max_field_chars,
                        message.encoded_len().saturating_mul(2),
                        48,
                    );
                }
                return Some("…".to_owned());
            }
            message.encode_to_vec()
        }
        Some(Value::Bytes(bytes)) => {
            if bytes.len().saturating_mul(2) > budget.limits().max_field_chars {
                budget.mark_limit(
                    LimitKind::FieldChars,
                    budget.limits().max_field_chars,
                    bytes.len().saturating_mul(2),
                    96,
                );
            }
            bytes[..bytes.len().min(48)].to_vec()
        }
        Some(Value::String(text)) => {
            if text.len().saturating_mul(2) > budget.limits().max_field_chars {
                budget.mark_limit(
                    LimitKind::FieldChars,
                    budget.limits().max_field_chars,
                    text.len().saturating_mul(2),
                    96,
                );
            }
            text.as_bytes()[..text.len().min(48)].to_vec()
        }
        _ => return None,
    };

    if encoded.is_empty() {
        return None;
    }

    let preview = &encoded[..encoded.len().min(48)];
    let mut text = hex::encode(preview);
    if encoded.len() > preview.len() {
        text.push('…');
    }

    Some(text)
}

fn bounded_debug_string(value: &str, budget: &mut ResourceBudget) -> String {
    let max_chars = budget.limits().max_field_chars;
    let value_chars = value.chars().count();
    let mut shown = value.chars().take(max_chars).collect::<String>();
    let truncated = shown.chars().count() < value_chars;
    if truncated {
        budget.mark_limit(LimitKind::FieldChars, max_chars, value_chars, shown.len());
        shown.push('…');
    }
    format!("{shown:?}")
}

fn cap_field_text(mut value: String, budget: &mut ResourceBudget) -> String {
    let max_chars = budget.limits().max_field_chars;
    let value_chars = value.chars().count();
    if value_chars > max_chars {
        budget.mark_limit(LimitKind::FieldChars, max_chars, value_chars, max_chars);
        value = value.chars().take(max_chars).collect();
        value.push_str("...");
    }
    value
}

fn bounded_hex_output(bytes: &[u8], budget: &mut ResourceBudget) -> String {
    let full_len = bytes.len().saturating_mul(2);
    let allowed = budget.cap_output(
        LimitKind::RenderedChars,
        full_len,
        0,
        budget.limits().max_rendered_chars,
    );
    if allowed >= full_len {
        return hex::encode(bytes);
    }

    let prefix_bytes = allowed.saturating_sub(1) / 2;
    let mut output = hex::encode(&bytes[..prefix_bytes.min(bytes.len())]);
    output.push_str("...");
    output.truncate(allowed);
    output
}

#[cfg(test)]
mod tests {
    #![allow(clippy::field_reassign_with_default)]

    use super::*;
    use crate::pb::limits::{LimitKind, ResourceLimits};

    const TEST_PROTO: &str = r#"syntax = "proto3";
package limited;
message Message {
  string value = 1;
  int32 count = 2;
  bytes payload = 3;
}
"#;

    fn test_schema() -> Schema {
        compile(TEST_PROTO, "limited.proto", Language::English).expect("test schema should compile")
    }

    fn source(name: &str, contents: &str) -> SchemaSource {
        SchemaSource::new(name, contents)
    }

    fn descriptor_file(name: &str, message_name: &str) -> prost_types::FileDescriptorProto {
        prost_types::FileDescriptorProto {
            name: Some(name.to_owned()),
            package: Some("fixture".to_owned()),
            message_type: vec![prost_types::DescriptorProto {
                name: Some(message_name.to_owned()),
                field: vec![prost_types::FieldDescriptorProto {
                    name: Some("name".to_owned()),
                    number: Some(1),
                    label: Some(1),
                    r#type: Some(9),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            syntax: Some("proto3".to_owned()),
            ..Default::default()
        }
    }

    fn descriptor_set_bytes(files: Vec<prost_types::FileDescriptorProto>) -> Vec<u8> {
        prost_types::FileDescriptorSet { file: files }.encode_to_vec()
    }

    #[test]
    fn imports_descriptor_set_and_supports_codec_round_trip() {
        let bytes = descriptor_set_bytes(vec![descriptor_file("fixture.proto", "Message")]);
        let mut limits = ResourceLimits::default();
        limits.max_duration = None;
        let mut budget = ResourceBudget::new(limits);

        let schema = compile_descriptor_set_with_budget(&bytes, Language::English, &mut budget)
            .expect("valid descriptor set should compile");
        assert!(schema.message("fixture.Message").is_some());

        let encoded = encode_with_budget(
            &schema,
            "fixture.Message",
            r#"{"name":"alice"}"#,
            Language::English,
            &mut ResourceBudget::default(),
        )
        .expect("descriptor-backed encoding should work");
        let payload = hex::decode(encoded.hex).expect("complete hex output");
        let decoded = decode_with_budget(
            &schema,
            "fixture.Message",
            &payload,
            Language::English,
            &mut ResourceBudget::default(),
        )
        .expect("descriptor-backed decoding should work");
        assert!(decoded.json.contains("alice"));
    }

    #[test]
    fn rejects_descriptor_sets_over_the_payload_budget() {
        let bytes = descriptor_set_bytes(vec![descriptor_file("fixture.proto", "Message")]);
        let mut limits = ResourceLimits::default();
        limits.max_payload_bytes = 1;
        limits.max_duration = None;
        let mut budget = ResourceBudget::new(limits);

        let error = compile_descriptor_set_with_budget(&bytes, Language::English, &mut budget)
            .err()
            .expect("oversized descriptor set should fail");

        assert!(error.contains("Result limited"));
        assert_eq!(
            budget.report().expect("payload limit").kind,
            LimitKind::PayloadBytes
        );
    }

    #[test]
    fn rejects_corrupt_empty_and_oversized_descriptor_sets() {
        let mut budget = ResourceBudget::default();
        let corrupt = compile_descriptor_set_with_budget(
            b"not a descriptor set",
            Language::English,
            &mut budget,
        )
        .err()
        .expect("corrupt descriptors should fail");
        assert!(corrupt.contains("invalid or corrupt"));
        assert!(!corrupt.contains("not a descriptor set"));

        let empty = descriptor_set_bytes(Vec::new());
        let mut budget = ResourceBudget::default();
        let empty_error =
            compile_descriptor_set_with_budget(&empty, Language::English, &mut budget)
                .err()
                .expect("empty descriptor set should fail");
        assert!(empty_error.contains("contains no files"));

        let no_messages = descriptor_set_bytes(vec![prost_types::FileDescriptorProto {
            name: Some("empty.proto".to_owned()),
            package: Some("fixture".to_owned()),
            syntax: Some("proto3".to_owned()),
            ..Default::default()
        }]);
        let mut budget = ResourceBudget::default();
        let no_messages_error =
            compile_descriptor_set_with_budget(&no_messages, Language::English, &mut budget)
                .err()
                .expect("descriptor set without messages should fail");
        assert!(no_messages_error.contains("no usable messages"));

        let mut missing_dependency = descriptor_file("main.proto", "Message");
        missing_dependency
            .dependency
            .push("missing.proto".to_owned());
        let missing_dependency = descriptor_set_bytes(vec![missing_dependency]);
        let mut budget = ResourceBudget::default();
        let dependency_error =
            compile_descriptor_set_with_budget(&missing_dependency, Language::English, &mut budget)
                .err()
                .expect("missing descriptor dependency should fail");
        assert!(dependency_error.contains("missing dependencies"));

        let multiple = descriptor_set_bytes(vec![
            descriptor_file("one.proto", "One"),
            descriptor_file("two.proto", "Two"),
        ]);
        let mut limits = ResourceLimits::default();
        limits.max_schema_files = 1;
        limits.max_duration = None;
        let mut budget = ResourceBudget::new(limits);
        let limit_error =
            compile_descriptor_set_with_budget(&multiple, Language::English, &mut budget)
                .err()
                .expect("file-count budget should reject descriptor set");
        assert!(limit_error.contains("schema file count"));
        assert_eq!(
            budget.report().expect("file-count report").kind,
            LimitKind::SchemaFileCount
        );
    }

    #[test]
    fn compiles_cross_file_imports_with_google_protobuf_imports() {
        let sources = [
            source(
                "main.proto",
                r#"syntax = "proto3";
package fixture;
import "models/child.proto";
import "google/protobuf/timestamp.proto";
message Envelope {
  Child child = 1;
  google.protobuf.Timestamp created = 2;
}
"#,
            ),
            source(
                "models/child.proto",
                r#"syntax = "proto3";
package fixture;
message Child { string name = 1; }
"#,
            ),
        ];
        let mut budget = ResourceBudget::default();

        let schema =
            compile_sources_with_budget(&sources, "main.proto", Language::English, &mut budget)
                .expect("local and google imports should compile");

        assert!(schema.message("fixture.Envelope").is_some());
        assert!(schema.message("fixture.Child").is_some());
    }

    #[test]
    fn rejects_unsafe_and_duplicate_source_names() {
        for name in [
            "../secret.proto",
            "/absolute.proto",
            "nested/../secret.proto",
            "nested//child.proto",
            "nested\\child.proto",
            "C:/absolute.proto",
            "https://example.com/schema.proto",
            "folder/child file.proto",
            "google/protobuf/timestamp.proto",
            "schema.txt",
        ] {
            let sources = [source(name, "syntax = \"proto3\";")];
            let mut budget = ResourceBudget::default();
            let error = compile_sources_with_budget(&sources, name, Language::English, &mut budget)
                .err()
                .expect("non-normalized names must be rejected");
            assert!(
                error.contains("normalized relative .proto paths"),
                "{name}: {error}"
            );
        }

        let duplicate_sources = [
            source("main.proto", "syntax = \"proto3\";"),
            source("main.proto", "syntax = \"proto3\";"),
        ];
        let mut budget = ResourceBudget::default();
        let error = compile_sources_with_budget(
            &duplicate_sources,
            "main.proto",
            Language::English,
            &mut budget,
        )
        .err()
        .expect("duplicate names must be rejected");
        assert!(error.contains("Duplicate schema file name"));
    }

    #[test]
    fn rejects_missing_and_cyclic_imports() {
        let missing = [source(
            "main.proto",
            "syntax = \"proto3\"; import \"missing.proto\"; message Main {}",
        )];
        let mut budget = ResourceBudget::default();
        assert!(
            compile_sources_with_budget(&missing, "main.proto", Language::English, &mut budget,)
                .is_err()
        );

        let duplicate_symbols = [
            source(
                "main.proto",
                "syntax = \"proto3\"; package fixture; import \"other.proto\"; message Main {}",
            ),
            source(
                "other.proto",
                "syntax = \"proto3\"; package fixture; message Main {}",
            ),
        ];
        let mut budget = ResourceBudget::default();
        assert!(
            compile_sources_with_budget(
                &duplicate_symbols,
                "main.proto",
                Language::English,
                &mut budget,
            )
            .is_err()
        );

        let cyclic = [
            source(
                "main.proto",
                "syntax = \"proto3\"; import \"other.proto\"; message Main {}",
            ),
            source(
                "other.proto",
                "syntax = \"proto3\"; import \"main.proto\"; message Other {}",
            ),
        ];
        let mut budget = ResourceBudget::default();
        assert!(
            compile_sources_with_budget(&cyclic, "main.proto", Language::English, &mut budget,)
                .is_err()
        );
    }

    #[test]
    fn enforces_schema_file_and_total_character_budgets() {
        let sources = [
            source("main.proto", "syntax = \"proto3\"; message Main {}"),
            source("other.proto", "syntax = \"proto3\"; message Other {}"),
        ];

        let mut limits = ResourceLimits::default();
        limits.max_schema_files = 1;
        limits.max_duration = None;
        let mut budget = ResourceBudget::new(limits);
        let error =
            compile_sources_with_budget(&sources, "main.proto", Language::English, &mut budget)
                .err()
                .expect("file-count budget should reject the workspace");
        assert!(error.contains("schema file count"));
        assert_eq!(
            budget.report().expect("file-count limit").kind,
            LimitKind::SchemaFileCount
        );

        let mut limits = ResourceLimits::default();
        limits.max_schema_total_chars = 16;
        limits.max_duration = None;
        let mut budget = ResourceBudget::new(limits);
        let error =
            compile_sources_with_budget(&sources, "main.proto", Language::English, &mut budget)
                .err()
                .expect("total character budget should reject the workspace");
        assert!(error.contains("total schema characters"));
        assert_eq!(
            budget.report().expect("total-character limit").kind,
            LimitKind::SchemaTotalChars
        );

        let mut limits = ResourceLimits::default();
        limits.max_schema_chars = 8;
        limits.max_duration = None;
        let mut budget = ResourceBudget::new(limits);
        let error = compile_sources_with_budget(
            &[source("main.proto", "syntax = \"proto3\";")],
            "main.proto",
            Language::English,
            &mut budget,
        )
        .err()
        .expect("per-file character budget should reject the source");
        assert!(error.contains("schema characters"));
        assert_eq!(
            budget.report().expect("per-file limit").kind,
            LimitKind::SchemaChars
        );
    }

    #[test]
    fn caps_json_output_without_returning_invalid_partial_json() {
        let schema = test_schema();
        let mut bytes = vec![0x0a, 40];
        bytes.extend(std::iter::repeat_n(b'a', 40));
        let mut limits = ResourceLimits::default();
        limits.max_json_chars = 16;
        limits.max_duration = None;
        let mut budget = ResourceBudget::new(limits);

        let decoded = decode_with_budget(
            &schema,
            "limited.Message",
            &bytes,
            Language::English,
            &mut budget,
        )
        .expect("message should decode with a bounded JSON result");

        assert!(!decoded.json_complete);
        assert!(decoded.json.contains("incomplete JSON"));
        assert_eq!(
            decoded.limit.expect("JSON limit").kind,
            LimitKind::JsonChars
        );
    }

    #[test]
    fn caps_schema_rows_but_keeps_the_successful_decode() {
        let schema = test_schema();
        let bytes = vec![0x0a, 1, b'x', 0x10, 1];
        let mut limits = ResourceLimits::default();
        limits.max_rows = 1;
        limits.max_duration = None;
        let mut budget = ResourceBudget::new(limits);

        let decoded = decode_with_budget(
            &schema,
            "limited.Message",
            &bytes,
            Language::English,
            &mut budget,
        )
        .expect("message should decode with partial rows");

        assert_eq!(decoded.rows.len(), 1);
        assert!(decoded.json_complete);
        assert_eq!(decoded.limit.expect("row limit").kind, LimitKind::RowCount);
    }

    #[test]
    fn rejects_encoded_payloads_over_the_payload_budget() {
        let schema = test_schema();
        let json = r#"{"payload":"QUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFB"}"#;
        let mut limits = ResourceLimits::default();
        limits.max_payload_bytes = 8;
        limits.max_duration = None;
        let mut budget = ResourceBudget::new(limits);

        let error = encode_with_budget(
            &schema,
            "limited.Message",
            json,
            Language::English,
            &mut budget,
        )
        .expect_err("encoded payload should be limited");

        assert!(error.contains("Result limited"));
        assert_eq!(
            budget.report().expect("payload limit").kind,
            LimitKind::PayloadBytes
        );
    }
}
