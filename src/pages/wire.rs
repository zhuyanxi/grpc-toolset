//! 无 Schema 解析页：输入载荷 → 启发式还原字段树。

use topcoat::{
    Result,
    context::Cx,
    router::page,
    runtime::{Event, shard, signal},
    view::{View, view},
};

use crate::{
    components::{banner, metrics, wire_table},
    pb::{codec, frame, wire},
};

/// 示例载荷：一个 gRPC 帧，内含 string、varint、嵌套消息与 double。
const SAMPLE: &str =
    "00 00 00 00 18 0a 04 67 72 70 63 10 96 01 1a 04 0a 02 73 68 21 00 00 00 00 00 00 0c 40";

/// 一个帧的解析结果。
struct FrameOut {
    index: usize,
    offset: usize,
    compressed: bool,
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
async fn wire_page() -> Result<impl View> {
    Ok(view! {
        <div class="page-head">
            <h1 class="page-title">"无 Schema 反序列化"</h1>
            <p class="page-sub">
                "没有 proto 也能看。粘贴 hex 或 base64 载荷，工具按 protobuf 线格式还原字段树，"
                "并对每个字段给出全部候选解释——字段的语义由你根据业务上下文判断。"
            </p>
        </div>

        workbench()
    })
}

#[shard]
async fn workbench(cx: &Cx) -> Result<impl View> {
    // 输入框的当前内容：只在浏览器里读写，服务端不读，避免每次按键都回服务端。
    let payload = signal(cx, String::new);
    // 点击"解析"后提交的快照：服务端读取它，因此变化会触发本 shard 重渲染。
    let committed = signal(cx, String::new);
    let encoding = signal(cx, || "auto".to_owned());
    let framing = signal(cx, || "auto".to_owned());

    let input = committed.get();
    let enc = encoding.get();
    let mode = framing.get();

    let mut phase = Phase::Idle;
    let mut error: Option<String> = None;
    let mut frames: Vec<FrameOut> = Vec::new();
    let mut summary: Vec<(String, String)> = Vec::new();
    let mut dump = String::new();

    if !input.trim().is_empty() {
        match analyze(&input, &enc, &mode) {
            Err(err) => {
                phase = Phase::Failed;
                error = Some(err);
            }
            Ok(out) => {
                phase = Phase::Done;
                summary = out.summary;
                frames = out.frames;
                dump = out.dump;
            }
        }
    }

    Ok(view! {
        <div class="grid">
            <section class="panel">
                <div class="panel-head">
                    <h2 class="panel-title">"载荷输入"</h2>
                    <span class="panel-tag">"input"</span>
                    <div class="panel-actions">
                        <button
                            class="btn btn-sm"
                            @click=$(|_e| {
                                payload.set(SAMPLE.to_owned());
                                committed.set(SAMPLE.to_owned());
                            })
                        >
                            "载入示例"
                        </button>
                        <button
                            class="btn btn-sm"
                            @click=$(|_e| {
                                payload.set("".to_owned());
                                committed.set("".to_owned());
                            })
                        >
                            "清空"
                        </button>
                    </div>
                </div>
                <div class="panel-body">
                    <div class="field">
                        <label class="label" for="wire-input">"消息载荷"</label>
                        <textarea
                            id="wire-input"
                            class="textarea tall"
                            spellcheck="false"
                            placeholder="0a 04 67 72 70 63 10 96 01 …"
                            :value=$(payload.get())
                            @input=$(|e: Event| payload.set(e.target.value))
                        ></textarea>
                        <span class="hint">"支持 0a 05 …、0a:05:…、\\x0a\\x05 以及标准 / URL 安全的 base64"</span>
                    </div>

                    <div class="row-2">
                        <div class="field">
                            <label class="label" for="wire-enc">"输入编码"</label>
                            <select
                                id="wire-enc"
                                class="select"
                                :value=$(encoding.get())
                                @change=$(|e: Event| encoding.set(e.target.value))
                            >
                                <option value="auto">"自动识别"</option>
                                <option value="hex">"hex"</option>
                                <option value="base64">"base64"</option>
                            </select>
                        </div>
                        <div class="field">
                            <label class="label" for="wire-frame">"分帧方式"</label>
                            <select
                                id="wire-frame"
                                class="select"
                                :value=$(framing.get())
                                @change=$(|e: Event| framing.set(e.target.value))
                            >
                                <option value="auto">"自动识别 gRPC 帧"</option>
                                <option value="framed">"按 gRPC 帧解析"</option>
                                <option value="raw">"当作裸消息"</option>
                            </select>
                        </div>
                    </div>

                    <button
                        class="btn btn-primary"
                        @click=$(|_e| committed.set(payload.get()))
                    >
                        "解析载荷"
                    </button>
                </div>
            </section>

            <section class="panel">
                <div class="panel-head">
                    <h2 class="panel-title">"解析结果"</h2>
                    <span class="panel-tag">"output"</span>
                </div>
                <div class="panel-body">
                    match phase {
                        Phase::Idle => <div class="empty">
                            "尚未提交载荷。粘贴内容后点击「解析载荷」，或点「载入示例」直接看效果。"
                        </div>,

                        Phase::Failed => banner(
                            tone: "err",
                            title: "解析失败",
                            body: error.unwrap_or_default(),
                        ),

                        Phase::Done => {
                            metrics(items: summary)

                            <div class="sect">
                                for frame_out in frames {
                                    <div class="frame-block">
                                        <div class="frame-head">
                                            <span>"帧 #"(frame_out.index)</span>
                                            <span>"偏移 "(format!("{:#x}", frame_out.offset))</span>
                                            <span class=(badge_class(!frame_out.problem_text.is_empty() || !frame_out.error_text.is_empty()))>
                                                (frame_status(&frame_out))
                                            </span>
                                            <span>"声明长度 "(frame_out.declared)" / 实际 "(frame_out.actual)" 字节"</span>
                                            if frame_out.compressed {
                                                <span class="badge badge-warn">"已压缩"</span>
                                            }
                                            <span>"嵌套深度 "(frame_out.depth)</span>
                                        </div>
                                        if !frame_out.error_text.is_empty() {
                                            <div class="banner banner-err">(frame_out.error_text)</div>
                                        }
                                        if !frame_out.problem_text.is_empty() {
                                            <div class="banner banner-info">(frame_out.problem_text)</div>
                                        }
                                        if frame_out.rows.is_empty() {
                                            <div class="empty">"该帧没有解析出任何字段"</div>
                                        }
                                        if !frame_out.rows.is_empty() {
                                            wire_table(rows: frame_out.rows)
                                        }
                                    </div>
                                }
                            </div>

                            <div class="sect">
                                <p class="sect-label">"原始字节"</p>
                                <pre class="dump">(dump)</pre>
                            </div>
                        },
                    }
                </div>
            </section>
        </div>
    })
}

fn frame_status(frame: &FrameOut) -> String {
    if !frame.error_text.is_empty() {
        "解析出错".to_owned()
    } else if !frame.problem_text.is_empty() {
        "帧不完整".to_owned()
    } else {
        "OK".to_owned()
    }
}

fn badge_class(bad: bool) -> &'static str {
    if bad { "badge badge-err" } else { "badge badge-ok" }
}

struct Output {
    summary: Vec<(String, String)>,
    frames: Vec<FrameOut>,
    dump: String,
}

fn analyze(input: &str, enc: &str, mode: &str) -> Result<Output, String> {
    let encoding = codec::Encoding::parse(enc);
    let bytes = codec::decode(input, encoding)?;

    let framed = match mode {
        "framed" => true,
        "raw" => false,
        _ => frame::looks_framed(&bytes),
    };

    let mut frames_out = Vec::new();
    let mut total_fields = 0usize;
    let mut max_depth = 0usize;

    if framed {
        for raw in frame::parse_frames(&bytes) {
            let (rows, error, depth) = match wire::parse_message(&raw.payload) {
                Ok(fields) => {
                    let rows = wire::flatten(&fields);
                    let depth = rows.iter().map(|r| r.depth).max().unwrap_or(0) + 1;
                    (rows, None, depth)
                }
                Err(err) => (Vec::new(), Some(err), 0),
            };

            total_fields += rows.len();
            max_depth = max_depth.max(depth);

            frames_out.push(FrameOut {
                index: raw.index,
                offset: raw.offset,
                compressed: raw.compressed,
                declared: raw.declared_len,
                actual: raw.payload.len(),
                problem_text: raw.problem.unwrap_or_default(),
                rows,
                error_text: error.unwrap_or_default(),
                depth,
            });
        }
    } else {
        let (rows, error, depth) = match wire::parse_message(&bytes) {
            Ok(fields) => {
                let rows = wire::flatten(&fields);
                let depth = rows.iter().map(|r| r.depth).max().unwrap_or(0) + 1;
                (rows, None, depth)
            }
            Err(err) => (Vec::new(), Some(err), 0),
        };

        total_fields = rows.len();
        max_depth = depth;

        frames_out.push(FrameOut {
            index: 0,
            offset: 0,
            compressed: false,
            declared: bytes.len() as u32,
            actual: bytes.len(),
            problem_text: String::new(),
            rows,
            error_text: error.unwrap_or_default(),
            depth,
        });
    }

    let summary = vec![
        ("总字节".to_owned(), bytes.len().to_string()),
        (
            "分帧".to_owned(),
            if framed {
                format!("gRPC · {} 帧", frames_out.len())
            } else {
                "裸消息".to_owned()
            },
        ),
        ("字段数".to_owned(), total_fields.to_string()),
        ("最大嵌套".to_owned(), format!("{max_depth} 层")),
        (
            "base64".to_owned(),
            codec::to_base64(&bytes),
        ),
    ];

    Ok(Output {
        summary,
        frames: frames_out,
        dump: codec::hexdump(&bytes),
    })
}
