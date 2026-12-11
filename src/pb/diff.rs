//! Bounded schema-free comparison of protobuf wire payloads.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::{
    i18n::Language,
    pb::{
        codec, frame,
        limits::{LimitReport, ResourceBudget},
        wire::{self, Field, Value},
    },
};

const RAW_PREVIEW_BYTES: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Unchanged,
    Added,
    Removed,
    Changed,
    Uncertain,
}

impl ChangeKind {
    pub fn label(self, language: Language) -> &'static str {
        match self {
            Self::Unchanged => language.text("未变", "Unchanged"),
            Self::Added => language.text("新增", "Added"),
            Self::Removed => language.text("删除", "Removed"),
            Self::Changed => language.text("改变", "Changed"),
            Self::Uncertain => language.text("不确定", "Uncertain"),
        }
    }

    pub fn class(self) -> &'static str {
        match self {
            Self::Unchanged => "diff-unchanged",
            Self::Added => "diff-added",
            Self::Removed => "diff-removed",
            Self::Changed => "diff-changed",
            Self::Uncertain => "diff-uncertain",
        }
    }
}

#[derive(Debug, Clone)]
pub struct FieldSide {
    pub wire: String,
    pub offset: Option<usize>,
    pub payload_offset: usize,
    pub raw_hex: String,
    pub value: String,
}

#[derive(Debug, Clone)]
pub struct FieldDifference {
    pub path: String,
    pub status: ChangeKind,
    pub heuristic: bool,
    pub left: Option<FieldSide>,
    pub right: Option<FieldSide>,
}

#[derive(Debug, Clone)]
pub struct FrameDifference {
    pub index: usize,
    pub left_offset: Option<usize>,
    pub right_offset: Option<usize>,
    pub left_issue: Option<String>,
    pub right_issue: Option<String>,
    pub fields: Vec<FieldDifference>,
}

#[derive(Debug, Clone)]
pub struct PayloadDifference {
    pub left_bytes: usize,
    pub right_bytes: usize,
    pub left_framed: bool,
    pub right_framed: bool,
    pub frames: Vec<FrameDifference>,
    pub complete: bool,
    pub limit: Option<LimitReport>,
}

struct ParsedFrame {
    offset: usize,
    payload_offset: Option<usize>,
    fields: Vec<Field>,
    issue: Option<String>,
    complete: bool,
}

struct ParsedPayload {
    bytes: usize,
    framed: bool,
    frames: Vec<ParsedFrame>,
    complete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct FieldPath(Vec<(u64, usize)>);

impl FieldPath {
    fn display(&self) -> String {
        self.0
            .iter()
            .map(|(number, occurrence)| format!("{number}[{occurrence}]"))
            .collect::<Vec<_>>()
            .join(".")
    }
}

struct IndexedField<'a> {
    field: &'a Field,
    offset: Option<usize>,
    heuristic: bool,
}

pub fn compare_payloads(
    left_input: &str,
    right_input: &str,
    encoding: &str,
    framing: &str,
    compression: &str,
    language: Language,
    budget: &mut ResourceBudget,
) -> Result<PayloadDifference, String> {
    let total_input_chars = left_input
        .chars()
        .count()
        .saturating_add(right_input.chars().count());
    budget
        .check_input_chars(total_input_chars)
        .map_err(|report| report.message(language))?;

    let encoding = codec::Encoding::parse(encoding);
    let left_bytes = codec::decode_with_budget(left_input, encoding, language, budget)
        .map_err(|error| format!("{}: {error}", language.text("左侧输入", "Left input")))?;
    let right_bytes = codec::decode_with_budget(right_input, encoding, language, budget)
        .map_err(|error| format!("{}: {error}", language.text("右侧输入", "Right input")))?;
    budget
        .check_payload_bytes(left_bytes.len().saturating_add(right_bytes.len()))
        .map_err(|report| report.message(language))?;

    let left = parse_payload_bytes(&left_bytes, framing, compression, language, budget)?;
    let right = parse_payload_bytes(&right_bytes, framing, compression, language, budget)?;
    let frame_count = left.frames.len().max(right.frames.len());
    let mut frames = Vec::with_capacity(frame_count);
    let mut complete = left.complete && right.complete;

    for frame_index in 0..frame_count {
        let left_frame = left.frames.get(frame_index);
        let right_frame = right.frames.get(frame_index);
        let left_fields = left_frame.and_then(|frame| {
            index_fields(&frame.fields, frame.payload_offset, false, budget).ok()
        });
        let right_fields = right_frame.and_then(|frame| {
            index_fields(&frame.fields, frame.payload_offset, false, budget).ok()
        });
        let left_fields = left_fields.unwrap_or_default();
        let right_fields = right_fields.unwrap_or_default();
        let keys: BTreeSet<_> = left_fields
            .keys()
            .chain(right_fields.keys())
            .cloned()
            .collect();
        let mut fields = Vec::new();
        let left_context_complete = left_frame.map_or(left.complete, |frame| frame.complete);
        let right_context_complete = right_frame.map_or(right.complete, |frame| frame.complete);

        let mut row_budget_exhausted = false;
        for key in keys {
            let left_field = left_fields.get(&key);
            let right_field = right_fields.get(&key);
            let heuristic = left_field.is_some_and(|field| field.heuristic)
                || right_field.is_some_and(|field| field.heuristic);
            let left_side = left_field.map(|field| field_side(field, language));
            let right_side = right_field.map(|field| field_side(field, language));
            let status = compare_field_status(
                left_field,
                right_field,
                left_context_complete,
                right_context_complete,
                heuristic,
            );
            let path = key.display();
            let estimated_chars = path.len()
                + left_side
                    .as_ref()
                    .map_or(0, |side| side.raw_hex.len() + side.value.len())
                + right_side
                    .as_ref()
                    .map_or(0, |side| side.raw_hex.len() + side.value.len())
                + 32;
            if budget.reserve_row(estimated_chars).is_err() {
                complete = false;
                row_budget_exhausted = true;
                break;
            }
            fields.push(FieldDifference {
                path,
                status,
                heuristic,
                left: left_side,
                right: right_side,
            });
        }

        let left_issue = left_frame
            .and_then(|frame| frame.issue.clone())
            .or_else(|| {
                (left_frame.is_none() && left.complete).then(|| {
                    language
                        .text("左侧缺少该帧", "Frame is missing on the left")
                        .to_owned()
                })
            });
        let right_issue = right_frame
            .and_then(|frame| frame.issue.clone())
            .or_else(|| {
                (right_frame.is_none() && right.complete).then(|| {
                    language
                        .text("右侧缺少该帧", "Frame is missing on the right")
                        .to_owned()
                })
            });
        if left_issue.is_some() || right_issue.is_some() {
            complete = false;
        }
        frames.push(FrameDifference {
            index: frame_index,
            left_offset: left_frame.map(|frame| frame.offset),
            right_offset: right_frame.map(|frame| frame.offset),
            left_issue,
            right_issue,
            fields,
        });
        if row_budget_exhausted {
            break;
        }
    }

    let limit = budget.report();
    Ok(PayloadDifference {
        left_bytes: left.bytes,
        right_bytes: right.bytes,
        left_framed: left.framed,
        right_framed: right.framed,
        frames,
        complete: complete && limit.is_none(),
        limit,
    })
}

fn parse_payload_bytes(
    bytes: &[u8],
    framing: &str,
    compression: &str,
    language: Language,
    budget: &mut ResourceBudget,
) -> Result<ParsedPayload, String> {
    let framed = match framing {
        "framed" => true,
        "raw" => false,
        _ => frame::looks_framed(bytes),
    };
    if !framed {
        let (fields, issue, complete) = parse_message(bytes, language, budget);
        return Ok(ParsedPayload {
            bytes: bytes.len(),
            framed: false,
            complete,
            frames: vec![ParsedFrame {
                offset: 0,
                payload_offset: Some(0),
                fields,
                issue,
                complete,
            }],
        });
    }

    let parsed = frame::parse_frames_with_budget(bytes, language, budget);
    let mut complete = parsed.limit.is_none();
    let mut frames = Vec::with_capacity(parsed.frames.len());
    for raw in parsed.frames {
        if let Some(problem) = raw.problem {
            complete = false;
            frames.push(ParsedFrame {
                offset: raw.offset,
                payload_offset: None,
                fields: Vec::new(),
                issue: Some(problem),
                complete: false,
            });
            continue;
        }

        let (payload, payload_offset, issue, complete_mapping) =
            if raw.compressed {
                if compression != "gzip" {
                    (
                    Vec::new(),
                    None,
                    Some(language.text(
                        "压缩帧未解压；比较结果不完整。",
                        "Compressed frame was not decompressed; comparison is incomplete.",
                    ).to_owned()),
                    false,
                )
                } else {
                    match frame::decompress_gzip_with_budget(&raw.payload, budget) {
                        Ok(decoded) => (decoded, None, None, true),
                        Err(error) => (Vec::new(), None, Some(error.message(language)), false),
                    }
                }
            } else {
                (raw.payload, Some(raw.offset + 5), None, true)
            };

        if let Some(issue) = issue {
            complete = false;
            frames.push(ParsedFrame {
                offset: raw.offset,
                payload_offset,
                fields: Vec::new(),
                issue: Some(issue),
                complete: false,
            });
            continue;
        }

        let (fields, parse_issue, parsed_complete) = parse_message(&payload, language, budget);
        let frame_complete = complete_mapping && parsed_complete;
        complete &= frame_complete;
        frames.push(ParsedFrame {
            offset: raw.offset,
            payload_offset,
            fields,
            issue: parse_issue,
            complete: frame_complete,
        });
    }

    Ok(ParsedPayload {
        bytes: bytes.len(),
        framed: true,
        frames,
        complete: complete && budget.report().is_none(),
    })
}

fn parse_message(
    bytes: &[u8],
    language: Language,
    budget: &mut ResourceBudget,
) -> (Vec<Field>, Option<String>, bool) {
    match wire::parse_message_with_budget(bytes, language, budget) {
        Ok(parsed) => {
            let complete = parsed.limit.is_none();
            let issue = parsed.limit.map(|report| report.message(language));
            (parsed.fields, issue, complete)
        }
        Err(error) => (Vec::new(), Some(error), false),
    }
}

fn compare_field_status(
    left: Option<&IndexedField<'_>>,
    right: Option<&IndexedField<'_>>,
    left_complete: bool,
    right_complete: bool,
    heuristic: bool,
) -> ChangeKind {
    match (left, right) {
        (Some(left), Some(right))
            if !field_raw_complete(left.field) || !field_raw_complete(right.field) =>
        {
            ChangeKind::Uncertain
        }
        (Some(_), Some(_)) if heuristic => ChangeKind::Uncertain,
        (Some(left), Some(right))
            if left.field.wire == right.field.wire && left.field.raw == right.field.raw =>
        {
            ChangeKind::Unchanged
        }
        (Some(_), Some(_)) => ChangeKind::Changed,
        (Some(field), None) if right_complete && !heuristic && field_raw_complete(field.field) => {
            ChangeKind::Removed
        }
        (None, Some(field)) if left_complete && !heuristic && field_raw_complete(field.field) => {
            ChangeKind::Added
        }
        _ => ChangeKind::Uncertain,
    }
}

fn field_raw_complete(field: &Field) -> bool {
    !matches!(
        field.value,
        Value::Bytes {
            truncated: true,
            ..
        }
    )
}

fn field_side(indexed: &IndexedField<'_>, language: Language) -> FieldSide {
    let shown = &indexed.field.raw[..indexed.field.raw.len().min(RAW_PREVIEW_BYTES)];
    let mut raw_hex = hex::encode(shown);
    if shown.len() < indexed.field.raw.len() || !field_raw_complete(indexed.field) {
        raw_hex.push_str("...");
    }
    let (kind, value) = indexed.field.primary_reading(language);
    FieldSide {
        wire: indexed.field.wire.name().to_owned(),
        offset: indexed.offset,
        payload_offset: indexed.field.offset,
        raw_hex,
        value: format!("{kind}: {value}"),
    }
}

fn index_fields<'a>(
    fields: &'a [Field],
    base_offset: Option<usize>,
    heuristic: bool,
    budget: &mut ResourceBudget,
) -> Result<BTreeMap<FieldPath, IndexedField<'a>>, LimitReport> {
    fn visit<'a>(
        fields: &'a [Field],
        prefix: &FieldPath,
        base_offset: Option<usize>,
        heuristic: bool,
        budget: &mut ResourceBudget,
        result: &mut BTreeMap<FieldPath, IndexedField<'a>>,
    ) -> Result<(), LimitReport> {
        let mut occurrences = HashMap::<u64, usize>::new();
        for field in fields {
            budget.checkpoint(1)?;
            let occurrence = occurrences.entry(field.number).or_default();
            *occurrence += 1;
            let mut path = prefix.0.clone();
            path.push((field.number, *occurrence));
            let key = FieldPath(path);
            result.insert(
                key.clone(),
                IndexedField {
                    field,
                    offset: base_offset.map(|base| base.saturating_add(field.offset)),
                    heuristic,
                },
            );
            match &field.value {
                Value::Bytes {
                    raw,
                    truncated: false,
                    message: Some(children),
                    ..
                } => {
                    let child_base = base_offset.map(|base| {
                        base.saturating_add(field.offset)
                            .saturating_add(field.raw.len().saturating_sub(raw.len()))
                    });
                    visit(children, &key, child_base, true, budget, result)?;
                }
                Value::Group(children) => {
                    visit(children, &key, base_offset, heuristic, budget, result)?
                }
                _ => {}
            }
        }
        Ok(())
    }
    let mut result = BTreeMap::new();
    visit(
        fields,
        &FieldPath(Vec::new()),
        base_offset,
        heuristic,
        budget,
        &mut result,
    )?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::field_reassign_with_default)]

    use super::*;
    use crate::pb::limits::{LimitKind, ResourceLimits};

    fn framed(payload: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(payload.len() + 5);
        bytes.push(0);
        bytes.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        bytes.extend_from_slice(payload);
        bytes
    }

    #[test]
    fn compares_raw_fields_by_occurrence_and_original_bytes() {
        let mut budget = ResourceBudget::unbounded();
        let result = compare_payloads(
            "0a 01 61 0a 01 62 10 01",
            "0a 01 61 0a 01 63 18 01",
            "hex",
            "raw",
            "identity",
            Language::English,
            &mut budget,
        )
        .expect("valid payloads should compare");
        let fields = &result.frames[0].fields;
        assert_eq!(
            fields
                .iter()
                .find(|field| field.path == "1[1]")
                .unwrap()
                .status,
            ChangeKind::Unchanged
        );
        assert_eq!(
            fields
                .iter()
                .find(|field| field.path == "1[2]")
                .unwrap()
                .status,
            ChangeKind::Changed
        );
        assert_eq!(
            fields
                .iter()
                .find(|field| field.path == "2[1]")
                .unwrap()
                .status,
            ChangeKind::Removed
        );
        assert_eq!(
            fields
                .iter()
                .find(|field| field.path == "3[1]")
                .unwrap()
                .status,
            ChangeKind::Added
        );
        assert!(result.complete);
    }

    #[test]
    fn marks_unparsed_compressed_frames_incomplete() {
        let mut budget = ResourceBudget::unbounded();
        let result = compare_payloads(
            "01 00 00 00 01 ff",
            "00 00 00 00 00",
            "hex",
            "framed",
            "identity",
            Language::English,
            &mut budget,
        )
        .expect("framed payloads should return a comparison");
        assert!(!result.complete);
        assert!(
            result.frames[0]
                .left_issue
                .as_deref()
                .unwrap()
                .contains("Compressed frame")
        );
    }

    #[test]
    fn keeps_identical_heuristic_nested_fields_uncertain() {
        let mut budget = ResourceBudget::unbounded();
        let result = compare_payloads(
            "0a 02 08 01",
            "0a 02 08 01",
            "hex",
            "raw",
            "identity",
            Language::English,
            &mut budget,
        )
        .expect("valid payloads should compare");
        let fields = &result.frames[0].fields;
        assert_eq!(
            fields
                .iter()
                .find(|field| field.path == "1[1]")
                .unwrap()
                .status,
            ChangeKind::Unchanged
        );
        assert_eq!(
            fields
                .iter()
                .find(|field| field.path == "1[1].1[1]")
                .unwrap()
                .status,
            ChangeKind::Uncertain
        );
    }

    #[test]
    fn marks_results_incomplete_when_shared_row_budget_is_exhausted() {
        let mut limits = ResourceLimits::default();
        limits.max_rows = 1;
        let mut budget = ResourceBudget::new(limits);
        let result = compare_payloads(
            "08 01 10 02",
            "08 01 10 02",
            "hex",
            "raw",
            "identity",
            Language::English,
            &mut budget,
        )
        .expect("limited comparisons should return a partial result");

        assert!(!result.complete);
        assert_eq!(result.frames[0].fields.len(), 1);
        assert_eq!(result.limit.unwrap().kind, LimitKind::RowCount);
    }

    #[test]
    fn compares_grpc_frames_and_keeps_absolute_field_offsets() {
        let left = [framed(&[0x0a, 0x01, b'a']), framed(&[0x10, 0x01])].concat();
        let right = [framed(&[0x0a, 0x01, b'a']), framed(&[0x10, 0x02])].concat();
        let mut budget = ResourceBudget::unbounded();

        let result = compare_payloads(
            &hex::encode(left),
            &hex::encode(right),
            "hex",
            "framed",
            "identity",
            Language::English,
            &mut budget,
        )
        .expect("framed messages should compare");

        assert!(result.complete);
        assert_eq!(result.frames.len(), 2);
        assert_eq!(result.frames[1].left_offset, Some(8));
        assert_eq!(result.frames[1].right_offset, Some(8));
        assert_eq!(result.frames[1].fields[0].path, "2[1]");
        assert_eq!(result.frames[1].fields[0].status, ChangeKind::Changed);
        assert_eq!(
            result.frames[1].fields[0].left.as_ref().unwrap().offset,
            Some(13)
        );
        assert_eq!(
            result.frames[1].fields[0].right.as_ref().unwrap().offset,
            Some(13)
        );
    }

    #[test]
    fn shared_field_budget_prevents_a_complete_comparison_claim() {
        let mut limits = ResourceLimits::default();
        limits.max_fields = 1;
        limits.max_duration = None;
        let mut budget = ResourceBudget::new(limits);

        let result = compare_payloads(
            "0a 01 61",
            "0a 01 62",
            "hex",
            "raw",
            "identity",
            Language::English,
            &mut budget,
        )
        .expect("partial comparison should still return");

        assert!(!result.complete);
        assert_eq!(
            result.limit.expect("field limit").kind,
            LimitKind::FieldCount
        );
        assert_eq!(result.frames[0].fields[0].status, ChangeKind::Uncertain);
    }
}
