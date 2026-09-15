//! 基于 `.proto` 源码的动态反射编解码。
//!
//! 用 [`protox`] 在内存中编译用户粘贴的 schema（无需 `protoc`），
//! 再用 [`prost_reflect`] 的 `DynamicMessage` 做序列化与反序列化。

use prost::Message as _;
use prost_reflect::{DescriptorPool, DynamicMessage, Kind, ReflectMessage, Value};
use protox::{
    Compiler,
    file::{File, FileResolver, GoogleFileResolver},
};

use crate::i18n::Language;

/// 编译结果：反射池 + 可处理的消息全名列表。
pub struct Schema {
    pool: DescriptorPool,
    messages: Vec<String>,
}

impl Schema {
    /// 池中定义的全部消息全名（按名字排序）。
    pub fn messages(&self) -> &[String] {
        &self.messages
    }

    pub fn message(&self, name: &str) -> Option<prost_reflect::MessageDescriptor> {
        self.pool.get_message_by_name(name)
    }
}

/// 编译一段 `.proto` 源码。
///
/// # Errors
/// 语法错误、引用未定义类型或导入无法解析时返回 protox 的错误说明。
pub fn compile(source: &str, file_name: &str, language: Language) -> Result<Schema, String> {
    if source.trim().is_empty() {
        return Err(language
            .text("请先粘贴 .proto schema", "Paste a .proto schema first")
            .to_owned());
    }

    let resolver = InMemoryResolver {
        name: file_name.to_owned(),
        source: source.to_owned(),
    };

    let mut compiler = Compiler::with_file_resolver(resolver);
    compiler.include_imports(true);
    compiler.open_file(file_name).map_err(|e| e.to_string())?;

    let pool = compiler.descriptor_pool();

    let mut messages: Vec<String> = pool
        .all_messages()
        .map(|m| m.full_name().to_owned())
        .collect();
    messages.sort();

    Ok(Schema { pool, messages })
}

/// 把用户粘贴的源码当作唯一的文件，其余（如 google/protobuf/*）交给内置解析器。
struct InMemoryResolver {
    name: String,
    source: String,
}

impl FileResolver for InMemoryResolver {
    fn open_file(&self, name: &str) -> Result<File, protox::Error> {
        if name == self.name {
            File::from_source(name, &self.source)
        } else {
            GoogleFileResolver::new().open_file(name)
        }
    }
}

/// 反序列化结果。
pub struct Decoded {
    /// 规范 JSON 编码。
    pub json: String,
    /// 扁平化的字段行。
    pub rows: Vec<Row>,
    /// 消息全名。
    pub message: String,
    /// 无法识别的字段号（可能是 schema 版本不匹配）。
    pub unknown: Vec<u32>,
}

/// 序列化结果。
pub struct Encoded {
    pub hex: String,
    pub base64: String,
    pub bytes: usize,
    pub rows: Vec<Row>,
    pub message: String,
}

/// 按 schema 把字节反序列化为结构化字段。
///
/// # Errors
/// 消息名不存在、字节流损坏或与 schema 不符时返回错误说明。
pub fn decode(
    schema: &Schema,
    message_name: &str,
    bytes: &[u8],
    language: Language,
) -> Result<Decoded, String> {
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

    let mut rows = Vec::new();
    push_fields(&descriptor, &message, &mut rows, String::new(), 0, language);

    let unknown = message
        .unknown_fields()
        .map(|f| f.number())
        .collect::<Vec<_>>();

    let mut json_buf = Vec::new();
    let mut serializer = serde_json::Serializer::pretty(&mut json_buf);
    serde::Serialize::serialize(&message, &mut serializer).map_err(|e| e.to_string())?;
    let json = String::from_utf8(json_buf).map_err(|e| e.to_string())?;

    Ok(Decoded {
        json,
        rows,
        message: descriptor.full_name().to_owned(),
        unknown,
    })
}

/// 把 JSON 文本按 schema 序列化为字节。
///
/// # Errors
/// 消息名不存在、JSON 不合法或字段名/类型不匹配时返回错误说明。
pub fn encode(
    schema: &Schema,
    message_name: &str,
    json: &str,
    language: Language,
) -> Result<Encoded, String> {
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

    let bytes = message.encode_to_vec();

    let mut rows = Vec::new();
    push_fields(&descriptor, &message, &mut rows, String::new(), 0, language);

    Ok(Encoded {
        hex: hex::encode(&bytes),
        base64: crate::pb::codec::to_base64(&bytes),
        bytes: bytes.len(),
        rows,
        message: descriptor.full_name().to_owned(),
    })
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
) {
    for field in descriptor.fields() {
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
                other => (format_value(other, &field, language), None),
            }
        } else {
            (language.text("<未设置>", "<unset>").to_owned(), None)
        };

        rows.push(Row {
            depth,
            number: field.number().to_string(),
            name: field.name().to_owned(),
            kind,
            cardinality,
            value: text,
            payload_hex: if set {
                payload_hex(Some(value.as_ref()))
            } else {
                None
            },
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
) -> String {
    match value {
        Value::Bool(v) => v.to_string(),
        Value::I32(v) => v.to_string(),
        Value::I64(v) => v.to_string(),
        Value::U32(v) => v.to_string(),
        Value::U64(v) => v.to_string(),
        Value::F32(v) => format!("{v:?}"),
        Value::F64(v) => format!("{v:?}"),
        Value::String(v) => format!("{v:?}"),
        Value::Bytes(v) => format!(
            "{} {} · {}",
            v.len(),
            language.text("字节", "bytes"),
            hex::encode(v)
        ),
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
                .map(|item| format_value(item, field, language))
                .collect();
            let more = items.len().saturating_sub(shown.len());
            if more > 0 {
                format!("[{} … +{more}]", shown.join(", "))
            } else {
                format!("[{}]", shown.join(", "))
            }
        }
        Value::Map(entries) => {
            let mut pairs: Vec<(String, String)> = entries
                .iter()
                .map(|(k, v)| (map_key(k), format_value(v, field, language)))
                .collect();
            pairs.sort_by(|a, b| a.0.cmp(&b.0));

            let shown: Vec<String> = pairs
                .into_iter()
                .take(6)
                .map(|(k, v)| format!("{k}: {v}"))
                .collect();
            let more = entries.len().saturating_sub(shown.len());
            if more > 0 {
                format!("{{{}}}", shown.join(", "))
            } else {
                format!("{{{}}}", shown.join(", "))
            }
        }
    }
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
fn payload_hex(value: Option<&Value>) -> Option<String> {
    let encoded = match value {
        Some(Value::Message(message)) => message.encode_to_vec(),
        Some(Value::Bytes(bytes)) => bytes.to_vec(),
        Some(Value::String(text)) => text.as_bytes().to_vec(),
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
