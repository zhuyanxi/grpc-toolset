//! 无 schema 的 protobuf 线格式解析。
//!
//! protobuf 线上格式只携带字段号与线类型，不含类型名。解析器的做法是：
//! 先忠实还原出字段树，再对每个字段给出**一组候选解释**（varint 可能是 int64、
//! sint64 或 bool；length-delimited 可能是 string、bytes、packed 数组或嵌套消息），
//! 由使用者根据上下文判断。

use super::{
    Reading,
    limits::{LimitKind, LimitReport, ResourceBudget},
};
use crate::i18n::Language;

/// protobuf 线类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireType {
    Varint,
    Fixed64,
    LengthDelimited,
    StartGroup,
    EndGroup,
    Fixed32,
}

impl WireType {
    pub fn from_tag(tag: u64) -> Option<Self> {
        match tag & 0b111 {
            0 => Some(Self::Varint),
            1 => Some(Self::Fixed64),
            2 => Some(Self::LengthDelimited),
            3 => Some(Self::StartGroup),
            4 => Some(Self::EndGroup),
            5 => Some(Self::Fixed32),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Varint => "varint",
            Self::Fixed64 => "64-bit",
            Self::LengthDelimited => "len-delim",
            Self::StartGroup => "group",
            Self::EndGroup => "end-group",
            Self::Fixed32 => "32-bit",
        }
    }
}

/// 解析出的字段值。
#[derive(Debug, Clone)]
pub enum Value {
    Varint(u64),
    Fixed64(u64),
    Fixed32(u32),
    Bytes {
        raw: Vec<u8>,
        total_len: usize,
        truncated: bool,
        text: Option<String>,
        text_truncated: bool,
        /// 启发式：该字段很可能是嵌套消息。
        message: Option<Vec<Field>>,
        /// 启发式：该字段很可能是 packed 重复字段。
        packed: Option<Vec<u64>>,
    },
    Group(Vec<Field>),
}

/// 解析出的一个字段。
#[derive(Debug, Clone)]
pub struct Field {
    pub number: u64,
    pub wire: WireType,
    /// 字段在所属缓冲区内的起始偏移。
    pub offset: usize,
    /// 包含 tag 在内的完整字节。
    pub raw: Vec<u8>,
    pub value: Value,
}

impl Field {
    /// 该字段的候选解释列表，首选解释排在最前。
    pub fn readings(&self, language: Language) -> Vec<Reading> {
        match &self.value {
            Value::Varint(v) => {
                let mut out = vec![Reading::new("uint64", v.to_string(), true)];
                out.push(Reading::new("int64", (*v as i64).to_string(), false));
                out.push(Reading::new("sint64", zigzag_decode(*v).to_string(), false));
                out.push(Reading::new("uint32", (*v as u32).to_string(), false));
                if *v <= 1 {
                    out.push(Reading::new("bool", (*v == 1).to_string(), false));
                }
                out.push(Reading::new("hex", format!("{v:#x}"), false));
                out
            }
            Value::Fixed64(v) => {
                let mut out = vec![Reading::new("fixed64", v.to_string(), true)];
                out.push(Reading::new("sfixed64", (*v as i64).to_string(), false));
                out.push(Reading::new(
                    "double",
                    format_double(f64::from_bits(*v)),
                    false,
                ));
                out.push(Reading::new(
                    "hex",
                    format!("{:016x}", v.swap_bytes()),
                    false,
                ));
                out
            }
            Value::Fixed32(v) => {
                let mut out = vec![Reading::new("fixed32", v.to_string(), true)];
                out.push(Reading::new("sfixed32", (*v as i32).to_string(), false));
                out.push(Reading::new(
                    "float",
                    format_float(f32::from_bits(*v)),
                    false,
                ));
                out.push(Reading::new(
                    "hex",
                    format!("{:08x}", v.swap_bytes()),
                    false,
                ));
                out
            }
            Value::Bytes {
                raw,
                total_len,
                truncated,
                text,
                text_truncated,
                message,
                packed,
            } => {
                let mut out = Vec::new();

                if let Some(text) = text {
                    let value = if *text_truncated {
                        format!("{text} …")
                    } else {
                        text.clone()
                    };
                    out.push(Reading::new("string", value, true));
                }

                if let Some(message) = message {
                    let summary = message
                        .iter()
                        .map(|f| format!("#{}", f.number))
                        .collect::<Vec<_>>()
                        .join(" ");
                    out.push(Reading::new(
                        "message",
                        format!(
                            "{} {} ({summary})",
                            message.len(),
                            language.text("个子字段", "child fields")
                        ),
                        text.is_none(),
                    ));
                }

                if let Some(packed) = packed {
                    let preview = packed
                        .iter()
                        .take(12)
                        .map(u64::to_string)
                        .collect::<Vec<_>>()
                        .join(", ");
                    let more = packed.len().saturating_sub(12);
                    let value = if more > 0 {
                        format!("{preview} … (+{more})")
                    } else {
                        preview
                    };
                    out.push(Reading::new(
                        "packed",
                        format!(
                            "{} {}: {value}",
                            packed.len(),
                            language.text("个 varint", "varints")
                        ),
                        false,
                    ));
                }

                out.push(Reading::new(
                    "bytes",
                    format!(
                        "{} {} · {}",
                        total_len,
                        language.text("字节", "bytes"),
                        hex_preview(raw, *truncated)
                    ),
                    text.is_none() && message.is_none(),
                ));

                out
            }
            Value::Group(fields) => vec![Reading::new(
                "group",
                format!(
                    "{} {}",
                    fields.len(),
                    language.text("个子字段", "child fields")
                ),
                true,
            )],
        }
    }

    /// 首选解释，用于列表主列展示。
    pub fn primary_reading(&self, language: Language) -> (String, String) {
        let readings = self.readings(language);
        let chosen = readings
            .iter()
            .find(|r| r.primary)
            .or_else(|| readings.first())
            .cloned();

        match chosen {
            Some(reading) => (reading.label, reading.value),
            None => (self.wire.name().to_owned(), String::new()),
        }
    }
}

/// 解析一段 protobuf 消息。
///
/// # Errors
/// 字节流不符合 protobuf 线格式时返回错误及偏移位置。
#[allow(dead_code)]
pub fn parse_message(bytes: &[u8], language: Language) -> Result<Vec<Field>, String> {
    let mut budget = ResourceBudget::unbounded_with_depth(MAX_DEPTH);
    parse_message_with_budget(bytes, language, &mut budget).map(|result| result.fields)
}

pub struct ParseResult {
    pub fields: Vec<Field>,
    pub limit: Option<LimitReport>,
}

pub fn parse_message_with_budget(
    bytes: &[u8],
    language: Language,
    budget: &mut ResourceBudget,
) -> Result<ParseResult, String> {
    budget
        .check_payload_bytes(bytes.len())
        .map_err(|report| report.message(language))?;

    let mut cursor = Cursor { buf: bytes, pos: 0 };
    let (fields, stop) = parse_fields(&mut cursor, bytes.len(), 0, language, budget)?;

    if matches!(stop, Stop::Limit) {
        return Ok(ParseResult {
            fields,
            limit: budget.report(),
        });
    }

    if let Stop::EndGroup(number) = stop {
        return Err(format!(
            "{} #{number})",
            language.text(
                "出现多余的 end-group 标记（字段",
                "Unexpected end-group marker (field"
            )
        ));
    }

    Ok(ParseResult {
        fields,
        limit: budget.report(),
    })
}

#[derive(PartialEq, Eq)]
enum Stop {
    End,
    EndGroup(u64),
    Limit,
}

struct Cursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl Cursor<'_> {
    fn remaining(&self) -> usize {
        self.buf.len() - self.pos
    }
}

#[allow(dead_code)]
const MAX_DEPTH: usize = 12;

fn parse_fields(
    cursor: &mut Cursor<'_>,
    end: usize,
    depth: usize,
    language: Language,
    budget: &mut ResourceBudget,
) -> Result<(Vec<Field>, Stop), String> {
    let mut fields = Vec::new();

    if budget.check_depth(depth).is_err() {
        return Ok((fields, Stop::Limit));
    }

    while cursor.pos < end {
        if budget.checkpoint(1).is_err() || budget.reserve_field().is_err() {
            return Ok((fields, Stop::Limit));
        }

        let start = cursor.pos;
        let tag = read_varint(cursor, language).map_err(|e| with_offset(e, start, language))?;
        let number = tag >> 3;

        let Some(wire) = WireType::from_tag(tag) else {
            return Err(with_offset(
                language
                    .text(
                        "无效的线类型（tag 低 3 位为 6 或 7）",
                        "Invalid wire type (tag low 3 bits are 6 or 7)",
                    )
                    .to_owned(),
                start,
                language,
            ));
        };

        if number == 0 {
            return Err(with_offset(
                language
                    .text(
                        "字段号为 0，不是合法的 protobuf 字段",
                        "Field number 0 is not a valid protobuf field",
                    )
                    .to_owned(),
                start,
                language,
            ));
        }

        match wire {
            WireType::EndGroup => return Ok((fields, Stop::EndGroup(number))),
            WireType::Varint => {
                let value =
                    read_varint(cursor, language).map_err(|e| with_offset(e, start, language))?;
                fields.push(Field {
                    number,
                    wire,
                    offset: start,
                    raw: cursor.buf[start..cursor.pos].to_vec(),
                    value: Value::Varint(value),
                });
            }
            WireType::Fixed64 => {
                take(
                    cursor,
                    8,
                    language.text("64-bit 字段", "64-bit field"),
                    language,
                )
                .map_err(|e| with_offset(e, start, language))?;
                let mut buf = [0u8; 8];
                buf.copy_from_slice(&cursor.buf[cursor.pos - 8..cursor.pos]);
                fields.push(Field {
                    number,
                    wire,
                    offset: start,
                    raw: cursor.buf[start..cursor.pos].to_vec(),
                    value: Value::Fixed64(u64::from_le_bytes(buf)),
                });
            }
            WireType::Fixed32 => {
                take(
                    cursor,
                    4,
                    language.text("32-bit 字段", "32-bit field"),
                    language,
                )
                .map_err(|e| with_offset(e, start, language))?;
                let mut buf = [0u8; 4];
                buf.copy_from_slice(&cursor.buf[cursor.pos - 4..cursor.pos]);
                fields.push(Field {
                    number,
                    wire,
                    offset: start,
                    raw: cursor.buf[start..cursor.pos].to_vec(),
                    value: Value::Fixed32(u32::from_le_bytes(buf)),
                });
            }
            WireType::LengthDelimited => {
                let len =
                    read_varint(cursor, language).map_err(|e| with_offset(e, start, language))?;
                let len = usize::try_from(len).map_err(|_| {
                    with_offset(
                        format!(
                            "{} {len} {}",
                            language.text("长度前缀", "Length prefix"),
                            language.text("超出可用内存范围", "exceeds the available memory range")
                        ),
                        start,
                        language,
                    )
                })?;
                take(
                    cursor,
                    len,
                    language.text("length-delimited 字段", "length-delimited field"),
                    language,
                )
                .map_err(|e| with_offset(e, start, language))?;
                let payload_start = cursor.pos - len;
                let max_field_bytes = budget.limits().max_field_bytes;
                let preview_len = len.min(max_field_bytes);
                let payload = cursor.buf[payload_start..payload_start + preview_len].to_vec();
                let truncated = len > preview_len;
                if truncated {
                    budget.mark_limit(LimitKind::FieldBytes, max_field_bytes, len, preview_len);
                }
                let (text, text_truncated) = try_text(
                    &cursor.buf[payload_start..cursor.pos],
                    budget.limits().max_field_chars,
                    budget,
                );
                let complete_payload = &cursor.buf[payload_start..cursor.pos];

                fields.push(Field {
                    number,
                    wire,
                    offset: start,
                    raw: cursor.buf[start..payload_start + preview_len].to_vec(),
                    value: Value::Bytes {
                        // 已经是干净文本时不再提示 packed，避免误导。
                        packed: if text.is_some() || truncated {
                            None
                        } else {
                            try_packed(complete_payload, language, budget)
                        },
                        message: if truncated {
                            None
                        } else {
                            try_message(complete_payload, depth, language, budget)
                        },
                        text,
                        text_truncated,
                        raw: payload,
                        total_len: len,
                        truncated,
                    },
                });
            }
            WireType::StartGroup => {
                if budget.check_depth(depth + 1).is_err() {
                    return Ok((fields, Stop::Limit));
                }

                let (children, stop) = parse_fields(cursor, end, depth + 1, language, budget)
                    .map_err(|e| with_offset(e, start, language))?;

                match stop {
                    Stop::EndGroup(closed) if closed == number => {}
                    Stop::EndGroup(closed) => {
                        return Err(with_offset(
                            format!(
                                "{} #{number} {} #{closed}",
                                language.text("group 字段", "Group field"),
                                language.text(
                                    "被字段的 end-group 关闭",
                                    "was closed by the end-group of field"
                                )
                            ),
                            start,
                            language,
                        ));
                    }
                    Stop::End => {
                        return Err(with_offset(
                            format!(
                                "{} #{number} {}",
                                language.text("group 字段", "Group field"),
                                language.text("没有对应的 end-group", "has no matching end-group")
                            ),
                            start,
                            language,
                        ));
                    }
                    Stop::Limit => return Ok((fields, Stop::Limit)),
                }

                fields.push(Field {
                    number,
                    wire,
                    offset: start,
                    raw: cursor.buf[start..cursor.pos].to_vec(),
                    value: Value::Group(children),
                });
            }
        }
    }

    Ok((fields, Stop::End))
}

fn take(cursor: &mut Cursor<'_>, n: usize, what: &str, language: Language) -> Result<(), String> {
    if cursor.remaining() < n {
        return Err(format!(
            "{} {} {} {} {}, {}",
            what,
            language.text("需要", "needs"),
            n,
            language.text("字节，但只剩", "bytes, but only"),
            cursor.remaining(),
            language.text("字节", "remain")
        ));
    }

    cursor.pos += n;
    Ok(())
}

fn read_varint(cursor: &mut Cursor<'_>, language: Language) -> Result<u64, String> {
    let mut result = 0u64;

    for i in 0..10 {
        let Some(byte) = cursor.buf.get(cursor.pos) else {
            return Err(language
                .text(
                    "varint 在结束前耗尽了字节",
                    "Varint ran out of bytes before it ended",
                )
                .to_owned());
        };

        cursor.pos += 1;
        result |= u64::from(*byte & 0x7f) << (7 * i);

        if *byte & 0x80 == 0 {
            return Ok(result);
        }
    }

    Err(language
        .text(
            "varint 超过 10 字节，不是合法的 protobuf varint",
            "Varint exceeds 10 bytes and is not valid protobuf",
        )
        .to_owned())
}

fn with_offset(message: String, offset: usize, language: Language) -> String {
    format!(
        "{} {offset:#04x} ({offset}): {message}",
        language.text("偏移", "Offset")
    )
}

fn zigzag_decode(value: u64) -> i64 {
    ((value >> 1) as i64) ^ -((value & 1) as i64)
}

/// 判断字节是否像一段可读文本。
fn try_text(bytes: &[u8], max_chars: usize, budget: &mut ResourceBudget) -> (Option<String>, bool) {
    if bytes.is_empty() {
        return (Some(String::new()), false);
    }

    let shown = bytes.len().min(max_chars);
    if bytes.len() > max_chars {
        budget.mark_limit(LimitKind::FieldChars, max_chars, bytes.len(), shown);
    }
    if budget.checkpoint(shown.div_ceil(64).max(1)).is_err() {
        return (None, false);
    }

    let text = if bytes.len() <= max_chars {
        match std::str::from_utf8(bytes) {
            Ok(text) => text.to_owned(),
            Err(_) => return (None, false),
        }
    } else {
        match std::str::from_utf8(&bytes[..shown]) {
            Ok(text) => text.to_string(),
            Err(_) => return (None, false),
        }
    };
    let printable = text
        .chars()
        .all(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'));

    if printable {
        (Some(text), bytes.len() > shown)
    } else {
        (None, false)
    }
}

/// 尝试把 length-delimited 的载荷解析为嵌套消息。
fn try_message(
    bytes: &[u8],
    depth: usize,
    language: Language,
    budget: &mut ResourceBudget,
) -> Option<Vec<Field>> {
    if depth + 1 > budget.limits().max_depth {
        let _ = budget.check_depth(depth + 1);
        return None;
    }
    if bytes.is_empty() || budget.is_limited() {
        return None;
    }

    let mut cursor = Cursor { buf: bytes, pos: 0 };
    let (fields, stop) =
        parse_fields(&mut cursor, bytes.len(), depth + 1, language, budget).ok()?;
    if !matches!(stop, Stop::End) {
        return None;
    }

    // 一个字段都没有、或字段号明显越界，通常说明这只是普通字节串。
    let plausible =
        !fields.is_empty() && fields.iter().all(|f| (1..=536_870_911).contains(&f.number));

    plausible.then_some(fields)
}

/// 尝试把载荷解析为 packed 重复字段（一串连续 varint）。
fn try_packed(bytes: &[u8], language: Language, budget: &mut ResourceBudget) -> Option<Vec<u64>> {
    if bytes.is_empty() {
        return None;
    }

    let mut cursor = Cursor { buf: bytes, pos: 0 };
    let mut values = Vec::new();

    while cursor.pos < bytes.len() {
        if budget.checkpoint(1).is_err() {
            return None;
        }
        let value = read_varint(&mut cursor, language).ok()?;
        values.push(value);

        if values.len() > 256 {
            break;
        }
    }

    if cursor.pos != bytes.len() || values.len() < 2 {
        return None;
    }

    Some(values)
}

fn format_double(value: f64) -> String {
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value.is_infinite() {
        return if value > 0.0 { "Infinity" } else { "-Infinity" }.to_owned();
    }

    let text = format!("{value:?}");
    if text.contains('.') {
        text
    } else {
        format!("{text}.0")
    }
}

fn format_float(value: f32) -> String {
    format_double(f64::from(value))
}

fn hex_preview(bytes: &[u8], truncated: bool) -> String {
    const MAX: usize = 24;
    let shown = &bytes[..bytes.len().min(MAX)];
    let mut text = shown
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(" ");

    if bytes.len() > MAX || truncated {
        text.push_str(" …");
    }

    text
}

/// 扁平化后的字段行，供界面逐行渲染（避免模板递归）。
#[derive(Debug, Clone)]
pub struct Row {
    pub depth: usize,
    /// 字段路径，如 `1` 或 `1.3.2`。
    pub path: String,
    pub wire: String,
    pub kind: String,
    pub value: String,
    pub readings: Vec<Reading>,
    /// 含 tag 在内的完整字节。
    pub hex: String,
    pub offset: usize,
}

/// 把解析出的字段树摊平为行列表。
#[allow(dead_code)]
pub fn flatten(fields: &[Field], language: Language) -> Vec<Row> {
    let mut budget = ResourceBudget::unbounded();
    flatten_with_budget(fields, language, &mut budget).rows
}

pub struct FlattenResult {
    pub rows: Vec<Row>,
    pub limit: Option<LimitReport>,
}

pub fn flatten_with_budget(
    fields: &[Field],
    language: Language,
    budget: &mut ResourceBudget,
) -> FlattenResult {
    let mut rows = Vec::new();
    push_rows(fields, &mut rows, String::new(), 0, 0, language, budget);
    FlattenResult {
        rows,
        limit: budget.report(),
    }
}

fn push_rows(
    fields: &[Field],
    rows: &mut Vec<Row>,
    prefix: String,
    depth: usize,
    // `base`：子缓冲区在父缓冲区中的起始偏移，用于把偏移换算成绝对位置。
    base: usize,
    language: Language,
    budget: &mut ResourceBudget,
) -> bool {
    for field in fields {
        let path = if prefix.is_empty() {
            field.number.to_string()
        } else {
            format!("{prefix}.{}", field.number)
        };

        let (kind, value) = field.primary_reading(language);
        let readings = field.readings(language);
        let raw_truncated = matches!(
            &field.value,
            Value::Bytes {
                truncated: true,
                ..
            }
        );
        let hex = bounded_hex(&field.raw, raw_truncated, budget);
        let estimate = path.len()
            + kind.len()
            + value.len()
            + hex.len()
            + readings
                .iter()
                .map(|reading| reading.label.len() + reading.value.len())
                .sum::<usize>();

        if budget.reserve_row(estimate).is_err() {
            return false;
        }

        rows.push(Row {
            depth,
            path: path.clone(),
            wire: field.wire.name().to_owned(),
            kind,
            value,
            readings,
            hex,
            offset: base + field.offset,
        });

        match &field.value {
            // group 的子字段与本层共用缓冲区，偏移已经是绝对的。
            Value::Group(children) => {
                if !push_rows(children, rows, path, depth + 1, 0, language, budget) {
                    return false;
                }
            }
            // 嵌套消息是独立解析的子缓冲区，需要叠加父载荷的起始偏移。
            Value::Bytes {
                message: Some(children),
                raw,
                ..
            } => {
                let payload_start = field.offset + field.raw.len() - raw.len();
                if !push_rows(
                    children,
                    rows,
                    path,
                    depth + 1,
                    payload_start,
                    language,
                    budget,
                ) {
                    return false;
                }
            }
            _ => {}
        }
    }

    true
}

fn bounded_hex(bytes: &[u8], truncated: bool, budget: &mut ResourceBudget) -> String {
    let max_chars = budget.limits().max_field_chars;
    let marker_len = 3;
    let shown_chars = max_chars.saturating_sub(marker_len);
    let shown_bytes = bytes.len().min(shown_chars / 2);
    let mut text = hex::encode(&bytes[..shown_bytes]);
    if shown_bytes < bytes.len() || truncated {
        text.push_str("...");
    }
    if text.len() > max_chars {
        text.truncate(max_chars);
    }
    text
}

#[cfg(test)]
mod tests {
    #![allow(clippy::field_reassign_with_default)]

    use super::*;
    use crate::pb::limits::{LimitKind, ResourceLimits};

    fn bytes_of(hex: &str) -> Vec<u8> {
        hex::decode(hex).expect("测试用的十六进制应合法")
    }

    #[test]
    fn parses_scalar_fields() {
        // #1 string "hi"、#2 varint 150、#5 fixed32 1
        let fields = parse_message(&bytes_of("0a0268691096012d01000000"), Language::Chinese)
            .expect("应解析成功");

        assert_eq!(fields.len(), 3);
        assert_eq!(fields[0].number, 1);
        assert!(matches!(
            &fields[0].value,
            Value::Bytes { text: Some(t), .. } if t == "hi"
        ));
        assert!(matches!(fields[1].value, Value::Varint(150)));
        assert!(matches!(fields[2].value, Value::Fixed32(1)));
    }

    #[test]
    fn nested_message_becomes_candidate_with_absolute_offsets() {
        // 顶层 #3 是嵌套消息，内含 #1 string "sh"
        let fields = parse_message(
            &bytes_of("1a040a0273 68".replace(' ', "").as_str()),
            Language::Chinese,
        )
        .expect("应解析成功");

        let Value::Bytes { message, .. } = &fields[0].value else {
            panic!("#3 应是 length-delimited");
        };
        let nested = message.as_ref().expect("应识别为嵌套消息");
        assert_eq!(nested[0].number, 1);

        // 嵌套字段的偏移要换算回顶层缓冲区的绝对位置：tag(1) + len(1) = 2
        let rows = flatten(&fields, Language::Chinese);
        let child = rows.iter().find(|r| r.path == "3.1").expect("应有 3.1 行");
        assert_eq!(child.offset, 2);
        assert_eq!(child.depth, 1);
    }

    #[test]
    fn varint_offers_several_readings() {
        let fields = parse_message(&bytes_of("1001"), Language::Chinese).expect("应解析成功");
        let readings = fields[0].readings(Language::Chinese);

        let labels: Vec<&str> = readings.iter().map(|r| r.label.as_str()).collect();
        assert!(labels.contains(&"uint64"));
        assert!(labels.contains(&"int64"));
        // zigzag 解码：1 -> -1
        assert!(
            readings
                .iter()
                .any(|r| r.label == "sint64" && r.value == "-1")
        );
    }

    #[test]
    fn rejects_truncated_input() {
        // 声明 4 字节，实际只有 2 字节
        let err = parse_message(&bytes_of("1a046869"), Language::Chinese).expect_err("应报错");
        assert!(err.contains("偏移"), "错误里应带偏移信息：{err}");
    }

    #[test]
    fn limits_flattened_rows_but_keeps_processed_rows() {
        let mut bytes = Vec::new();
        for field in 1..=8u8 {
            bytes.push(field << 3);
            bytes.push(1);
        }

        let mut limits = ResourceLimits::default();
        limits.max_rows = 3;
        limits.max_duration = None;
        let mut budget = ResourceBudget::new(limits);
        let parsed = parse_message_with_budget(&bytes, Language::English, &mut budget)
            .expect("wire input should parse");
        let flattened = flatten_with_budget(&parsed.fields, Language::English, &mut budget);

        assert_eq!(flattened.rows.len(), 3);
        assert_eq!(
            flattened.limit.expect("row limit should be recorded").kind,
            LimitKind::RowCount
        );
    }

    #[test]
    fn limits_large_length_delimited_values_without_copying_the_full_preview() {
        let mut bytes = vec![0x0a, 32];
        bytes.extend(std::iter::repeat_n(b'a', 32));

        let mut limits = ResourceLimits::default();
        limits.max_field_bytes = 8;
        limits.max_field_chars = 16;
        limits.max_duration = None;
        let mut budget = ResourceBudget::new(limits);
        let parsed = parse_message_with_budget(&bytes, Language::English, &mut budget)
            .expect("wire input should parse");

        let Value::Bytes {
            raw,
            total_len,
            truncated,
            text_truncated,
            ..
        } = &parsed.fields[0].value
        else {
            panic!("expected a length-delimited value");
        };

        assert_eq!(*total_len, 32);
        assert!(*truncated);
        assert!(*text_truncated);
        assert!(raw.len() <= 8);
    }

    #[test]
    fn stops_nested_message_candidates_at_the_depth_budget() {
        fn nested(level: usize) -> Vec<u8> {
            if level == 0 {
                return vec![0x08, 1];
            }
            let child = nested(level - 1);
            let mut value = vec![0x0a, child.len() as u8];
            value.extend(child);
            value
        }

        let mut limits = ResourceLimits::default();
        limits.max_depth = 2;
        limits.max_duration = None;
        let mut budget = ResourceBudget::new(limits);
        let parsed = parse_message_with_budget(&nested(6), Language::English, &mut budget)
            .expect("deep input should return a bounded partial result");

        assert_eq!(
            parsed.limit.expect("depth limit should be recorded").kind,
            LimitKind::Depth
        );
    }
}
