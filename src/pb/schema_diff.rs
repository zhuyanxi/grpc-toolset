//! Bounded, descriptor-based comparison of two independent `.proto` schemas.

use std::collections::{BTreeMap, BTreeSet};

use prost_reflect::{EnumDescriptor, FieldDescriptor, Kind, MessageDescriptor};

use crate::{
    i18n::Language,
    pb::{limits::ResourceBudget, schema},
};

const COMPARISON_FILE: &str = "compatibility.proto";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RiskLevel {
    Wire,
    Review,
    Json,
}

impl RiskLevel {
    pub fn label(self, language: Language) -> &'static str {
        match self {
            Self::Wire => language.text("潜在 wire 风险", "Potential wire risk"),
            Self::Review => language.text("需人工核查", "Manual review"),
            Self::Json => language.text("JSON / 源码层变化", "JSON / source-level change"),
        }
    }

    pub fn class(self) -> &'static str {
        match self {
            Self::Wire => "compatibility-wire-risk",
            Self::Review => "compatibility-review",
            Self::Json => "compatibility-json-change",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindingKind {
    MessageAdded,
    MessageRemoved,
    FieldAdded,
    FieldRemoved,
    FieldNumberReused,
    WireTypeChanged,
    FieldKindChanged,
    CardinalityChanged,
    MapShapeChanged,
    OneofChanged,
    PresenceChanged,
    PackedEncodingChanged,
    FieldNameChanged,
    JsonNameChanged,
    EnumAdded,
    EnumRemoved,
    EnumValueAdded,
    EnumValueRemoved,
    EnumNumberReused,
    EnumValueRenumbered,
}

impl FindingKind {
    pub fn label(self, language: Language) -> &'static str {
        match self {
            Self::MessageAdded => language.text("新增消息", "Message added"),
            Self::MessageRemoved => language.text("删除消息", "Message removed"),
            Self::FieldAdded => language.text("新增字段", "Field added"),
            Self::FieldRemoved => language.text("删除字段", "Field removed"),
            Self::FieldNumberReused => language.text("字段号改作他用", "Field number repurposed"),
            Self::WireTypeChanged => language.text("wire 类型改变", "Wire type changed"),
            Self::FieldKindChanged => language.text("字段类型改变", "Field kind changed"),
            Self::CardinalityChanged => language.text("字段基数改变", "Cardinality changed"),
            Self::MapShapeChanged => language.text("Map 结构改变", "Map shape changed"),
            Self::OneofChanged => language.text("oneof 归属改变", "oneof membership changed"),
            Self::PresenceChanged => {
                language.text("presence 语义改变", "Presence semantics changed")
            }
            Self::PackedEncodingChanged => {
                language.text("packed 编码选项改变", "Packed encoding option changed")
            }
            Self::FieldNameChanged => language.text("字段源码名改变", "Source field name changed"),
            Self::JsonNameChanged => language.text("JSON 字段名改变", "JSON field name changed"),
            Self::EnumAdded => language.text("新增枚举", "Enum added"),
            Self::EnumRemoved => language.text("删除枚举", "Enum removed"),
            Self::EnumValueAdded => language.text("新增枚举值", "Enum value added"),
            Self::EnumValueRemoved => language.text("删除枚举值", "Enum value removed"),
            Self::EnumNumberReused => {
                language.text("枚举数值可能改义", "Enum number may be repurposed")
            }
            Self::EnumValueRenumbered => language.text("枚举数值改变", "Enum number changed"),
        }
    }

    fn risk(self) -> RiskLevel {
        match self {
            Self::FieldNumberReused
            | Self::WireTypeChanged
            | Self::EnumNumberReused
            | Self::EnumValueRenumbered => RiskLevel::Wire,
            Self::FieldNameChanged | Self::JsonNameChanged => RiskLevel::Json,
            _ => RiskLevel::Review,
        }
    }

    fn explanation(self, language: Language) -> &'static str {
        match self {
            Self::MessageAdded | Self::FieldAdded => language.text(
                "新增定义不自动判定为安全；旧客户端、JSON 映射及未知字段处理可能不同。",
                "An addition is not automatically safe; older clients, JSON mappings, and unknown-field handling may differ.",
            ),
            Self::MessageRemoved | Self::FieldRemoved => language.text(
                "删除定义可能影响旧数据、旧客户端或重新序列化；请核查部署方向和保留策略。",
                "Removal may affect stored data, older clients, or reserialization; review deployment direction and retention.",
            ),
            Self::FieldNumberReused => language.text(
                "同一字段号对应了不同字段名或结构；旧 wire 数据可能被新定义误读。",
                "The same field number now has a different name or shape; old wire data may be misinterpreted.",
            ),
            Self::WireTypeChanged => language.text(
                "字段号的 wire 编码类型改变，读写新旧版本可能不兼容。",
                "The wire encoding for this field number changed and may not interoperate across versions.",
            ),
            Self::FieldKindChanged => language.text(
                "protobuf 类型改变但 wire 类别相同；数值解释、范围或引用类型仍可能不同。",
                "The protobuf kind changed while the wire class stayed the same; value interpretation, range, or referenced type may differ.",
            ),
            Self::CardinalityChanged => language.text(
                "单值、repeated 或 required 语义改变；兼容性取决于读写方向和运行时。",
                "Singular, repeated, or required semantics changed; compatibility depends on direction and runtime.",
            ),
            Self::MapShapeChanged => language.text(
                "Map 与非 Map 结构或 key/value 类型改变；线格式与生成 API 都需核查。",
                "The map structure or key/value kind changed; review both wire data and generated APIs.",
            ),
            Self::OneofChanged => language.text(
                "字段的 oneof 分组改变，可能影响互斥字段和生成 API 的选择语义。",
                "The oneof grouping changed and may affect mutual exclusion or generated API selection semantics.",
            ),
            Self::PresenceChanged => language.text(
                "字段是否能区分未设置与默认值发生变化；这会影响 proto2/proto3 使用方。",
                "Whether an unset field can be distinguished from its default changed, affecting proto2/proto3 consumers.",
            ),
            Self::PackedEncodingChanged => language.text(
                "packed 选项改变；标准解析器通常接受两种表示，但自定义消费者需核查。",
                "The packed option changed; standard parsers usually accept both encodings, but custom consumers need review.",
            ),
            Self::FieldNameChanged => language.text(
                "字段号未变，wire 标识保持不变；源码标识改变，需检查生成代码引用。",
                "The field number is unchanged, so its wire identity is stable; review generated source references.",
            ),
            Self::JsonNameChanged => language.text(
                "字段号未变，wire 标识保持不变；JSON key 改变，可能影响 JSON 使用方。",
                "The field number is unchanged, so its wire identity is stable; the JSON key changed for JSON consumers.",
            ),
            Self::EnumAdded | Self::EnumValueAdded => language.text(
                "新增枚举定义或值可能遇到旧客户端的未知值处理差异，请检查运行时。",
                "New enum definitions or values may be handled differently by older clients; review runtime behavior.",
            ),
            Self::EnumRemoved | Self::EnumValueRemoved => language.text(
                "删除枚举定义或值可能改变旧数据的解释；核查持久化数据和 JSON 消费者。",
                "Removing an enum definition or value may change interpretation of existing data; review stored data and JSON consumers.",
            ),
            Self::EnumNumberReused => language.text(
                "数值仍可在线上传输，但符号名或业务含义改变；JSON 名称及旧数据解释可能变化。",
                "The number remains wire-encodable, but its symbolic name or meaning changed; JSON names and old data interpretation may differ.",
            ),
            Self::EnumValueRenumbered => language.text(
                "同名枚举值改用另一个数字，已编码数值将对应不同含义。",
                "The same enum value now uses a different number, changing the meaning of encoded values.",
            ),
        }
    }
}

#[derive(Debug, Clone)]
pub struct CompatibilityFinding {
    pub kind: FindingKind,
    pub risk: RiskLevel,
    pub path: String,
    pub before: String,
    pub after: String,
    pub explanation: String,
}

#[derive(Debug, Clone)]
pub struct SchemaCompatibility {
    pub findings: Vec<CompatibilityFinding>,
    pub old_messages: usize,
    pub new_messages: usize,
    pub old_enums: usize,
    pub new_enums: usize,
}

pub fn compare_proto_sources_with_budget(
    old_source: &str,
    new_source: &str,
    language: Language,
    budget: &mut ResourceBudget,
) -> Result<SchemaCompatibility, String> {
    if old_source.trim().is_empty() {
        return Err(language
            .text(
                "旧版 Schema 不能为空；未生成兼容性结论。",
                "The old schema is empty; no compatibility result was produced.",
            )
            .to_owned());
    }
    if new_source.trim().is_empty() {
        return Err(language
            .text(
                "新版 Schema 不能为空；未生成兼容性结论。",
                "The new schema is empty; no compatibility result was produced.",
            )
            .to_owned());
    }

    let total_chars = old_source
        .chars()
        .count()
        .saturating_add(new_source.chars().count());
    budget
        .check_schema_total_chars(total_chars)
        .and_then(|()| budget.check_schema_file_count(2))
        .map_err(|report| report.message(language))?;

    let old_schema = compile_side(old_source, true, language, budget)?;
    let new_schema = compile_side(new_source, false, language, budget)?;
    compare_schemas(&old_schema, &new_schema, language, budget)
}

fn compile_side(
    source: &str,
    old: bool,
    language: Language,
    budget: &mut ResourceBudget,
) -> Result<schema::Schema, String> {
    schema::compile_for_compatibility_with_budget(source, COMPARISON_FILE, language, budget)
        .map_err(|error| {
        if budget.is_limited() {
            error
        } else if old {
            language
                .text(
                    "旧版 Schema 编译失败。检查语法、类型引用和 import；未生成兼容性结论。",
                    "The old schema could not be compiled. Check syntax, type references, and imports; no compatibility result was produced.",
                )
                .to_owned()
        } else {
            language
                .text(
                    "新版 Schema 编译失败。检查语法、类型引用和 import；未生成兼容性结论。",
                    "The new schema could not be compiled. Check syntax, type references, and imports; no compatibility result was produced.",
                )
                .to_owned()
        }
        })
}

fn compare_schemas(
    old_schema: &schema::Schema,
    new_schema: &schema::Schema,
    language: Language,
    budget: &mut ResourceBudget,
) -> Result<SchemaCompatibility, String> {
    let old_messages = index_messages(
        old_schema.messages_in_file(COMPARISON_FILE),
        language,
        budget,
    )?;
    let new_messages = index_messages(
        new_schema.messages_in_file(COMPARISON_FILE),
        language,
        budget,
    )?;
    let old_enums = index_enums(old_schema.enums_in_file(COMPARISON_FILE), language, budget)?;
    let new_enums = index_enums(new_schema.enums_in_file(COMPARISON_FILE), language, budget)?;
    let mut findings = Vec::new();

    for name in old_messages
        .keys()
        .chain(new_messages.keys())
        .collect::<BTreeSet<_>>()
    {
        budget
            .checkpoint(1)
            .map_err(|report| report.message(language))?;
        match (old_messages.get(name), new_messages.get(name)) {
            (Some(old), Some(new)) => compare_message(old, new, language, budget, &mut findings)?,
            (Some(old), None) => push_finding(
                &mut findings,
                FindingKind::MessageRemoved,
                format!("message {}", old.full_name()),
                old.full_name().to_owned(),
                "-".to_owned(),
                language,
                budget,
            )?,
            (None, Some(new)) => push_finding(
                &mut findings,
                FindingKind::MessageAdded,
                format!("message {}", new.full_name()),
                "-".to_owned(),
                new.full_name().to_owned(),
                language,
                budget,
            )?,
            (None, None) => {}
        }
    }

    for name in old_enums
        .keys()
        .chain(new_enums.keys())
        .collect::<BTreeSet<_>>()
    {
        budget
            .checkpoint(1)
            .map_err(|report| report.message(language))?;
        match (old_enums.get(name), new_enums.get(name)) {
            (Some(old), Some(new)) => compare_enum(old, new, language, budget, &mut findings)?,
            (Some(old), None) => push_finding(
                &mut findings,
                FindingKind::EnumRemoved,
                format!("enum {}", old.full_name()),
                old.full_name().to_owned(),
                "-".to_owned(),
                language,
                budget,
            )?,
            (None, Some(new)) => push_finding(
                &mut findings,
                FindingKind::EnumAdded,
                format!("enum {}", new.full_name()),
                "-".to_owned(),
                new.full_name().to_owned(),
                language,
                budget,
            )?,
            (None, None) => {}
        }
    }

    Ok(SchemaCompatibility {
        findings,
        old_messages: old_messages.len(),
        new_messages: new_messages.len(),
        old_enums: old_enums.len(),
        new_enums: new_enums.len(),
    })
}

fn index_messages(
    descriptors: Vec<MessageDescriptor>,
    language: Language,
    budget: &mut ResourceBudget,
) -> Result<BTreeMap<String, MessageDescriptor>, String> {
    let mut indexed = BTreeMap::new();
    for message in descriptors {
        budget
            .checkpoint(1)
            .map_err(|report| report.message(language))?;
        indexed.insert(message.full_name().to_owned(), message);
    }
    Ok(indexed)
}

fn index_enums(
    descriptors: Vec<EnumDescriptor>,
    language: Language,
    budget: &mut ResourceBudget,
) -> Result<BTreeMap<String, EnumDescriptor>, String> {
    let mut indexed = BTreeMap::new();
    for enumeration in descriptors {
        budget
            .checkpoint(1)
            .map_err(|report| report.message(language))?;
        indexed.insert(enumeration.full_name().to_owned(), enumeration);
    }
    Ok(indexed)
}

fn compare_message(
    old: &MessageDescriptor,
    new: &MessageDescriptor,
    language: Language,
    budget: &mut ResourceBudget,
    findings: &mut Vec<CompatibilityFinding>,
) -> Result<(), String> {
    let old_fields = index_fields(old, language, budget)?;
    let new_fields = index_fields(new, language, budget)?;
    let name = old.full_name();

    for number in old_fields
        .keys()
        .chain(new_fields.keys())
        .collect::<BTreeSet<_>>()
    {
        budget
            .checkpoint(1)
            .map_err(|report| report.message(language))?;
        match (old_fields.get(number), new_fields.get(number)) {
            (Some(old_field), Some(new_field)) => {
                compare_field(name, old_field, new_field, language, budget, findings)?
            }
            (Some(field), None) => push_finding(
                findings,
                FindingKind::FieldRemoved,
                format!("{name}.{} (#{} )", field.name(), field.number()),
                describe_field(field),
                "-".to_owned(),
                language,
                budget,
            )?,
            (None, Some(field)) => push_finding(
                findings,
                FindingKind::FieldAdded,
                format!("{name}.{} (#{} )", field.name(), field.number()),
                "-".to_owned(),
                describe_field(field),
                language,
                budget,
            )?,
            (None, None) => {}
        }
    }
    Ok(())
}

fn index_fields(
    message: &MessageDescriptor,
    language: Language,
    budget: &mut ResourceBudget,
) -> Result<BTreeMap<u32, FieldDescriptor>, String> {
    let mut indexed = BTreeMap::new();
    for field in message.fields() {
        budget
            .reserve_field()
            .and_then(|()| budget.checkpoint(1))
            .map_err(|report| report.message(language))?;
        indexed.insert(field.number(), field);
    }
    Ok(indexed)
}

fn compare_field(
    message_name: &str,
    old: &FieldDescriptor,
    new: &FieldDescriptor,
    language: Language,
    budget: &mut ResourceBudget,
    findings: &mut Vec<CompatibilityFinding>,
) -> Result<(), String> {
    let path = format!("{message_name}.{} (#{} )", old.name(), old.number());
    let old_kind = field_kind(old);
    let new_kind = field_kind(new);
    let old_oneof = oneof_name(old);
    let new_oneof = oneof_name(new);
    let map_changed = old.is_map() != new.is_map() || map_signature(old) != map_signature(new);
    let field_shape_changed = old_kind != new_kind
        || old.cardinality() != new.cardinality()
        || map_changed
        || old_oneof != new_oneof
        || old.supports_presence() != new.supports_presence();

    if old.name() != new.name() && field_shape_changed {
        push_finding(
            findings,
            FindingKind::FieldNumberReused,
            path.clone(),
            describe_field(old),
            describe_field(new),
            language,
            budget,
        )?;
    }
    if old.kind().wire_type() != new.kind().wire_type() || old.is_group() != new.is_group() {
        push_finding(
            findings,
            FindingKind::WireTypeChanged,
            path.clone(),
            format!("{} · {}", wire_kind(old), old_kind),
            format!("{} · {}", wire_kind(new), new_kind),
            language,
            budget,
        )?;
    } else if old_kind != new_kind && !map_changed {
        push_finding(
            findings,
            FindingKind::FieldKindChanged,
            path.clone(),
            old_kind.clone(),
            new_kind.clone(),
            language,
            budget,
        )?;
    }
    if old.cardinality() != new.cardinality() {
        push_finding(
            findings,
            FindingKind::CardinalityChanged,
            path.clone(),
            cardinality_name(old),
            cardinality_name(new),
            language,
            budget,
        )?;
    }
    if map_changed {
        push_finding(
            findings,
            FindingKind::MapShapeChanged,
            path.clone(),
            map_signature(old)
                .map(|(key, value)| format!("map<{key}, {value}>"))
                .unwrap_or_else(|| field_kind(old)),
            map_signature(new)
                .map(|(key, value)| format!("map<{key}, {value}>"))
                .unwrap_or_else(|| field_kind(new)),
            language,
            budget,
        )?;
    }
    if old_oneof != new_oneof {
        push_finding(
            findings,
            FindingKind::OneofChanged,
            path.clone(),
            old_oneof.unwrap_or_else(|| "-".to_owned()),
            new_oneof.unwrap_or_else(|| "-".to_owned()),
            language,
            budget,
        )?;
    }
    if old.supports_presence() != new.supports_presence() {
        push_finding(
            findings,
            FindingKind::PresenceChanged,
            path.clone(),
            old.supports_presence().to_string(),
            new.supports_presence().to_string(),
            language,
            budget,
        )?;
    }
    if old.is_packed() != new.is_packed() {
        push_finding(
            findings,
            FindingKind::PackedEncodingChanged,
            path.clone(),
            old.is_packed().to_string(),
            new.is_packed().to_string(),
            language,
            budget,
        )?;
    }
    if old.name() != new.name() {
        let kind = if old.json_name() != new.json_name() {
            FindingKind::JsonNameChanged
        } else {
            FindingKind::FieldNameChanged
        };
        push_finding(
            findings,
            kind,
            path,
            format!("{} · JSON `{}`", old.name(), old.json_name()),
            format!("{} · JSON `{}`", new.name(), new.json_name()),
            language,
            budget,
        )?;
    } else if old.json_name() != new.json_name() {
        push_finding(
            findings,
            FindingKind::JsonNameChanged,
            path,
            old.json_name().to_owned(),
            new.json_name().to_owned(),
            language,
            budget,
        )?;
    }
    Ok(())
}

fn compare_enum(
    old: &EnumDescriptor,
    new: &EnumDescriptor,
    language: Language,
    budget: &mut ResourceBudget,
    findings: &mut Vec<CompatibilityFinding>,
) -> Result<(), String> {
    let old_values = index_enum_values(old, language, budget)?;
    let new_values = index_enum_values(new, language, budget)?;
    let old_names = values_by_name(&old_values);
    let new_names = values_by_name(&new_values);
    let mut moved_names = BTreeSet::new();

    for (name, old_number) in &old_names {
        if let Some(new_number) = new_names.get(name)
            && old_number != new_number
        {
            moved_names.insert(name.clone());
            push_finding(
                findings,
                FindingKind::EnumValueRenumbered,
                format!("{}.{}", old.full_name(), name),
                old_number.to_string(),
                new_number.to_string(),
                language,
                budget,
            )?;
        }
    }

    for number in old_values
        .keys()
        .chain(new_values.keys())
        .collect::<BTreeSet<_>>()
    {
        budget
            .checkpoint(1)
            .map_err(|report| report.message(language))?;
        let old_at_number = old_values.get(number).cloned().unwrap_or_default();
        let new_at_number = new_values.get(number).cloned().unwrap_or_default();
        let removed = old_at_number
            .difference(&new_at_number)
            .cloned()
            .collect::<BTreeSet<_>>();
        let added = new_at_number
            .difference(&old_at_number)
            .cloned()
            .collect::<BTreeSet<_>>();
        if !removed.is_empty() && !added.is_empty() {
            push_finding(
                findings,
                FindingKind::EnumNumberReused,
                format!("{} #{number}", old.full_name()),
                removed.into_iter().collect::<Vec<_>>().join(", "),
                added.into_iter().collect::<Vec<_>>().join(", "),
                language,
                budget,
            )?;
            continue;
        }

        let old_at_number = old_at_number
            .into_iter()
            .filter(|name| !moved_names.contains(name))
            .collect::<BTreeSet<_>>();
        let new_at_number = new_at_number
            .into_iter()
            .filter(|name| !moved_names.contains(name))
            .collect::<BTreeSet<_>>();
        for name in old_at_number.difference(&new_at_number) {
            push_finding(
                findings,
                FindingKind::EnumValueRemoved,
                format!("{}.{}", old.full_name(), name),
                format!("{name} = {number}"),
                "-".to_owned(),
                language,
                budget,
            )?;
        }
        for name in new_at_number.difference(&old_at_number) {
            push_finding(
                findings,
                FindingKind::EnumValueAdded,
                format!("{}.{}", new.full_name(), name),
                "-".to_owned(),
                format!("{name} = {number}"),
                language,
                budget,
            )?;
        }
    }
    Ok(())
}

fn index_enum_values(
    enumeration: &EnumDescriptor,
    language: Language,
    budget: &mut ResourceBudget,
) -> Result<BTreeMap<i32, BTreeSet<String>>, String> {
    let mut values = BTreeMap::<i32, BTreeSet<String>>::new();
    for value in enumeration.values() {
        budget
            .reserve_field()
            .and_then(|()| budget.checkpoint(1))
            .map_err(|report| report.message(language))?;
        values
            .entry(value.number())
            .or_default()
            .insert(value.name().to_owned());
    }
    Ok(values)
}

fn values_by_name(values: &BTreeMap<i32, BTreeSet<String>>) -> BTreeMap<String, i32> {
    values
        .iter()
        .flat_map(|(number, names)| names.iter().map(move |name| (name.clone(), *number)))
        .collect()
}

fn push_finding(
    findings: &mut Vec<CompatibilityFinding>,
    kind: FindingKind,
    path: String,
    before: String,
    after: String,
    language: Language,
    budget: &mut ResourceBudget,
) -> Result<(), String> {
    let explanation = kind.explanation(language).to_owned();
    let estimated_chars = path.len() + before.len() + after.len() + explanation.len() + 48;
    budget
        .reserve_row(estimated_chars)
        .map_err(|report| report.message(language))?;
    findings.push(CompatibilityFinding {
        kind,
        risk: kind.risk(),
        path,
        before,
        after,
        explanation,
    });
    Ok(())
}

fn describe_field(field: &FieldDescriptor) -> String {
    format!(
        "#{} {}: {} ({})",
        field.number(),
        field.name(),
        field_kind(field),
        cardinality_name(field)
    )
}

fn field_kind(field: &FieldDescriptor) -> String {
    if let Some((key, value)) = map_signature(field) {
        format!("map<{key}, {value}>")
    } else {
        kind_name(&field.kind())
    }
}

fn kind_name(kind: &Kind) -> String {
    match kind {
        Kind::Message(message) => format!("message {}", message.full_name()),
        Kind::Enum(enumeration) => format!("enum {}", enumeration.full_name()),
        scalar => format!("{scalar:?}").to_lowercase(),
    }
}

fn map_signature(field: &FieldDescriptor) -> Option<(String, String)> {
    if !field.is_map() {
        return None;
    }
    let Kind::Message(entry) = field.kind() else {
        return None;
    };
    let key = entry.map_entry_key_field();
    let value = entry.map_entry_value_field();
    Some((kind_name(&key.kind()), kind_name(&value.kind())))
}

fn wire_kind(field: &FieldDescriptor) -> &'static str {
    if field.is_group() {
        return "group";
    }
    match field.kind() {
        Kind::Double | Kind::Fixed64 | Kind::Sfixed64 => "64-bit",
        Kind::Float | Kind::Fixed32 | Kind::Sfixed32 => "32-bit",
        Kind::String | Kind::Bytes | Kind::Message(_) => "length-delimited",
        _ => "varint",
    }
}

fn cardinality_name(field: &FieldDescriptor) -> String {
    format!("{:?}", field.cardinality()).to_lowercase()
}

fn oneof_name(field: &FieldDescriptor) -> Option<String> {
    if field
        .field_descriptor_proto()
        .proto3_optional
        .unwrap_or(false)
    {
        return None;
    }
    field
        .containing_oneof()
        .map(|oneof| oneof.name().to_owned())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::field_reassign_with_default)]

    use super::*;
    use crate::pb::limits::{LimitKind, ResourceLimits};

    fn compare(old: &str, new: &str) -> SchemaCompatibility {
        let mut limits = ResourceLimits::default();
        limits.max_duration = None;
        compare_proto_sources_with_budget(
            old,
            new,
            Language::English,
            &mut ResourceBudget::new(limits),
        )
        .expect("both schemas should compile")
    }

    fn finding(result: &SchemaCompatibility, kind: FindingKind) -> &CompatibilityFinding {
        result
            .findings
            .iter()
            .find(|finding| finding.kind == kind)
            .expect("expected compatibility finding")
    }

    #[test]
    fn identical_schemas_have_no_detected_changes() {
        let source = r#"syntax = "proto3"; package fixture;
message Request { string name = 1; }
enum State { STATE_UNSPECIFIED = 0; STATE_READY = 1; }
"#;
        let result = compare(source, source);
        assert!(result.findings.is_empty());
        assert_eq!(result.old_messages, 1);
        assert_eq!(result.old_enums, 1);
    }

    #[test]
    fn classifies_wire_and_same_wire_type_changes_separately() {
        let old = "syntax = \"proto3\"; package fixture; message Request { int32 id = 1; }";
        let new = "syntax = \"proto3\"; package fixture; message Request { string id = 1; }";
        let result = compare(old, new);
        assert_eq!(
            finding(&result, FindingKind::WireTypeChanged).risk,
            RiskLevel::Wire
        );

        let old = "syntax = \"proto3\"; package fixture; message Request { int32 id = 1; }";
        let new = "syntax = \"proto3\"; package fixture; message Request { sint32 id = 1; }";
        let result = compare(old, new);
        assert_eq!(
            finding(&result, FindingKind::FieldKindChanged).risk,
            RiskLevel::Review
        );
        assert!(
            !result
                .findings
                .iter()
                .any(|finding| finding.kind == FindingKind::WireTypeChanged)
        );
    }

    #[test]
    fn separates_json_rename_from_wire_identity_and_detects_reuse() {
        let old = "syntax = \"proto3\"; package fixture; message Request { string old_name = 1; }";
        let new = "syntax = \"proto3\"; package fixture; message Request { string new_name = 1; }";
        let result = compare(old, new);
        assert_eq!(
            finding(&result, FindingKind::JsonNameChanged).risk,
            RiskLevel::Json
        );
        assert!(
            !result
                .findings
                .iter()
                .any(|finding| finding.kind == FindingKind::WireTypeChanged)
        );

        let old = "syntax = \"proto3\"; package fixture; message Request { int32 id = 1; }";
        let new = "syntax = \"proto3\"; package fixture; message Request { string label = 1; }";
        let result = compare(old, new);
        assert_eq!(
            finding(&result, FindingKind::FieldNumberReused).risk,
            RiskLevel::Wire
        );
    }

    #[test]
    fn reports_cardinality_oneof_map_and_presence_changes() {
        let old = r#"syntax = "proto3"; package fixture;
message Request { string value = 1; }"#;
        let new = r#"syntax = "proto3"; package fixture;
message Request { repeated string value = 1; }"#;
        assert!(
            compare(old, new)
                .findings
                .iter()
                .any(|finding| finding.kind == FindingKind::CardinalityChanged)
        );

        let old = r#"syntax = "proto3"; package fixture;
message Request { string value = 1; string other = 2; }"#;
        let new = r#"syntax = "proto3"; package fixture;
message Request { oneof choice { string value = 1; string other = 2; } }"#;
        assert!(
            compare(old, new)
                .findings
                .iter()
                .any(|finding| finding.kind == FindingKind::OneofChanged)
        );

        let old = r#"syntax = "proto3"; package fixture;
message Request { map<string, int32> values = 1; }"#;
        let new = r#"syntax = "proto3"; package fixture;
message Request { map<string, string> values = 1; }"#;
        assert!(
            compare(old, new)
                .findings
                .iter()
                .any(|finding| finding.kind == FindingKind::MapShapeChanged)
        );

        let old = r#"syntax = "proto3"; package fixture;
message Request { map<string, int32> values = 1; }"#;
        let new = r#"syntax = "proto3"; package fixture;
message Entry { string name = 1; }
message Request { repeated Entry values = 1; }"#;
        let result = compare(old, new);
        assert!(
            result
                .findings
                .iter()
                .any(|finding| finding.kind == FindingKind::MapShapeChanged)
        );
        let added_messages = result
            .findings
            .iter()
            .filter(|finding| finding.kind == FindingKind::MessageAdded)
            .collect::<Vec<_>>();
        assert_eq!(added_messages.len(), 1);
        assert!(added_messages[0].path.contains("fixture.Entry"));
        assert!(!added_messages[0].path.contains("ValuesEntry"));

        let old = r#"syntax = "proto2"; package fixture;
message Request { optional int32 value = 1; }"#;
        let new = r#"syntax = "proto3"; package fixture;
message Request { int32 value = 1; }"#;
        assert!(
            compare(old, new)
                .findings
                .iter()
                .any(|finding| finding.kind == FindingKind::PresenceChanged)
        );
    }

    #[test]
    fn detects_enum_number_reuse_and_renumbering() {
        let old = r#"syntax = "proto3"; package fixture;
enum State { STATE_UNSPECIFIED = 0; STATE_READY = 1; }"#;
        let new = r#"syntax = "proto3"; package fixture;
enum State { STATE_UNSPECIFIED = 0; STATE_DONE = 1; }"#;
        assert_eq!(
            finding(&compare(old, new), FindingKind::EnumNumberReused).risk,
            RiskLevel::Wire
        );

        let new = r#"syntax = "proto3"; package fixture;
enum State { STATE_UNSPECIFIED = 0; STATE_READY = 2; }"#;
        assert_eq!(
            finding(&compare(old, new), FindingKind::EnumValueRenumbered).risk,
            RiskLevel::Wire
        );
    }

    #[test]
    fn compile_failures_and_shared_budget_never_return_compatibility() {
        let error = compare_proto_sources_with_budget(
            "this is not a schema",
            "syntax = \"proto3\"; message New {}",
            Language::English,
            &mut ResourceBudget::unbounded(),
        )
        .expect_err("invalid old schema must fail closed");
        assert!(error.contains("old schema could not be compiled"));
        assert!(!error.contains("this is not a schema"));

        let error = compare_proto_sources_with_budget(
            "syntax = \"proto3\"; message Old {}",
            "this is not a schema",
            Language::English,
            &mut ResourceBudget::unbounded(),
        )
        .expect_err("invalid new schema must fail closed");
        assert!(error.contains("new schema could not be compiled"));
        assert!(!error.contains("this is not a schema"));

        let error = compare_proto_sources_with_budget(
            "syntax = \"proto3\"; import \"missing.proto\"; message Old {}",
            "syntax = \"proto3\"; message New {}",
            Language::English,
            &mut ResourceBudget::unbounded(),
        )
        .expect_err("missing imports must fail closed");
        assert!(error.contains("old schema could not be compiled"));

        let mut limits = ResourceLimits::default();
        limits.max_schema_total_chars = 8;
        limits.max_duration = None;
        let mut budget = ResourceBudget::new(limits);
        let error = compare_proto_sources_with_budget(
            "syntax = \"proto3\"; message A {}",
            "syntax = \"proto3\"; message B {}",
            Language::English,
            &mut budget,
        )
        .expect_err("combined schema budget must reject oversized input");
        assert!(error.contains("total schema characters"));
        assert_eq!(
            budget.report().expect("budget report").kind,
            LimitKind::SchemaTotalChars
        );

        let mut limits = ResourceLimits::default();
        limits.max_rows = 2;
        limits.max_duration = None;
        let mut budget = ResourceBudget::new(limits);
        let error = compare_proto_sources_with_budget(
            "syntax = \"proto3\"; message Request { string old_name = 1; }",
            "syntax = \"proto3\"; message Request { string new_name = 1; }",
            Language::English,
            &mut budget,
        )
        .expect_err("finding row budget must fail without a compatibility result");
        assert!(error.contains("Result limited"));
        assert_eq!(
            budget.report().expect("row budget").kind,
            LimitKind::RowCount
        );
    }
}
