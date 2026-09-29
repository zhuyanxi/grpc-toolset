//! 无 Schema 解析页：输入载荷 → 启发式还原字段树。
//!
//! 页面持有全部状态（signals），把待解析的快照作为参数传给 `#[shard]`，
//! 因此只有结果面板会在服务端重渲染，输入区不受影响。

use topcoat::{
    Result,
    context::Cx,
    router::{page, request::uri},
    runtime::{Event, shard, signal},
    view::{View, view},
};

use crate::{
    components::{
        actionable_error, copy_button, data_notice, download_button, export_notice, metrics,
        wire_table,
    },
    i18n::{Language, language_from_request},
    pb::{
        codec, frame,
        limits::{LimitReport, ResourceBudget},
        wire,
    },
};

/// 示例载荷：一个 gRPC 帧，内含 string、varint、嵌套消息与 double。
const SAMPLE: &str =
    "00 00 00 00 18 0a 04 67 72 70 63 10 96 01 1a 04 0a 02 73 68 21 00 00 00 00 00 00 0c 40";

/// 一个帧的解析结果。
struct FrameOut {
    index: usize,
    offset: usize,
    compressed: bool,
    decompressed_bytes: Option<usize>,
    limit_reached: bool,
    declared: u32,
    actual: usize,
    problem_text: String,
    rows: Vec<wire::Row>,
    error_text: String,
    depth: usize,
}

/// 决定结果区渲染哪一个状态。
enum Phase {
    Idle,
    Failed,
    Done,
}

#[page("/wire")]
async fn wire_page(cx: &Cx) -> Result<impl View> {
    let language = language_from_request(cx);
    let language_code = signal(cx, || language.code().to_owned());
    let example_requested = uri(cx).query().is_some_and(|query| {
        query
            .split('&')
            .any(|part| part == "example=1" || part == "example=true")
    });
    let initial_payload = if example_requested {
        SAMPLE.to_owned()
    } else {
        String::new()
    };
    // 输入框草稿：只在浏览器里读写，服务端不读，因此打字不会触发任何请求。
    let payload = signal(cx, move || initial_payload.clone());
    // 点击「解析载荷」后提交的快照：作为参数传给 shard，变化即触发结果区重渲染。
    let initial_committed = if example_requested {
        SAMPLE.to_owned()
    } else {
        String::new()
    };
    let committed = signal(cx, move || initial_committed.clone());
    let encoding = signal(cx, || "auto".to_owned());
    let framing = signal(cx, || "auto".to_owned());
    let compression = signal(cx, || "identity".to_owned());

    Ok(view! {
        <div class="page-head">
            <h1 class="page-title">(language.text("无 Schema 反序列化", "Schema-free decoding"))</h1>
            <p class="page-sub">
                (language.text(
                    "没有 proto 也能看。粘贴 hex 或 base64 载荷，工具按 protobuf 线格式还原字段树，并对每个字段给出全部候选解释——字段的语义由你根据业务上下文判断。",
                    "No proto required. Paste a hex or base64 payload to reconstruct its protobuf wire-format field tree and inspect candidate interpretations in context."
                ))
            </p>
        </div>

        <div class="grid">
            <section class="panel">
                <div class="panel-head">
                    <h2 class="panel-title">(language.text("载荷输入", "Payload input"))</h2>
                    <span class="panel-tag">"input"</span>
                    <div class="panel-actions">
                        <button
                            class="btn btn-sm"
                            @click=$(|_e| {
                                payload.set(SAMPLE.to_owned());
                                committed.set(SAMPLE.to_owned());
                            })
                        >
                            (language.text("载入示例", "Load example"))
                        </button>
                        <button
                            class="btn btn-sm"
                            @click=$(|_e| {
                                payload.set("".to_owned());
                                committed.set("".to_owned());
                            })
                        >
                            (language.text("清空", "Clear"))
                        </button>
                    </div>
                </div>
                <div class="panel-body">
                    data_notice(language: language)
                    <div class="field">
                        <label class="label" for="wire-input">(language.text("消息载荷", "Message payload"))</label>
                        <textarea
                            id="wire-input"
                            class="textarea tall"
                            spellcheck="false"
                            placeholder="0a 04 67 72 70 63 10 96 01 …"
                            aria-invalid="false"
                            aria-describedby="wire-input-hint wire-result-content"
                            aria-errormessage="wire-result-content"
                            data-submit-target="wire-submit"
                            :value=$(payload.get())
                            @input=$(|e: Event| payload.set(e.target.value))
                        ></textarea>
                        <span id="wire-input-hint" class="hint">
                            (language.text(
                                "支持 0a 05 …、0a:05:…、\\x0a\\x05 以及标准 / URL 安全的 base64",
                                "Accepts 0a 05 …, 0a:05:…, \\x0a\\x05, and standard / URL-safe base64"
                            ))
                        </span>
                    </div>

                    <div class="row-2">
                        <div class="field">
                            <label class="label" for="wire-enc">(language.text("输入编码", "Input encoding"))</label>
                            <select
                                id="wire-enc"
                                class="select"
                                :value=$(encoding.get())
                                @change=$(|e: Event| encoding.set(e.target.value))
                            >
                                <option value="auto">(language.text("自动识别", "Auto-detect"))</option>
                                <option value="hex">"hex"</option>
                                <option value="base64">"base64"</option>
                            </select>
                        </div>
                        <div class="field">
                            <label class="label" for="wire-frame">(language.text("分帧方式", "Framing mode"))</label>
                            <select
                                id="wire-frame"
                                class="select"
                                :value=$(framing.get())
                                @change=$(|e: Event| framing.set(e.target.value))
                            >
                                <option value="auto">(language.text("自动识别 gRPC 帧", "Auto-detect gRPC frames"))</option>
                                <option value="framed">(language.text("按 gRPC 帧解析", "Parse as gRPC frames"))</option>
                                <option value="raw">(language.text("当作裸消息", "Treat as raw message"))</option>
                            </select>
                        </div>
                    </div>

                    <div class="field">
                        <label class="label" for="wire-compression">(language.text("压缩编码", "Message encoding"))</label>
                        <select
                            id="wire-compression"
                            class="select"
                            :value=$(compression.get())
                            @change=$(|e: Event| compression.set(e.target.value))
                        >
                            <option value="identity">(language.text("identity（不解压）", "identity (no decompression)"))</option>
                            <option value="gzip">"gzip"</option>
                        </select>
                        <span class="hint">(language.text(
                            "仅对压缩标志为 1 的帧使用所选编码；不会自动猜测。",
                            "The selected encoding applies only to frames with compression flag 1; it is never guessed."
                        ))</span>
                    </div>

                    <button
                        id="wire-submit"
                        class="btn btn-primary"
                        aria-controls="wire-result-content"
                        @click=$(|_e| {
                            committed.set(payload.get());
                        })
                    >
                        (language.text("解析载荷", "Decode payload"))
                    </button>
                </div>
            </section>

            <section id="wire-result" class="panel">
                <div class="panel-head">
                    <h2 id="wire-result-title" class="panel-title">(language.text("解析结果", "Decoded result"))</h2>
                    <span class="panel-tag">"output"</span>
                </div>
                <div id="wire-result-content" class="panel-body result-region" aria-live="polite" aria-atomic="true">
                    wire_result(
                        language: $(language_code.get()),
                        payload: $(committed.get()),
                        encoding: $(encoding.get()),
                        framing: $(framing.get()),
                        compression: $(compression.get()),
                    )
                </div>
            </section>
        </div>
    })
}

#[shard]
async fn wire_result(
    language: String,
    payload: String,
    encoding: String,
    framing: String,
    compression: String,
) -> Result<impl View> {
    let language = Language::from_code(&language);
    let mut phase = Phase::Idle;
    let mut error = String::new();
    let mut frames: Vec<FrameOut> = Vec::new();
    let mut summary: Vec<(String, String)> = Vec::new();
    let mut dump = String::new();
    let mut dump_complete = false;
    let mut dump_available = false;
    let mut base64 = String::new();
    let mut base64_complete = false;
    let mut base64_available = false;
    let mut fields_complete = false;
    let mut fields_available = false;
    let mut fields_reason = String::new();
    let mut limit: Option<LimitReport> = None;

    if !payload.trim().is_empty() {
        match analyze(&payload, &encoding, &framing, &compression, language) {
            Err(err) => {
                phase = Phase::Failed;
                error = err;
            }
            Ok(out) => {
                phase = Phase::Done;
                summary = out.summary;
                frames = out.frames;
                dump = out.dump;
                dump_complete = out.dump_complete;
                dump_available = out.dump_available;
                base64 = out.base64;
                base64_complete = out.base64_complete;
                base64_available = out.base64_available;
                fields_complete = out.fields_complete;
                fields_available = out.fields_available;
                fields_reason = out.fields_reason;
                limit = out.limit;
            }
        }
    }

    Ok(view! {
        match phase {
            Phase::Idle => <div class="empty">
                (language.text(
                    "尚未提交载荷。粘贴内容后点击「解析载荷」，或点「载入示例」直接看效果。",
                    "No payload submitted. Paste content and click “Decode payload”, or load the example to see it in action."
                ))
            </div>,

            Phase::Failed => actionable_error(detail: error, language: language),

            Phase::Done => {
                <div class="result-state result-state-ok" role="status">
                    (if limit.is_some() {
                        language.text("解析完成，结果已部分展示", "Decode complete; result is partially shown")
                    } else {
                        language.text("解析完成", "Decode complete")
                    })
                </div>
                export_notice(language: language)
                metrics(items: summary)

                <div class="banner banner-info" role="status" aria-live="polite">
                    <div class="banner-title">(language.text("候选解释", "Candidate readings"))</div>
                    <div>
                        (language.text(
                            "无 Schema 结果是启发式候选，不代表确定的字段类型。",
                            "Schema-free results are heuristic candidates, not authoritative field types."
                        ))
                    </div>
                </div>

                <div class="sect output-head">
                    <p class="sect-label">(language.text("字段表 JSON", "Field table JSON"))</p>
                    download_button(
                        target: "wire-result-content",
                        filename: "grpc-toolset-wire-fields.json",
                        mime_type: "application/json;charset=utf-8",
                        format: "fields-json",
                        chinese_label: "下载字段",
                        english_label: "Download fields",
                        disabled: !fields_available,
                        complete: fields_complete,
                        reason: if fields_available { fields_reason.clone() } else { language.text("没有字段结果可导出", "No field results to export").to_owned() },
                        language: language,
                    )
                </div>

                if let Some(limit) = limit {
                    <div class="banner banner-info">(limit.message(language))</div>
                }

                <div class="sect">
                    for out in frames {
                        <div class="frame-block" data-export-frame-index=(out.index.to_string()) data-export-frame-offset=(out.offset.to_string())>
                            <div class="frame-head">
                                <span>(format!("{} #{}", language.text("帧", "Frame"), out.index))</span>
                                <span>(format!("{} {}", language.text("偏移", "Offset"), format!("{:#x}", out.offset)))</span>
                                <span class=(badge_class(!out.problem_text.is_empty() || !out.error_text.is_empty()))>
                                    (frame_status(&out, language))
                                </span>
                                <span>(format!(
                                    "{} {} / {} {} {}",
                                    language.text("声明长度", "Declared"),
                                    out.declared,
                                    language.text("实际", "actual"),
                                    out.actual,
                                    language.text("字节", "bytes")
                                ))</span>
                                if out.compressed {
                                    <span class="badge badge-warn">(language.text("已压缩", "compressed"))</span>
                                }
                                <span>(format!("{} {}", language.text("嵌套深度", "Nesting depth"), out.depth))</span>
                            </div>
                            if let Some(decompressed_bytes) = out.decompressed_bytes {
                                <div class="banner banner-info" role="status" aria-live="polite">
                                    <div class="banner-title">(language.text("gzip 解压完成", "gzip decompressed"))</div>
                                    <div>(format!("{} {}", decompressed_bytes, language.text("解压后字节", "decompressed bytes")))</div>
                                </div>
                            }
                            if !out.error_text.is_empty() {
                                actionable_error(detail: out.error_text, language: language)
                            }
                            if !out.problem_text.is_empty() {
                                actionable_error(detail: out.problem_text, language: language)
                            }
                            if out.rows.is_empty() {
                                <div class="empty">(language.text("该帧没有解析出任何字段", "This frame contained no decoded fields"))</div>
                            }
                            if !out.rows.is_empty() {
                                wire_table(rows: out.rows, language: language)
                            }
                        </div>
                    }
                </div>

                <div class="sect">
                    <div class="output-head">
                        <p class="sect-label">(language.text("原始字节 / hexdump", "Raw bytes / hexdump"))</p>
                        <div class="panel-actions">
                            copy_button(
                                target: "wire-raw-bytes",
                                chinese_label: "复制",
                                english_label: "Copy",
                                language: language,
                            )
                            download_button(
                                target: "wire-raw-bytes",
                                filename: "grpc-toolset-wire-hexdump.txt",
                                mime_type: "text/plain;charset=utf-8",
                                format: "text",
                                chinese_label: "下载",
                                english_label: "Download",
                                disabled: !dump_available || !dump_complete,
                                complete: dump_complete,
                                reason: if !dump_available {
                                    language.text("没有原始字节可导出", "No raw bytes to export").to_owned()
                                } else if !dump_complete {
                                    language.text("hexdump 已截断，不能按完整结果导出。", "The hexdump is truncated and cannot be exported as a complete result.").to_owned()
                                } else {
                                    String::new()
                                },
                                language: language,
                            )
                        </div>
                    </div>
                    <pre id="wire-raw-bytes" class="dump">(dump)</pre>
                </div>
                <div class="sect">
                    <div class="output-head">
                        <p class="sect-label">"base64"</p>
                        <div class="panel-actions">
                            copy_button(
                                target: "wire-base64",
                                chinese_label: "复制",
                                english_label: "Copy",
                                language: language,
                            )
                            download_button(
                                target: "wire-base64",
                                filename: "grpc-toolset-wire-base64.txt",
                                mime_type: "text/plain;charset=utf-8",
                                format: "text",
                                chinese_label: "下载",
                                english_label: "Download",
                                disabled: !base64_available || !base64_complete,
                                complete: base64_complete,
                                reason: if !base64_available {
                                    language.text("没有 base64 结果可导出", "No base64 result to export").to_owned()
                                } else if !base64_complete {
                                    language.text("base64 已截断，不能按完整结果导出。", "The base64 output is truncated and cannot be exported as a complete result.").to_owned()
                                } else {
                                    String::new()
                                },
                                language: language,
                            )
                        </div>
                    </div>
                    <pre id="wire-base64" class="dump">(base64)</pre>
                </div>
            },
        }
    })
}

fn frame_status(frame: &FrameOut, language: Language) -> String {
    if frame.limit_reached {
        language.text("已受限", "Limited").to_owned()
    } else if !frame.error_text.is_empty() {
        language.text("解析出错", "Decode error").to_owned()
    } else if !frame.problem_text.is_empty() {
        language.text("帧不完整", "Incomplete frame").to_owned()
    } else {
        "OK".to_owned()
    }
}

fn badge_class(bad: bool) -> &'static str {
    if bad {
        "badge badge-err"
    } else {
        "badge badge-ok"
    }
}

struct Output {
    summary: Vec<(String, String)>,
    frames: Vec<FrameOut>,
    dump: String,
    dump_complete: bool,
    dump_available: bool,
    base64: String,
    base64_complete: bool,
    base64_available: bool,
    fields_complete: bool,
    fields_available: bool,
    fields_reason: String,
    limit: Option<LimitReport>,
}

fn analyze(
    input: &str,
    enc: &str,
    mode: &str,
    compression: &str,
    language: Language,
) -> Result<Output, String> {
    let mut budget = ResourceBudget::configured();
    let encoding = codec::Encoding::parse(enc);
    let bytes = codec::decode_with_budget(input, encoding, language, &mut budget)?;

    let framed = match mode {
        "framed" => true,
        "raw" => false,
        _ => frame::looks_framed(&bytes),
    };

    let mut frames_out = Vec::new();
    let mut total_fields = 0usize;
    let mut max_depth = 0usize;
    let analysis_limit;

    if framed {
        let parsed = frame::parse_frames_with_budget(&bytes, language, &mut budget);
        let mut branch_limit = parsed.limit;
        for raw in parsed.frames {
            let mut decompressed_payload = None;
            let mut compression_error = None;
            let mut decompression_limit = None;
            if raw.compressed && raw.problem.is_none() {
                if compression == "gzip" {
                    match frame::decompress_gzip_with_budget(&raw.payload, &mut budget) {
                        Ok(decoded) => decompressed_payload = Some(decoded),
                        Err(error) => {
                            decompression_limit = error.limit();
                            compression_error = Some(error.message(language));
                        }
                    }
                } else {
                    compression_error = Some(
                        language
                            .text(
                                "该帧标记为压缩；若 grpc-encoding 为 gzip，请显式选择 gzip。",
                                "This frame is marked compressed; explicitly select gzip if grpc-encoding is gzip.",
                            )
                            .to_owned(),
                    );
                }
            }

            let can_decode = !raw.compressed || decompressed_payload.is_some();
            let decoded_bytes = decompressed_payload
                .as_deref()
                .unwrap_or(raw.payload.as_slice());
            let (rows, error, depth, message_limit) = if can_decode {
                decode_message(decoded_bytes, language, &mut budget)
            } else {
                (Vec::new(), None, 0, None)
            };
            branch_limit = branch_limit.or(message_limit);
            branch_limit = branch_limit.or(decompression_limit);
            total_fields += rows.len();
            max_depth = max_depth.max(depth);

            frames_out.push(FrameOut {
                index: raw.index,
                offset: raw.offset,
                compressed: raw.compressed,
                decompressed_bytes: decompressed_payload.as_ref().map(Vec::len),
                limit_reached: decompression_limit.is_some() || message_limit.is_some(),
                declared: raw.declared_len,
                actual: raw.payload.len(),
                problem_text: raw.problem.unwrap_or_default(),
                rows,
                error_text: compression_error.or(error).unwrap_or_default(),
                depth,
            });
        }
        analysis_limit = branch_limit.or(budget.report());
    } else {
        let (rows, error, depth, message_limit) = decode_message(&bytes, language, &mut budget);
        total_fields = rows.len();
        max_depth = depth;

        frames_out.push(FrameOut {
            index: 0,
            offset: 0,
            compressed: false,
            decompressed_bytes: None,
            limit_reached: false,
            declared: bytes.len() as u32,
            actual: bytes.len(),
            problem_text: String::new(),
            rows,
            error_text: error.unwrap_or_default(),
            depth,
        });
        analysis_limit = message_limit.or(budget.report());
    }

    let base64 = codec::to_base64_with_budget(&bytes, &mut budget);
    let dump = codec::hexdump_with_budget(&bytes, language, &mut budget);
    let base64_complete = base64.len() == bytes.len().div_ceil(3) * 4;
    let dump_available = !bytes.is_empty();
    let dump_complete = bytes.is_empty() || dump.ends_with('\n');
    let fields_available = frames_out.iter().any(|frame| !frame.rows.is_empty());
    let frames_complete = frames_out.iter().all(|frame| {
        frame.error_text.is_empty()
            && frame.problem_text.is_empty()
            && !frame.limit_reached
            && (!frame.compressed || frame.decompressed_bytes.is_some())
    });
    let fields_complete = analysis_limit.is_none() && frames_complete;
    let fields_reason = if let Some(report) = analysis_limit {
        report.message(language)
    } else if frames_complete {
        String::new()
    } else {
        language
            .text(
                "至少有一帧未完整解析；导出仅包含当前展示的字段行。",
                "At least one frame was not fully decoded; the export contains only the field rows currently shown.",
            )
            .to_owned()
    };
    let limit = analysis_limit.or(budget.report());
    let summary = vec![
        (
            language.text("总字节", "Total bytes").to_owned(),
            bytes.len().to_string(),
        ),
        (
            language.text("分帧", "Framing").to_owned(),
            if framed {
                format!(
                    "gRPC · {} {}",
                    frames_out.len(),
                    language.text("帧", "frames")
                )
            } else {
                language.text("裸消息", "Raw message").to_owned()
            },
        ),
        (
            language.text("字段数", "Fields").to_owned(),
            total_fields.to_string(),
        ),
        (
            language.text("最大嵌套", "Max depth").to_owned(),
            format!("{max_depth} {}", language.text("层", "levels")),
        ),
        ("base64".to_owned(), base64.clone()),
    ];

    Ok(Output {
        summary,
        frames: frames_out,
        dump,
        dump_complete,
        dump_available,
        base64,
        base64_complete,
        base64_available: !bytes.is_empty(),
        fields_complete,
        fields_available,
        fields_reason,
        limit,
    })
}

/// 解析一段消息，返回（行、错误、嵌套深度）。
fn decode_message(
    bytes: &[u8],
    language: Language,
    budget: &mut ResourceBudget,
) -> (Vec<wire::Row>, Option<String>, usize, Option<LimitReport>) {
    match wire::parse_message_with_budget(bytes, language, budget) {
        Ok(parsed) => {
            let parse_limit = parsed.limit;
            let flattened = wire::flatten_with_budget(&parsed.fields, language, budget);
            let rows = flattened.rows;
            let depth = rows.iter().map(|r| r.depth).max().unwrap_or(0) + 1;
            (rows, None, depth, parse_limit.or(flattened.limit))
        }
        Err(err) => (Vec::new(), Some(err), 0, budget.report()),
    }
}
