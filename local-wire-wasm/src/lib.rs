use std::{ptr, slice};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};

mod i18n;
pub mod pb;
mod pcap;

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
    #[serde(default)]
    capture_base64: Option<String>,
    #[serde(default)]
    grpc_ports: String,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    capture: Option<LocalCaptureSummary>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LocalFrame {
    index: usize,
    offset: usize,
    compressed: bool,
    issue: Option<String>,
    rows: Vec<LocalRow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<LocalFrameSource>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LocalCaptureSummary {
    format: String,
    packets_processed: usize,
    http2_data_frames: usize,
    grpc_messages: usize,
    complete: bool,
    issue: Option<String>,
    flow_issues: Vec<LocalFlowIssue>,
    tls_flows: Vec<LocalFlowIssue>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LocalFlowIssue {
    tcp_stream_id: u32,
    direction: String,
    issue: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LocalFrameSource {
    tcp_stream_id: u32,
    direction: String,
    http2_stream_id: u32,
    tcp_stream_offset: usize,
    capture_file_offset: Option<usize>,
    packet_start: usize,
    packet_end: usize,
    timestamp_start_us: Option<i64>,
    timestamp_end_us: Option<i64>,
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
    if let Some(capture_base64) = request.capture_base64.as_deref() {
        return inspect_capture(capture_base64, &request.grpc_ports, language);
    }

    let limits = pb::limits::ResourceLimits {
        max_duration: None,
        ..Default::default()
    };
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
            compressed: false,
            issue: None,
            rows,
            source: None,
        }],
        capture: None,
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
                compressed: raw.compressed,
                issue: Some(problem),
                rows: Vec::new(),
                source: None,
            });
            continue;
        }
        if raw.compressed {
            complete = false;
            frames.push(LocalFrame {
                index: raw.index,
                offset: raw.offset,
                compressed: true,
                issue: Some(
                    language
                        .text(
                            "本地模式暂不支持压缩帧；可切换到服务端模式并显式选择 gzip。",
                            "Local mode does not support compressed frames; switch to server mode and explicitly select gzip.",
                        )
                        .to_owned(),
                ),
                rows: Vec::new(),
                source: None,
            });
            continue;
        }

        let (rows, error, frame_complete) = parse_rows(&raw.payload, language, budget);
        complete &= frame_complete;
        frames.push(LocalFrame {
            index: raw.index,
            offset: raw.offset,
            compressed: false,
            issue: error,
            rows,
            source: None,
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
        capture: None,
    }
}

fn inspect_capture(capture_base64: &str, ports_input: &str, language: Language) -> Response {
    const MAX_CAPTURE_BYTES: usize = 8 * 1024 * 1024;
    const MAX_CAPTURE_PACKETS: usize = 10_000;
    let max_base64_chars = MAX_CAPTURE_BYTES.div_ceil(3).saturating_mul(4);
    if capture_base64.len() > max_base64_chars {
        return error_response(
            language
                .text(
                    "PCAP 文件超过 8 MiB 的本地处理上限。",
                    "The capture exceeds the 8 MiB local-processing limit.",
                )
                .to_owned(),
            None,
        );
    }
    let capture_bytes = match STANDARD.decode(capture_base64) {
        Ok(bytes) if bytes.len() <= MAX_CAPTURE_BYTES => bytes,
        Ok(_) => {
            return error_response(
                language
                    .text(
                        "PCAP 文件超过 8 MiB 的本地处理上限。",
                        "The capture exceeds the 8 MiB local-processing limit.",
                    )
                    .to_owned(),
                None,
            );
        }
        Err(_) => {
            return error_response(
                language
                    .text("PCAP 文件编码无效。", "The capture encoding is invalid.")
                    .to_owned(),
                None,
            );
        }
    };
    let ports = match parse_grpc_ports(ports_input, language) {
        Ok(ports) => ports,
        Err(error) => return error_response(error, None),
    };
    let analyzed = match pcap::collect_http2_data_frames(
        &capture_bytes,
        MAX_CAPTURE_BYTES,
        MAX_CAPTURE_PACKETS,
        &ports,
    ) {
        Ok(analyzed) => analyzed,
        Err(error) => {
            return error_response(localize_capture_issue(error, language), None);
        }
    };

    let pcap::CaptureAnalysis {
        format,
        packets_processed,
        complete: capture_complete,
        issue: capture_issue,
        data_frames,
        grpc_messages,
        flow_issues,
        tls_flows,
    } = analyzed;
    let http2_data_frames = data_frames.len();
    let grpc_message_count = grpc_messages.len();
    let limits = pb::limits::ResourceLimits {
        max_duration: None,
        ..Default::default()
    };
    let mut budget = ResourceBudget::new_without_clock(limits);
    let mut complete = capture_complete;
    let mut frames = Vec::with_capacity(grpc_messages.len());

    for (index, message) in grpc_messages.into_iter().enumerate() {
        let mut issue = message
            .issue
            .map(|issue| localize_capture_issue(issue, language));
        let rows = if message.compressed || issue.is_some() {
            complete = false;
            Vec::new()
        } else {
            let (rows, parse_error, message_complete) =
                parse_rows(&message.payload, language, &mut budget);
            if parse_error.is_some() || !message_complete {
                complete = false;
            }
            issue = parse_error;
            rows
        };
        frames.push(LocalFrame {
            index,
            offset: message.tcp_stream_offset,
            compressed: message.compressed,
            issue,
            rows,
            source: Some(LocalFrameSource {
                tcp_stream_id: message.tcp_stream_id,
                direction: message.direction,
                http2_stream_id: message.http2_stream_id,
                tcp_stream_offset: message.tcp_stream_offset,
                capture_file_offset: message.capture_file_offset,
                packet_start: message.packet_start,
                packet_end: message.packet_end,
                timestamp_start_us: message.timestamp_start_us,
                timestamp_end_us: message.timestamp_end_us,
            }),
        });
        if budget.is_limited() {
            complete = false;
            break;
        }
    }

    let limit = budget.report().map(|report| report.message(language));
    complete &= limit.is_none();
    let flow_issues = flow_issues
        .into_iter()
        .map(|flow| LocalFlowIssue {
            tcp_stream_id: flow.tcp_stream_id,
            direction: flow.direction,
            issue: localize_capture_issue(flow.issue, language),
        })
        .collect();
    let tls_flows = tls_flows
        .into_iter()
        .map(|flow| LocalFlowIssue {
            tcp_stream_id: flow.tcp_stream_id,
            direction: flow.direction,
            issue: localize_capture_issue(flow.issue, language),
        })
        .collect();
    let capture = LocalCaptureSummary {
        format: match format {
            pcap::CaptureFormat::Classic => "PCAP".to_owned(),
            pcap::CaptureFormat::NextGeneration => "PCAPNG".to_owned(),
        },
        packets_processed,
        http2_data_frames,
        grpc_messages: grpc_message_count,
        complete,
        issue: capture_issue.map(|issue| localize_capture_issue(issue, language)),
        flow_issues,
        tls_flows,
    };
    Response {
        ok: complete && frames.iter().all(|frame| frame.issue.is_none()),
        complete,
        input_bytes: capture_bytes.len(),
        framed: true,
        error: None,
        limit,
        frames,
        capture: Some(capture),
    }
}

fn parse_grpc_ports(input: &str, language: Language) -> Result<Vec<u16>, String> {
    let mut ports = Vec::new();
    let values = if input.trim().is_empty() {
        vec!["80", "50051"]
    } else {
        input.split(',').collect()
    };
    if values.len() > 8 {
        return Err(language
            .text(
                "最多可检查 8 个 TCP 端口。",
                "At most 8 TCP ports can be inspected.",
            )
            .to_owned());
    }
    for value in values {
        let port = value.trim().parse::<u16>().ok().filter(|port| *port > 0);
        let Some(port) = port else {
            return Err(language
                .text(
                    "gRPC TCP 端口必须是 1 到 65535 的数字。",
                    "gRPC TCP ports must be numbers from 1 to 65535.",
                )
                .to_owned());
        };
        if !ports.contains(&port) {
            ports.push(port);
        }
    }
    Ok(ports)
}

fn localize_capture_issue(issue: &str, language: Language) -> String {
    match issue {
        "Unsupported or invalid capture format" => language
            .text("不支持此抓包格式；请选择 PCAP 或 PCAPNG 文件。", "Unsupported capture format; select a PCAP or PCAPNG file.")
            .to_owned(),
        "Invalid PCAP header" => language
            .text("PCAP 全局头部无效或不完整。", "The PCAP global header is invalid or incomplete.")
            .to_owned(),
        "Invalid PCAPNG section header" => language
            .text("PCAPNG 分段头部无效或不完整。", "The PCAPNG section header is invalid or incomplete.")
            .to_owned(),
        "Capture exceeds the file-size limit" => language
            .text("抓包超过文件大小上限。", "The capture exceeds the file-size limit.")
            .to_owned(),
        "Capture reached the packet-count limit" => language
            .text("已达到抓包数量上限，结果仅包含此前处理的包。", "The packet-count limit was reached; results include only packets processed so far.")
            .to_owned(),
        "Capture contains a truncated or malformed PCAP record" => language
            .text("PCAP 记录损坏或文件在记录中途结束；已保留此前结果。", "A PCAP record is malformed or the file ends mid-record; earlier results are retained.")
            .to_owned(),
        "Capture contains a truncated or malformed PCAPNG block" => language
            .text("PCAPNG 数据块损坏或文件在数据块中途结束；已保留此前结果。", "A PCAPNG block is malformed or the file ends mid-block; earlier results are retained.")
            .to_owned(),
        "PCAPNG packet references an unknown interface" => language
            .text("PCAPNG 数据包引用了未知接口；已保留此前结果。", "PCAPNG packet references an unknown interface")
            .to_owned(),
        "PCAPNG packet has an invalid captured length" => language
            .text("PCAPNG 数据包的捕获长度无效；已保留此前结果。", "PCAPNG packet has an invalid captured length")
            .to_owned(),
        "PCAPNG packet has no interface description" => language
            .text("PCAPNG 简单数据包没有接口描述；已保留此前结果。", "PCAPNG packet has no interface description")
            .to_owned(),
        "Some captured packets could not be dissected" => language
            .text("部分包无法解析；其他可信结果已保留。", "Some packets could not be dissected; other trustworthy results are retained.")
            .to_owned(),
        "A packet in this TCP flow could not be fully dissected" => language
            .text("此 TCP 流中的部分数据包无法完整解析。", "A packet in this TCP flow could not be fully dissected")
            .to_owned(),
        "One or more capture packets were snaplen-truncated" | "TCP packet was snaplen-truncated" => language
            .text("抓包包含被截断的包；相关 TCP 流可能不完整。", "The capture contains snaplen-truncated packets; affected TCP streams may be incomplete.")
            .to_owned(),
        "TCP sequence gaps were detected in this direction" => language
            .text("此方向检测到 TCP 序列缺口。", "A TCP sequence gap was detected in this direction.")
            .to_owned(),
        "Overlapping TCP segments may contain conflicting retransmission bytes" => language
            .text("TCP 段存在重叠，无法排除重传字节冲突。", "TCP segments overlap; conflicting retransmission bytes cannot be ruled out.")
            .to_owned(),
        "TCP bytes remain buffered for reassembly" => language
            .text("抓包结束时仍有 TCP 字节等待重组。", "TCP bytes were still waiting for reassembly at the end of the capture.")
            .to_owned(),
        "TCP reassembly evicted buffered streams at its memory limit" | "TCP reassembly reached its memory limit" => language
            .text("TCP 重组达到内存上限，部分流缓存已丢弃。", "TCP reassembly reached its memory limit and discarded buffered streams.")
            .to_owned(),
        "TLS-encrypted traffic was detected and was not decrypted" => language
            .text("检测到 TLS 加密流量；本地工具不会解密。", "TLS-encrypted traffic was detected; local processing does not decrypt it.")
            .to_owned(),
        "Malformed padded HTTP/2 DATA frame" => language
            .text("HTTP/2 DATA 帧的填充长度无效；该帧已跳过。", "Malformed padded HTTP/2 DATA frame")
            .to_owned(),
        "Compressed gRPC messages are not decoded locally" => language
            .text("检测到压缩 gRPC 消息；本地模式不会将其当作普通 protobuf 解析。", "A compressed gRPC message was detected; local mode will not parse it as ordinary protobuf.")
            .to_owned(),
        "Incomplete gRPC message at the end of the capture" => language
            .text("抓包结束时 gRPC 消息仍不完整。", "The gRPC message was incomplete at the end of the capture.")
            .to_owned(),
        "Invalid gRPC compression flag" => language
            .text("gRPC 压缩标志无效。", "The gRPC compression flag is invalid.")
            .to_owned(),
        "gRPC message exceeded its size limit" => language
            .text("gRPC 消息超过本地大小上限。", "The gRPC message exceeded the local size limit.")
            .to_owned(),
        "gRPC stream state reached its resource limit" => language
            .text("gRPC 流状态达到本地资源上限。", "gRPC stream state reached its resource limit")
            .to_owned(),
        "Buffered gRPC data reached its resource limit" => language
            .text("待重组 gRPC 数据达到本地资源上限。", "Buffered gRPC data reached its resource limit")
            .to_owned(),
        "gRPC message count reached its resource limit" => language
            .text("gRPC 消息数量达到本地结果上限。", "gRPC message count reached its resource limit")
            .to_owned(),
        "A gRPC message exceeded its size limit" => language
            .text("gRPC 消息超过本地大小上限；已保留其他可信结果。", "A gRPC message exceeded its size limit")
            .to_owned(),
        "One or more gRPC messages were incomplete at capture end" => language
            .text("抓包结束时仍有 gRPC 消息不完整。", "One or more gRPC messages were incomplete at capture end")
            .to_owned(),
        "Some gRPC messages were incomplete or unsupported" => language
            .text("部分 gRPC 消息不完整或暂不支持；可信结果已保留。", "Some gRPC messages were incomplete or unsupported")
            .to_owned(),
        "HTTP/2 DATA extraction reached its output limit" => language
            .text("HTTP/2 DATA 提取达到结果上限。", "HTTP/2 DATA extraction reached its output limit.")
            .to_owned(),
        other => other.to_owned(),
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
        capture: None,
    }
}

/// Process one local-wire JSON request and return a JSON response.
/// Exposed for the WASM ABI and the fuzz harness in `fuzz/`.
pub fn process_json(input: &[u8]) -> Vec<u8> {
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

/// # Safety
///
/// `pointer` must be either null or a pointer returned by `local_wire_alloc`, and
/// `length` must be the same length that was passed to `local_wire_alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn local_wire_dealloc(pointer: *mut u8, length: usize) {
    if !pointer.is_null() {
        let slice = ptr::slice_from_raw_parts_mut(pointer, length);
        drop(unsafe { Box::from_raw(slice) });
    }
}

/// # Safety
///
/// `pointer` must be either null or point to `length` readable bytes returned by
/// `local_wire_alloc`. The returned packed pointer stays owned by the caller and
/// must be released with `local_wire_dealloc` using the decoded length.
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

    #[test]
    fn localizes_capture_limit_and_malformed_packet_issues() {
        let issues = [
            "PCAPNG packet references an unknown interface",
            "PCAPNG packet has an invalid captured length",
            "PCAPNG packet has no interface description",
            "A packet in this TCP flow could not be fully dissected",
            "Malformed padded HTTP/2 DATA frame",
            "gRPC stream state reached its resource limit",
            "Buffered gRPC data reached its resource limit",
            "gRPC message count reached its resource limit",
            "A gRPC message exceeded its size limit",
            "One or more gRPC messages were incomplete at capture end",
            "Some gRPC messages were incomplete or unsupported",
        ];

        for issue in issues {
            assert_ne!(localize_capture_issue(issue, Language::Chinese), issue);
            assert_eq!(localize_capture_issue(issue, Language::English), issue);
        }
    }
}
