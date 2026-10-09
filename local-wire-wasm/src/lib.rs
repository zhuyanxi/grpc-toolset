use std::{ptr, slice};

use serde::{Deserialize, Serialize};

mod i18n;
pub mod pb;

use i18n::Language;
use pb::{frame, limits::ResourceBudget, wire};

const MAX_LOCAL_OUTPUT_BYTES: usize = 512 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Request {
    input: String,
    encoding: String,
    framing: String,
    language: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Response {
    ok: bool,
    complete: bool,
    input_bytes: usize,
    framed: bool,
    error: Option<String>,
    limit: Option<String>,
    frames: Vec<LocalFrame>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LocalFrame {
    index: usize,
    offset: usize,
    issue: Option<String>,
    rows: Vec<LocalRow>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LocalRow {
    depth: usize,
    path: String,
    wire: String,
    kind: String,
    value: String,
    readings: Vec<LocalReading>,
    hex: String,
    offset: usize,
}

#[derive(Serialize)]
struct LocalReading {
    label: String,
    value: String,
    primary: bool,
}

fn inspect(request: Request) -> Response {
    let language = Language::from_code(&request.language);
    let mut limits = pb::limits::ResourceLimits::default();
    limits.max_duration = None;
    let mut budget = ResourceBudget::new_without_clock(limits);
    let bytes = match pb::codec::decode_with_budget(
        &request.input,
        pb::codec::Encoding::parse(&request.encoding),
        language,
        &mut budget,
    ) {
        Ok(bytes) => bytes,
        Err(error) => return error_response(error, budget.report().map(|r| r.message(language))),
    };

    if matches!(
        request.framing.as_str(),
        "grpc-web-binary" | "grpc-web-text"
    ) {
        return error_response(
            language
                .text(
                    "本地模式首版仅支持裸消息和普通 gRPC 帧。",
                    "The first local mode supports raw messages and standard gRPC frames only.",
                )
                .to_owned(),
            None,
        );
    }
    let framed = match request.framing.as_str() {
        "framed" => true,
        "raw" => false,
        _ => frame::looks_framed(&bytes),
    };
    if framed {
        inspect_frames(bytes, language, &mut budget)
    } else {
        inspect_raw(bytes, language, &mut budget)
    }
}

fn inspect_raw(bytes: Vec<u8>, language: Language, budget: &mut ResourceBudget) -> Response {
    let (rows, error, complete) = parse_rows(&bytes, language, budget);
    let limit = budget.report().map(|report| report.message(language));
    Response {
        ok: error.is_none(),
        complete: complete && limit.is_none(),
        input_bytes: bytes.len(),
        framed: false,
        error,
        limit,
        frames: vec![LocalFrame {
            index: 0,
            offset: 0,
            issue: None,
            rows,
        }],
    }
}

fn inspect_frames(bytes: Vec<u8>, language: Language, budget: &mut ResourceBudget) -> Response {
    let input_bytes = bytes.len();
    let parsed = frame::parse_frames_with_budget(&bytes, language, budget);
    let mut complete = parsed.limit.is_none();
    let mut frames = Vec::with_capacity(parsed.frames.len());
    for raw in parsed.frames {
        if let Some(problem) = raw.problem {
            complete = false;
            frames.push(LocalFrame {
                index: raw.index,
                offset: raw.offset,
                issue: Some(problem),
                rows: Vec::new(),
            });
            continue;
        }
        if raw.compressed {
            complete = false;
            frames.push(LocalFrame {
                index: raw.index,
                offset: raw.offset,
                issue: Some(
                    language
                        .text(
                            "本地模式暂不支持压缩帧；可切换到服务端模式并显式选择 gzip。",
                            "Local mode does not support compressed frames; switch to server mode and explicitly select gzip.",
                        )
                        .to_owned(),
                ),
                rows: Vec::new(),
            });
            continue;
        }

        let (rows, error, frame_complete) = parse_rows(&raw.payload, language, budget);
        complete &= frame_complete;
        frames.push(LocalFrame {
            index: raw.index,
            offset: raw.offset,
            issue: error,
            rows,
        });
        if budget.is_limited() {
            complete = false;
            break;
        }
    }

    let limit = budget.report().map(|report| report.message(language));
    Response {
        ok: frames.iter().all(|frame| frame.issue.is_none()),
        complete: complete && limit.is_none(),
        input_bytes,
        framed: true,
        error: None,
        limit,
        frames,
    }
}

fn parse_rows(
    bytes: &[u8],
    language: Language,
    budget: &mut ResourceBudget,
) -> (Vec<LocalRow>, Option<String>, bool) {
    match wire::parse_message_with_budget(bytes, language, budget) {
        Ok(parsed) => {
            let parse_complete = parsed.limit.is_none();
            let flattened = wire::flatten_with_budget(&parsed.fields, language, budget);
            let rows = flattened
                .rows
                .into_iter()
                .map(|row| LocalRow {
                    depth: row.depth,
                    path: row.path,
                    wire: row.wire,
                    kind: row.kind,
                    value: row.value,
                    readings: row
                        .readings
                        .into_iter()
                        .map(|reading| LocalReading {
                            label: reading.label,
                            value: reading.value,
                            primary: reading.primary,
                        })
                        .collect(),
                    hex: row.hex,
                    offset: row.offset,
                })
                .collect();
            (
                rows,
                None,
                parse_complete && flattened.limit.is_none() && budget.report().is_none(),
            )
        }
        Err(error) => (Vec::new(), Some(error), false),
    }
}

fn error_response(error: String, limit: Option<String>) -> Response {
    Response {
        ok: false,
        complete: false,
        input_bytes: 0,
        framed: false,
        error: Some(error),
        limit,
        frames: Vec::new(),
    }
}

fn process_json(input: &[u8]) -> Vec<u8> {
    let response = match serde_json::from_slice::<Request>(input) {
        Ok(request) => inspect(request),
        Err(_) => error_response("Invalid local request".to_owned(), None),
    };
    let output = serde_json::to_vec(&response).unwrap_or_else(|_| {
        br#"{"ok":false,"complete":false,"error":"Local output could not be encoded","frames":[]}"#.to_vec()
    });
    if output.len() <= MAX_LOCAL_OUTPUT_BYTES {
        return output;
    }
    serde_json::to_vec(&error_response(
        "Local result reached its rendered-output budget".to_owned(),
        None,
    ))
    .unwrap_or_default()
}

#[unsafe(no_mangle)]
pub extern "C" fn local_wire_alloc(length: usize) -> *mut u8 {
    Box::into_raw(vec![0u8; length].into_boxed_slice()) as *mut u8
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn local_wire_dealloc(pointer: *mut u8, length: usize) {
    if !pointer.is_null() {
        let slice = ptr::slice_from_raw_parts_mut(pointer, length);
        drop(unsafe { Box::from_raw(slice) });
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn local_wire_process(pointer: *const u8, length: usize) -> u64 {
    if pointer.is_null() {
        return 0;
    }
    let input = unsafe { slice::from_raw_parts(pointer, length) };
    let output = process_json(input).into_boxed_slice();
    let output_length = output.len();
    let output_pointer = Box::into_raw(output) as *mut u8 as u32;
    (u64::from(output_pointer) << 32) | output_length as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn returns_server_parser_rows_for_raw_payload() {
        let request =
            br#"{"input":"0a 05 68 65 6c 6c 6f","encoding":"hex","framing":"raw","language":"en"}"#;
        let response: serde_json::Value =
            serde_json::from_slice(&process_json(request)).expect("valid JSON response");
        assert_eq!(response["ok"], true);
        assert_eq!(response["complete"], true);
        assert_eq!(response["frames"][0]["rows"][0]["path"], "1");
        assert_eq!(response["frames"][0]["rows"][0]["value"], "hello");
    }

    #[test]
    fn returns_global_frame_and_frame_relative_field_offsets() {
        let request = br#"{"input":"00 00 00 00 02 08 01 00 00 00 00 02 10 02","encoding":"hex","framing":"framed","language":"en"}"#;
        let response: serde_json::Value =
            serde_json::from_slice(&process_json(request)).expect("valid JSON response");
        assert_eq!(response["complete"], true);
        assert_eq!(response["frames"][1]["offset"], 7);
        assert_eq!(response["frames"][1]["rows"][0]["offset"], 0);
    }
}
