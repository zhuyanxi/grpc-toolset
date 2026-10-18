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
        codec, diff, frame,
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
    is_trailer: bool,
    decompressed_bytes: Option<usize>,
    limit_reached: bool,
    declared: u32,
    actual: usize,
    problem_text: String,
    trailer_headers: Vec<frame::TrailerHeader>,
    trailer_problem_text: String,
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
    let diff_left = signal(cx, || String::new());
    let diff_right = signal(cx, || String::new());
    let diff_left_committed = signal(cx, || String::new());
    let diff_right_committed = signal(cx, || String::new());
    let diff_encoding = signal(cx, || "auto".to_owned());
    let diff_framing = signal(cx, || "auto".to_owned());
    let diff_compression = signal(cx, || "identity".to_owned());
    let local_wire_available = env!("LOCAL_WIRE_WASM_AVAILABLE") == "true";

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

        <div class="field wire-mode-picker">
            <label class="label" for="wire-processing-mode">(language.text("处理位置", "Processing mode"))</label>
            <select
                id="wire-processing-mode"
                class="select"
                data-local-available=(if local_wire_available { "true" } else { "false" })
            >
                <option value="server">(language.text("服务端处理", "Server processing"))</option>
                if local_wire_available {
                    <option value="local">(language.text("浏览器本地处理（WASM）", "Browser-local processing (WASM)"))</option>
                } else {
                    <option value="local" disabled="">(language.text("本地解析器未包含在此构建中", "Local parser is not included in this build"))</option>
                }
            </select>
            <span
                id="wire-processing-mode-note"
                class="hint"
                data-server-text=(language.text("服务端模式会在提交后发送载荷；键入草稿不会自动提交。", "Server mode sends the payload only on submit; typing a draft does not submit it."))
                data-local-text=(language.text("本地模式在浏览器 Worker 中解析粘贴载荷或已选择的明文 h2c prior-knowledge PCAP/PCAPNG；不会向应用发送文件或载荷。", "Local mode parses pasted payloads or explicitly selected cleartext h2c prior-knowledge PCAP/PCAPNG in a browser worker; no file or payload is sent to the application."))
                data-unavailable-text=(language.text("此构建未包含本地 WASM 解析器；需安装 wasm32-unknown-unknown target 后重建。", "This build has no local WASM parser; install the wasm32-unknown-unknown target and rebuild."))
            >
                (language.text("服务端模式会在提交后发送载荷；键入草稿不会自动提交。", "Server mode sends the payload only on submit; typing a draft does not submit it."))
            </span>
        </div>

        <div id="wire-server-workflow">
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
                        if framing.get() != "grpc-web-text" {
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
                        }
                        <div class="field">
                            <label class="label" for="wire-frame">(language.text("消息格式", "Message format"))</label>
                            <select
                                id="wire-frame"
                                class="select"
                                :value=$(framing.get())
                                @change=$(|e: Event| framing.set(e.target.value))
                            >
                                <option value="auto">(language.text("自动识别 gRPC 帧", "Auto-detect gRPC frames"))</option>
                                <option value="framed">(language.text("按 gRPC 帧解析", "Parse as gRPC frames"))</option>
                                <option value="grpc-web-binary">"gRPC-Web Binary"</option>
                                <option value="grpc-web-text">"gRPC-Web Text"</option>
                                <option value="raw">(language.text("当作裸消息", "Treat as raw message"))</option>
                            </select>
                        </div>
                    </div>
                    if framing.get() == "grpc-web-text" {
                        <p class="hint">(language.text(
                            "粘贴完整的 gRPC-Web Text base64 响应体；支持以 padding 分隔的连续编码块。",
                            "Paste the complete gRPC-Web Text base64 response body; consecutive padded chunks are supported."
                        ))</p>
                    }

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

        <section id="wire-diff" class="panel diff-panel">
            <div class="panel-head">
                <h2 class="panel-title">(language.text("比较两份载荷", "Compare two payloads"))</h2>
                <span class="panel-tag">"diff"</span>
            </div>
            <div class="panel-body">
                data_notice(language: language)
                <div class="grid-even">
                    <div class="field">
                        <label class="label" for="wire-diff-left">(language.text("左侧载荷", "Left payload"))</label>
                        <textarea
                            id="wire-diff-left"
                            class="textarea tall"
                            spellcheck="false"
                            data-submit-target="wire-diff-submit"
                            aria-describedby="wire-diff-hint wire-diff-result"
                            :value=$(diff_left.get())
                            @input=$(|e: Event| diff_left.set(e.target.value))
                        ></textarea>
                    </div>
                    <div class="field">
                        <label class="label" for="wire-diff-right">(language.text("右侧载荷", "Right payload"))</label>
                        <textarea
                            id="wire-diff-right"
                            class="textarea tall"
                            spellcheck="false"
                            data-submit-target="wire-diff-submit"
                            aria-describedby="wire-diff-hint wire-diff-result"
                            :value=$(diff_right.get())
                            @input=$(|e: Event| diff_right.set(e.target.value))
                        ></textarea>
                    </div>
                </div>
                <div class="row-2">
                    <div class="field">
                        <label class="label" for="wire-diff-encoding">(language.text("输入编码", "Input encoding"))</label>
                        <select id="wire-diff-encoding" class="select" :value=$(diff_encoding.get()) @change=$(|e: Event| diff_encoding.set(e.target.value))>
                            <option value="auto">(language.text("自动识别", "Auto-detect"))</option>
                            <option value="hex">"hex"</option>
                            <option value="base64">"base64"</option>
                        </select>
                    </div>
                    <div class="field">
                        <label class="label" for="wire-diff-framing">(language.text("消息格式", "Message format"))</label>
                        <select id="wire-diff-framing" class="select" :value=$(diff_framing.get()) @change=$(|e: Event| diff_framing.set(e.target.value))>
                            <option value="auto">(language.text("自动识别", "Auto-detect"))</option>
                            <option value="framed">(language.text("按 gRPC 帧解析", "Parse as gRPC frames"))</option>
                            <option value="raw">(language.text("当作裸消息", "Treat as raw message"))</option>
                        </select>
                    </div>
                    <div class="field">
                        <label class="label" for="wire-diff-compression">(language.text("压缩编码", "Message encoding"))</label>
                        <select id="wire-diff-compression" class="select" :value=$(diff_compression.get()) @change=$(|e: Event| diff_compression.set(e.target.value))>
                            <option value="identity">"identity"</option>
                            <option value="gzip">"gzip"</option>
                        </select>
                    </div>
                </div>
                <p id="wire-diff-hint" class="hint">(language.text(
                    "按字段号路径、重复出现序号和原始线格式字节比较；嵌套候选标为启发式，不代表确定 Schema。",
                    "Compare by field-number path, occurrence and raw wire bytes. Nested candidates are heuristic, not authoritative schema."
                ))</p>
                <button
                    id="wire-diff-submit"
                    class="btn btn-primary"
                    aria-controls="wire-diff-result"
                    @click=$(|_e| {
                        diff_left_committed.set(diff_left.get());
                        diff_right_committed.set(diff_right.get());
                    })
                >
                    (language.text("比较载荷", "Compare payloads"))
                </button>
                <div id="wire-diff-result" class="result-region" aria-live="polite" aria-atomic="true">
                    diff_result(
                        language: $(language_code.get()),
                        left_payload: $(diff_left_committed.get()),
                        right_payload: $(diff_right_committed.get()),
                        encoding: $(diff_encoding.get()),
                        framing: $(diff_framing.get()),
                        compression: $(diff_compression.get()),
                    )
                </div>
            </div>
        </section>
        </div>

        <div id="wire-local-workflow" class="grid" hidden="">
            <section class="panel">
                <div class="panel-head">
                    <h2 class="panel-title">(language.text("浏览器本地输入", "Browser-local input"))</h2>
                    <span class="panel-tag">"local"</span>
                    <button id="wire-local-copy-draft" class="btn btn-sm" type="button">
                        (language.text("复制服务端草稿到本地", "Copy server draft locally"))
                    </button>
                </div>
                <div class="panel-body">
                    <p class="hint">(language.text(
                        "抓包仅支持带客户端连接前言的 h2c prior-knowledge；HTTP/1.1 Upgrade、TLS 和压缩 gRPC 消息不解析。文件仅在点击分析后于 Worker 中读取。",
                        "Captures require the client connection preface for h2c prior-knowledge; HTTP/1.1 Upgrade, TLS, and compressed gRPC messages are not decoded. The file is read in the worker only after Analyze."
                    ))</p>
                    <div class="sect">
                        <div class="field">
                            <label class="label" for="wire-local-capture-file">(language.text("PCAP / PCAPNG 文件", "PCAP / PCAPNG file"))</label>
                            <input
                                id="wire-local-capture-file"
                                class="input"
                                type="file"
                                accept=".pcap,.pcapng,application/vnd.tcpdump.pcap,application/x-pcapng"
                            />
                            <span id="wire-local-capture-status" class="hint" role="status" aria-live="polite">
                                (language.text("最多 8 MiB；选择文件不会读取内容。", "Maximum 8 MiB; selecting a file does not read its contents."))
                            </span>
                        </div>
                        <div class="field">
                            <label class="label" for="wire-local-grpc-ports">(language.text("明文 gRPC TCP 端口", "Cleartext gRPC TCP ports"))</label>
                            <input id="wire-local-grpc-ports" class="input" type="text" value="80,50051" maxlength="64" />
                            <span class="hint">(language.text("逗号分隔，最多 8 个端口。", "Comma-separated, up to 8 ports."))</span>
                        </div>
                        <div class="panel-actions">
                            <button id="wire-local-pcap-submit" class="btn btn-primary" type="button" disabled="" aria-controls="wire-local-result-content">
                                (language.text("分析抓包", "Analyze capture"))
                            </button>
                            <button id="wire-local-cancel" class="btn btn-sm" type="button" disabled="">
                                (language.text("取消", "Cancel"))
                            </button>
                        </div>
                    </div>
                    <div class="sect">
                        <p class="sect-label">(language.text("手动载荷", "Manual payload"))</p>
                    <div class="field">
                        <label class="label" for="wire-local-input">(language.text("消息载荷", "Message payload"))</label>
                        <textarea
                            id="wire-local-input"
                            class="textarea tall"
                            spellcheck="false"
                            data-submit-target="wire-local-submit"
                        ></textarea>
                    </div>
                    <div class="row-2">
                        <div class="field">
                            <label class="label" for="wire-local-encoding">(language.text("输入编码", "Input encoding"))</label>
                            <select id="wire-local-encoding" class="select">
                                <option value="auto">(language.text("自动识别", "Auto-detect"))</option>
                                <option value="hex">"hex"</option>
                                <option value="base64">"base64"</option>
                            </select>
                        </div>
                        <div class="field">
                            <label class="label" for="wire-local-framing">(language.text("消息格式", "Message format"))</label>
                            <select id="wire-local-framing" class="select">
                                <option value="auto">(language.text("自动识别", "Auto-detect"))</option>
                                <option value="framed">(language.text("按 gRPC 帧解析", "Parse as gRPC frames"))</option>
                                <option value="raw">(language.text("当作裸消息", "Treat as raw message"))</option>
                            </select>
                        </div>
                    </div>
                    <span id="wire-local-copy-status" class="copy-status" role="status" aria-live="polite"></span>
                    <button id="wire-local-submit" class="btn btn-primary" type="button" aria-controls="wire-local-result-content">
                        (language.text("本地解析", "Decode locally"))
                    </button>
                    </div>
                </div>
            </section>
            <section id="wire-local-result" class="panel">
                <div class="panel-head">
                    <h2 class="panel-title">(language.text("本地解析结果", "Local decode result"))</h2>
                    <span class="panel-tag">"worker"</span>
                </div>
                <div id="wire-local-result-content" class="panel-body result-region" aria-live="polite" aria-atomic="true">
                    <div class="empty">(language.text("提交后在浏览器本地显示解析结果。", "Submit to display locally parsed results."))</div>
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
    let grpc_web = matches!(framing.as_str(), "grpc-web-binary" | "grpc-web-text");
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
                                <span class=(badge_class(!out.problem_text.is_empty() || !out.error_text.is_empty() || !out.trailer_problem_text.is_empty()))>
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
                            if !out.error_text.is_empty() {
                                actionable_error(detail: out.error_text, language: language)
                            }
                            if !out.problem_text.is_empty() {
                                actionable_error(detail: out.problem_text, language: language)
                            }
                            if !out.trailer_problem_text.is_empty() {
                                actionable_error(detail: out.trailer_problem_text, language: language)
                            }
                            if out.is_trailer {
                                <div class="banner banner-info trailer-summary" role="status">
                                    <div class="banner-title">(language.text("gRPC-Web trailer 帧", "gRPC-Web trailer frame"))</div>
                                    if out.trailer_headers.is_empty() {
                                        <div class="empty">(language.text("没有可显示的 trailer 字段", "No trailer fields to display"))</div>
                                    } else {
                                        <dl class="kv">
                                            for header in out.trailer_headers {
                                                <div>
                                                    <dt>(header.name)</dt>
                                                    <dd>(format!("{} · {} {}", language.text("值已隐藏", "value hidden"), header.value_bytes, language.text("字节", "bytes")))</dd>
                                                </div>
                                            }
                                        </dl>
                                    }
                                </div>
                            } else {
                                if let Some(decompressed_bytes) = out.decompressed_bytes {
                                    <div class="banner banner-info" role="status" aria-live="polite">
                                        <div class="banner-title">(language.text("gzip 解压完成", "gzip decompressed"))</div>
                                        <div>(format!("{} {}", decompressed_bytes, language.text("解压后字节", "decompressed bytes")))</div>
                                    </div>
                                }
                                if out.rows.is_empty() {
                                    <div class="empty">(language.text("该帧没有解析出任何字段", "This frame contained no decoded fields"))</div>
                                }
                                if !out.rows.is_empty() {
                                    wire_table(rows: out.rows, language: language)
                                }
                            }
                        </div>
                    }
                </div>

                <div class="sect">
                    <div class="output-head">
                        <p class="sect-label">(if grpc_web {
                            language.text("数据帧字节 / hexdump", "Data-frame bytes / hexdump")
                        } else {
                            language.text("原始字节 / hexdump", "Raw bytes / hexdump")
                        })</p>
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
                        <p class="sect-label">(if grpc_web { "data frames base64" } else { "base64" })</p>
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

#[shard]
async fn diff_result(
    language: String,
    left_payload: String,
    right_payload: String,
    encoding: String,
    framing: String,
    compression: String,
) -> Result<impl View> {
    let language = Language::from_code(&language);
    let mut error = String::new();
    let mut comparison = None;

    if left_payload.trim().is_empty() && right_payload.trim().is_empty() {
    } else if left_payload.trim().is_empty() {
        error = language
            .text("左侧载荷为空。", "Left input is empty.")
            .to_owned();
    } else if right_payload.trim().is_empty() {
        error = language
            .text("右侧载荷为空。", "Right input is empty.")
            .to_owned();
    } else {
        let mut budget = ResourceBudget::configured();
        match diff::compare_payloads(
            &left_payload,
            &right_payload,
            &encoding,
            &framing,
            &compression,
            language,
            &mut budget,
        ) {
            Ok(result) => comparison = Some(result),
            Err(detail) => error = detail,
        }
    }

    let mut summary = Vec::new();
    let mut differences = 0usize;
    if let Some(result) = comparison.as_ref() {
        differences = result
            .frames
            .iter()
            .flat_map(|frame| &frame.fields)
            .filter(|field| field.status != diff::ChangeKind::Unchanged)
            .count();
        let uncertain = result
            .frames
            .iter()
            .flat_map(|frame| &frame.fields)
            .filter(|field| field.status == diff::ChangeKind::Uncertain)
            .count();
        summary = vec![
            (
                language.text("左侧格式", "Left format").to_owned(),
                if result.left_framed {
                    language.text("gRPC 帧", "gRPC framed").to_owned()
                } else {
                    language.text("裸消息", "Raw message").to_owned()
                },
            ),
            (
                language.text("右侧格式", "Right format").to_owned(),
                if result.right_framed {
                    language.text("gRPC 帧", "gRPC framed").to_owned()
                } else {
                    language.text("裸消息", "Raw message").to_owned()
                },
            ),
            (
                language.text("左侧字节", "Left bytes").to_owned(),
                result.left_bytes.to_string(),
            ),
            (
                language.text("右侧字节", "Right bytes").to_owned(),
                result.right_bytes.to_string(),
            ),
            (
                language.text("差异字段", "Different fields").to_owned(),
                differences.to_string(),
            ),
            (
                language.text("不确定项", "Uncertain fields").to_owned(),
                uncertain.to_string(),
            ),
        ];
    }

    Ok(view! {
        if left_payload.trim().is_empty() && right_payload.trim().is_empty() {
            <div class="empty">(language.text(
                "填写左右两侧载荷后点击「比较载荷」。",
                "Paste both payloads and click “Compare payloads”."
            ))</div>
        } else if !error.is_empty() {
            actionable_error(detail: error, language: language)
        } else if let Some(result) = comparison {
            <div class=(if result.complete { "result-state result-state-ok" } else { "result-state" }) role="status">
                (if result.complete && differences == 0 {
                    language.text("比较完成：无差异", "Comparison complete: no differences")
                } else if result.complete {
                    language.text("比较完成", "Comparison complete")
                } else {
                    language.text("比较不完整", "Comparison incomplete")
                })
            </div>
            metrics(items: summary)
            if let Some(limit) = result.limit {
                <div class="banner banner-info" role="status">(limit.message(language))</div>
            }
            for frame in result.frames {
                <section class="diff-frame sect">
                    <div class="frame-head">
                        <span>(format!("{} #{}", language.text("帧", "Frame"), frame.index))</span>
                        <span>(diff_frame_offset(frame.left_offset, language.text("左", "L"), language))</span>
                        <span>(diff_frame_offset(frame.right_offset, language.text("右", "R"), language))</span>
                    </div>
                    if let Some(issue) = frame.left_issue {
                        actionable_error(detail: format!("{}: {issue}", language.text("左侧", "Left")), language: language)
                    }
                    if let Some(issue) = frame.right_issue {
                        actionable_error(detail: format!("{}: {issue}", language.text("右侧", "Right")), language: language)
                    }
                    if frame.fields.is_empty() {
                        <div class="empty">(language.text("该帧没有可比较的完整字段", "This frame has no complete comparable fields"))</div>
                    } else {
                        <div class="table-wrap">
                            <table class="ftable diff-table">
                                <thead>
                                    <tr>
                                        <th>(language.text("字段路径 / 出现序号", "Field path / occurrence"))</th>
                                        <th>(language.text("变化", "Change"))</th>
                                        <th>(language.text("左侧", "Left"))</th>
                                        <th>(language.text("右侧", "Right"))</th>
                                    </tr>
                                </thead>
                                <tbody>
                                    for field in frame.fields {
                                        <tr>
                                            <td class="path">
                                                (field.path)
                                                if field.heuristic {
                                                    <span class="badge">(language.text("启发式嵌套", "heuristic nesting"))</span>
                                                }
                                            </td>
                                            <td><span class=(format!("badge {}", field.status.class()))>(field.status.label(language))</span></td>
                                            <td>
                                                if let Some(side) = field.left {
                                                    <div class="wire">(side.wire.clone())</div>
                                                    <div class="raw">(diff_field_offset(&side, language))</div>
                                                    <div class="val">(side.value.clone())</div>
                                                    <code class="raw">(side.raw_hex.clone())</code>
                                                } else {
                                                    <span class="hint">"-"</span>
                                                }
                                            </td>
                                            <td>
                                                if let Some(side) = field.right {
                                                    <div class="wire">(side.wire.clone())</div>
                                                    <div class="raw">(diff_field_offset(&side, language))</div>
                                                    <div class="val">(side.value.clone())</div>
                                                    <code class="raw">(side.raw_hex.clone())</code>
                                                } else {
                                                    <span class="hint">"-"</span>
                                                }
                                            </td>
                                        </tr>
                                    }
                                </tbody>
                            </table>
                        </div>
                    }
                </section>
            }
        }
    })
}

fn diff_frame_offset(offset: Option<usize>, side: &str, language: Language) -> String {
    match offset {
        Some(offset) => format!("{side} {} {offset:#x}", language.text("偏移", "offset")),
        None => format!("{side} {}", language.text("帧不存在", "frame missing")),
    }
}

fn diff_field_offset(field: &diff::FieldSide, language: Language) -> String {
    match field.offset {
        Some(offset) => format!(
            "{} {offset:#x}",
            language.text("绝对偏移", "Absolute offset")
        ),
        None => format!(
            "{} {:#x}",
            language.text("解压载荷偏移", "Decoded payload offset"),
            field.payload_offset
        ),
    }
}

fn frame_status(frame: &FrameOut, language: Language) -> String {
    if frame.limit_reached {
        language.text("已受限", "Limited").to_owned()
    } else if !frame.error_text.is_empty() || !frame.trailer_problem_text.is_empty() {
        language.text("解析出错", "Decode error").to_owned()
    } else if !frame.problem_text.is_empty() {
        language.text("帧不完整", "Incomplete frame").to_owned()
    } else if frame.is_trailer {
        language.text("Trailer", "Trailer").to_owned()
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
    let grpc_web_text = mode == "grpc-web-text";
    let grpc_web = grpc_web_text || mode == "grpc-web-binary";
    let bytes = if grpc_web_text {
        frame::decode_grpc_web_text_with_budget(input, language, &mut budget)?
    } else {
        let encoding = codec::Encoding::parse(enc);
        codec::decode_with_budget(input, encoding, language, &mut budget)?
    };
    let mut display_bytes = if grpc_web { Vec::new() } else { bytes.clone() };
    let mut display_bytes_complete = true;

    let framed = match mode {
        "framed" | "grpc-web-binary" | "grpc-web-text" => true,
        "raw" => false,
        _ => frame::looks_framed(&bytes),
    };

    let mut frames_out = Vec::new();
    let mut total_fields = 0usize;
    let mut max_depth = 0usize;
    let analysis_limit;

    if framed {
        let parsed = if grpc_web {
            frame::parse_grpc_web_frames_with_budget(&bytes, language, &mut budget)
        } else {
            frame::parse_frames_with_budget(&bytes, language, &mut budget)
        };
        let mut branch_limit = parsed.limit;
        if grpc_web {
            display_bytes_complete = parsed.limit.is_none();
            for frame in &parsed.frames {
                if frame.is_trailer {
                    continue;
                }
                if frame.problem.is_some() {
                    display_bytes_complete = false;
                    continue;
                }

                let end = frame
                    .offset
                    .saturating_add(5)
                    .saturating_add(frame.payload.len());
                if let Some(raw_frame) = bytes.get(frame.offset..end) {
                    display_bytes.extend_from_slice(raw_frame);
                } else {
                    display_bytes_complete = false;
                }
            }
        }
        for raw in parsed.frames {
            let mut decompressed_payload = None;
            let mut compression_error = None;
            let mut decompression_limit = None;
            let mut trailer_headers = Vec::new();
            let mut trailer_problem_text = String::new();
            let mut trailer_limit = None;
            if raw.compressed && !raw.is_trailer && raw.problem.is_none() {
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

            if raw.is_trailer && raw.problem.is_none() {
                let trailers =
                    frame::parse_trailer_headers_with_budget(&raw.payload, language, &mut budget);
                trailer_headers = trailers.headers;
                trailer_problem_text = trailers.problem.unwrap_or_default();
                trailer_limit = trailers.limit;
                branch_limit = branch_limit.or(budget.report());
            }

            let can_decode = !raw.is_trailer
                && (!raw.compressed || decompressed_payload.is_some())
                && (!grpc_web || raw.problem.is_none());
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
                is_trailer: raw.is_trailer,
                decompressed_bytes: decompressed_payload.as_ref().map(Vec::len),
                limit_reached: decompression_limit.is_some()
                    || message_limit.is_some()
                    || trailer_limit.is_some(),
                declared: raw.declared_len,
                actual: raw.payload.len(),
                problem_text: raw.problem.unwrap_or_default(),
                trailer_headers,
                trailer_problem_text,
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
            is_trailer: false,
            decompressed_bytes: None,
            limit_reached: false,
            declared: bytes.len() as u32,
            actual: bytes.len(),
            problem_text: String::new(),
            trailer_headers: Vec::new(),
            trailer_problem_text: String::new(),
            rows,
            error_text: error.unwrap_or_default(),
            depth,
        });
        analysis_limit = message_limit.or(budget.report());
    }

    let base64 = codec::to_base64_with_budget(&display_bytes, &mut budget);
    let dump = codec::hexdump_with_budget(&display_bytes, language, &mut budget);
    let base64_complete =
        display_bytes_complete && base64.len() == display_bytes.len().div_ceil(3) * 4;
    let dump_available = !display_bytes.is_empty();
    let dump_complete =
        display_bytes_complete && (display_bytes.is_empty() || dump.ends_with('\n'));
    let fields_available = frames_out.iter().any(|frame| !frame.rows.is_empty());
    let frames_complete = frames_out.iter().all(|frame| {
        frame.error_text.is_empty()
            && frame.problem_text.is_empty()
            && frame.trailer_problem_text.is_empty()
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
                let protocol = if grpc_web_text {
                    language.text("gRPC-Web Text", "gRPC-Web Text")
                } else if grpc_web {
                    language.text("gRPC-Web Binary", "gRPC-Web Binary")
                } else {
                    "gRPC"
                };
                format!(
                    "{protocol} · {} {}",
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
        base64_available: !display_bytes.is_empty(),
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
