//! Schema 编解码页：粘贴 .proto 源码，双向转换字节与 JSON。
//!
//! 页面持有全部输入状态，并把「已应用的 schema / 目标消息 / 已提交的载荷」
//! 作为参数传给两个 `#[shard]`，反序列化与序列化各自独立重渲染。

use topcoat::{
    Result,
    context::Cx,
    router::page,
    runtime::{Event, shard, signal},
    view::{View, view},
};

use crate::{
    components::{
        actionable_error, copy_button, data_notice, metrics, passive_actionable_error,
        schema_table, unknown_fields_notice,
    },
    i18n::{Language, language_from_request},
    pb::{
        codec,
        limits::{LimitReport, ResourceBudget},
        schema as pbs,
    },
};

const SAMPLE_PROTO: &str = r#"syntax = "proto3";

package helloworld;

enum Status {
  STATUS_UNSPECIFIED = 0;
  STATUS_OK = 1;
  STATUS_BUSY = 2;
}

message HelloRequest {
  string name = 1;
  int32 count = 2;
  repeated string tags = 3;
  Status status = 4;
  Meta meta = 5;
}

message Meta {
  string region = 1;
  double score = 2;
}

message HelloReply {
  string message = 1;
  int64 ts = 2;
  repeated HelloRequest history = 3;
}
"#;

const SAMPLE_MESSAGE: &str = "helloworld.HelloReply";
const SAMPLE_PAYLOAD: &str = "0a 02 68 69 10 80 e2 cf aa 06";
const SAMPLE_JSON: &str = r#"{
  "message": "hi",
  "ts": 1700000000,
  "history": [
    {
      "name": "grpc",
      "count": 3,
      "tags": ["a", "b"],
      "status": "STATUS_OK"
    }
  ]
}"#;

/// 决定每个工作区渲染哪一个状态。
enum Phase {
    Idle,
    Failed,
    Done,
}

#[page("/schema")]
async fn schema_page(cx: &Cx) -> Result<impl View> {
    let language = language_from_request(cx);
    let language_code = signal(cx, || language.code().to_owned());
    let apply_status = signal(cx, || "idle".to_owned());
    let decode_status = signal(cx, || "idle".to_owned());
    let encode_status = signal(cx, || "idle".to_owned());
    let proto = signal(cx, || SAMPLE_PROTO.to_owned());
    let applied = signal(cx, || SAMPLE_PROTO.to_owned());
    let message = signal(cx, || SAMPLE_MESSAGE.to_owned());

    let payload = signal(cx, || SAMPLE_PAYLOAD.to_owned());
    let payload_committed = signal(cx, || SAMPLE_PAYLOAD.to_owned());
    let encoding = signal(cx, || "auto".to_owned());

    let json = signal(cx, || SAMPLE_JSON.to_owned());
    let json_committed = signal(cx, || SAMPLE_JSON.to_owned());

    // 服务端读取「已应用」的源码：点击「应用 Schema」时整页重渲染，
    // 从而刷新编译结果与消息列表。
    let applied_text = applied.get();
    let mut compile_budget = ResourceBudget::configured();
    let (schema_error, messages) = match pbs::compile_with_budget(
        &applied_text,
        "schema.proto",
        language,
        &mut compile_budget,
    ) {
        Ok(parsed) => (String::new(), parsed.messages().to_vec()),
        Err(err) => (
            format!(
                "{}: {err}",
                language.text("schema 编译失败", "Schema compilation failed")
            ),
            Vec::new(),
        ),
    };

    Ok(view! {
        <div class="page-head">
            <h1 class="page-title">(language.text("有 Schema 的序列化与反序列化", "Schema serialization and deserialization"))</h1>
            <p class="page-sub">
                (language.text(
                    "粘贴 .proto 源码，工具在内存中编译（无需 protoc），再用反射完成双向转换：字节 → 结构化字段 → JSON，以及 JSON → 字节。字段名、枚举名、嵌套消息、repeated 与 map 都按 schema 还原。",
                    "Paste .proto source, compile it in memory (no protoc required), and convert in both directions: bytes → structured fields → JSON and JSON → bytes. Field names, enum names, nested messages, repeated fields, and maps follow the schema."
                ))
            </p>
        </div>

        <div class="stack">
            <section class="panel">
                <div class="panel-head">
                    <h2 class="panel-title">(language.text("Schema 定义", "Schema definition"))</h2>
                    <span class="panel-tag">"proto"</span>
                    <div class="panel-actions">
                        <button class="btn btn-sm" @click=$(|_e| proto.set(SAMPLE_PROTO.to_owned()))>
                            (language.text("重置为示例", "Reset example"))
                        </button>
                        <button class="btn btn-sm" @click=$(|_e| proto.set("".to_owned()))>
                            (language.text("清空", "Clear"))
                        </button>
                        <button
                            id="schema-apply"
                            class="btn btn-sm btn-primary"
                            @click=$(|_e| {
                                apply_status.set("pending".to_owned());
                                applied.set(proto.get());
                            })
                        >
                            (language.text("应用 Schema", "Apply schema"))
                        </button>
                    </div>
                </div>
                <div class="panel-body">
                    data_notice(language: language)
                    <div class="field">
                        <label class="label" for="schema-src">(language.text(".proto 源码", ".proto source"))</label>
                        <textarea
                            id="schema-src"
                            class="textarea proto"
                            spellcheck="false"
                            aria-invalid=(if schema_error.is_empty() { "false" } else { "true" })
                            aria-describedby="schema-src-hint schema-apply-result"
                            aria-errormessage="schema-apply-result"
                            data-submit-target="schema-apply"
                            :value=$(proto.get())
                            @input=$(|e: Event| proto.set(e.target.value))
                        ></textarea>
                        <span id="schema-src-hint" class="hint">(language.text(
                            "改动后点击「应用 Schema」编译；标准库 google/protobuf/* 可直接 import",
                            "Click “Apply schema” after editing; google/protobuf/* standard imports are available"
                        ))</span>
                    </div>

                    <div class="submit-feedback" role="status" aria-live="polite">
                        if apply_status.get() == "pending" {
                            <span class="submit-feedback-pending">(language.text("正在应用 Schema…", "Applying schema…"))</span>
                            <a class="result-jump" href="#schema-apply-result">(language.text("查看编译结果 →", "View compile result →"))</a>
                        }
                    </div>

                    <div id="schema-apply-result" class="result-region" aria-live="polite" aria-atomic="true">
                        if !schema_error.is_empty() {
                            actionable_error(detail: schema_error, language: language)
                        }

                        if !messages.is_empty() {
                            <div class="result-state result-state-ok" role="status">
                                (language.text("Schema 已应用", "Schema applied"))
                            </div>
                        <div class="field">
                            <span class="sect-label">(language.text("已定义的消息（点击填入目标消息名）", "Defined messages (click to fill the target message)"))</span>
                            <div class="msgpick">
                                for name in messages {
                                    <button @click=$(|_e| message.set(name.to_owned()))>(name)</button>
                                }
                            </div>
                        </div>
                        }
                    </div>
                </div>
            </section>

            <div class="grid-even">
                <section class="panel">
                    <div class="panel-head">
                        <h2 class="panel-title">(language.text("反序列化：字节 → 结构", "Deserialization: bytes → structure"))</h2>
                        <span class="panel-tag">"decode"</span>
                    </div>
                    <div class="panel-body">
                        <div class="row-2">
                            <div class="field">
                                <label class="label" for="schema-msg">(language.text("目标消息名", "Target message"))</label>
                                <input
                                    id="schema-msg"
                                    class="input"
                                    spellcheck="false"
                                    aria-invalid="false"
                                    aria-describedby="schema-decode-result"
                                    aria-errormessage="schema-decode-result"
                                    :value=$(message.get())
                                    @change=$(|e: Event| message.set(e.target.value))
                                >
                            </div>
                            <div class="field">
                                <label class="label" for="schema-enc">(language.text("输入编码", "Input encoding"))</label>
                                <select
                                    id="schema-enc"
                                    class="select"
                                    :value=$(encoding.get())
                                    @change=$(|e: Event| encoding.set(e.target.value))
                                >
                                    <option value="auto">(language.text("自动识别", "Auto-detect"))</option>
                                    <option value="hex">"hex"</option>
                                    <option value="base64">"base64"</option>
                                </select>
                            </div>
                        </div>

                        <div class="field">
                            <label class="label" for="schema-payload">(language.text("消息载荷", "Message payload"))</label>
                            <textarea
                                id="schema-payload"
                                class="textarea"
                                spellcheck="false"
                                aria-invalid="false"
                                aria-describedby="schema-payload-hint schema-decode-result"
                                aria-errormessage="schema-decode-result"
                                data-submit-target="schema-decode-submit"
                                :value=$(payload.get())
                                @input=$(|e: Event| payload.set(e.target.value))
                            ></textarea>
                            <span id="schema-payload-hint" class="hint">(language.text("输入 protobuf 字节或编码文本", "Enter protobuf bytes or encoded text"))</span>
                        </div>

                        <button
                            id="schema-decode-submit"
                            class="btn btn-primary"
                            aria-controls="schema-decode-result"
                            @click=$(|_e| {
                                let next = payload.get();
                                decode_status.set(if next.trim().is_empty() {
                                    "idle".to_owned()
                                } else {
                                    "pending".to_owned()
                                });
                                payload_committed.set(next);
                            })
                        >
                            (language.text("反序列化", "Deserialize"))
                        </button>
                        <div class="submit-feedback" role="status" aria-live="polite">
                            if decode_status.get() == "pending" {
                                <span class="submit-feedback-pending">(language.text("正在反序列化…", "Deserializing…"))</span>
                                <a class="result-jump" href="#schema-decode-result">(language.text("查看反序列化结果 →", "View deserialization result →"))</a>
                            }
                        </div>

                        <div id="schema-decode-result" class="sect result-region" aria-live="polite" aria-atomic="true">
                            decode_result(
                                language: $(language_code.get()),
                                proto: $(applied.get()),
                                message: $(message.get()),
                                payload: $(payload_committed.get()),
                                encoding: $(encoding.get()),
                            )
                        </div>
                    </div>
                </section>

                <section class="panel">
                    <div class="panel-head">
                        <h2 class="panel-title">(language.text("序列化：JSON → 字节", "Serialization: JSON → bytes"))</h2>
                        <span class="panel-tag">"encode"</span>
                    </div>
                    <div class="panel-body">
                        <div class="field">
                            <label class="label" for="schema-json">
                                (language.text(
                                    "消息 JSON（规范 JSON 映射，int64 也可写字符串）",
                                    "Message JSON (canonical mapping; int64 may also be a string)"
                                ))
                            </label>
                            <textarea
                                id="schema-json"
                                class="textarea tall"
                                spellcheck="false"
                                aria-invalid="false"
                                aria-describedby="schema-json-hint schema-encode-result"
                                aria-errormessage="schema-encode-result"
                                data-submit-target="schema-encode-submit"
                                :value=$(json.get())
                                @input=$(|e: Event| json.set(e.target.value))
                            ></textarea>
                            <span id="schema-json-hint" class="hint">(language.text("输入符合当前 Schema 的 JSON", "Enter JSON matching the current schema"))</span>
                        </div>

                        <button
                            id="schema-encode-submit"
                            class="btn btn-primary"
                            aria-controls="schema-encode-result"
                            @click=$(|_e| {
                                let next = json.get();
                                encode_status.set(if next.trim().is_empty() {
                                    "idle".to_owned()
                                } else {
                                    "pending".to_owned()
                                });
                                json_committed.set(next);
                            })
                        >
                            (language.text("序列化", "Serialize"))
                        </button>
                        <div class="submit-feedback" role="status" aria-live="polite">
                            if encode_status.get() == "pending" {
                                <span class="submit-feedback-pending">(language.text("正在序列化…", "Serializing…"))</span>
                                <a class="result-jump" href="#schema-encode-result">(language.text("查看序列化结果 →", "View serialization result →"))</a>
                            }
                        </div>

                        <div id="schema-encode-result" class="sect result-region" aria-live="polite" aria-atomic="true">
                            encode_result(
                                language: $(language_code.get()),
                                proto: $(applied.get()),
                                message: $(message.get()),
                                json: $(json_committed.get()),
                            )
                        </div>
                    </div>
                </section>
            </div>
        </div>
    })
}

#[shard]
async fn decode_result(
    language: String,
    proto: String,
    message: String,
    payload: String,
    encoding: String,
) -> Result<impl View> {
    let language = Language::from_code(&language);
    let mut phase = Phase::Idle;
    let mut error = String::new();
    let mut rows: Vec<pbs::Row> = Vec::new();
    let mut json = String::new();
    let mut meta: Vec<(String, String)> = Vec::new();
    let mut limit: Option<LimitReport> = None;
    let mut schema_unavailable = false;
    let mut unknown: Vec<u32> = Vec::new();

    if !payload.trim().is_empty() {
        phase = Phase::Failed;
        error = language
            .text(
                "schema 尚未编译通过，无法解析",
                "The schema did not compile; decoding is unavailable",
            )
            .to_owned();

        let mut budget = ResourceBudget::configured();
        if let Ok(schema) = pbs::compile_with_budget(&proto, "schema.proto", language, &mut budget)
        {
            match codec::decode_with_budget(
                &payload,
                codec::Encoding::parse(&encoding),
                language,
                &mut budget,
            ) {
                Err(err) => error = err,
                Ok(bytes) => {
                    match pbs::decode_with_budget(&schema, &message, &bytes, language, &mut budget)
                    {
                        Ok(decoded) => {
                            phase = Phase::Done;
                            meta = vec![
                                (
                                    language.text("消息", "Message").to_owned(),
                                    decoded.message.clone(),
                                ),
                                (
                                    language.text("输入字节", "Input bytes").to_owned(),
                                    bytes.len().to_string(),
                                ),
                                (
                                    language.text("字段数", "Fields").to_owned(),
                                    decoded.rows.len().to_string(),
                                ),
                                (
                                    language.text("未知字段", "Unknown fields").to_owned(),
                                    unknown_text(&decoded.unknown, language),
                                ),
                            ];
                            rows = decoded.rows;
                            json = decoded.json;
                            limit = decoded.limit;
                            unknown = decoded.unknown;
                        }
                        Err(err) => error = err,
                    }
                }
            }
        } else {
            schema_unavailable = true;
        }
    }

    Ok(view! {
        match phase {
            Phase::Idle => <div class="empty">(language.text("尚未提交载荷", "No payload submitted"))</div>,

            Phase::Failed => {
                if schema_unavailable {
                    passive_actionable_error(detail: error, language: language)
                } else {
                    actionable_error(detail: error, language: language)
                }
            },

            Phase::Done => {
                <div class="result-state result-state-ok" role="status">
                    (if limit.is_some() {
                        language.text("反序列化完成，结果已部分展示", "Deserialization complete; result is partially shown")
                    } else {
                        language.text("反序列化完成", "Deserialization complete")
                    })
                </div>
                metrics(items: meta)
                if let Some(limit) = limit {
                    <div class="banner banner-info">(limit.message(language))</div>
                }
                if !unknown.is_empty() {
                    unknown_fields_notice(unknown: unknown, language: language)
                }
                schema_table(rows: rows, language: language)
                <div class="sect">
                    <div class="output-head">
                        <p class="sect-label">"JSON"</p>
                        copy_button(
                            target: "schema-decode-json",
                            chinese_label: "复制",
                            english_label: "Copy",
                            language: language,
                        )
                    </div>
                    <pre id="schema-decode-json" class="json">(json)</pre>
                </div>
            },
        }
    })
}

#[shard]
async fn encode_result(
    language: String,
    proto: String,
    message: String,
    json: String,
) -> Result<impl View> {
    let language = Language::from_code(&language);
    let mut phase = Phase::Idle;
    let mut error = String::new();
    let mut rows: Vec<pbs::Row> = Vec::new();
    let mut hex = String::new();
    let mut base64 = String::new();
    let mut meta: Vec<(String, String)> = Vec::new();
    let mut limit: Option<LimitReport> = None;
    let mut schema_unavailable = false;

    if !json.trim().is_empty() {
        phase = Phase::Failed;
        error = language
            .text(
                "schema 尚未编译通过，无法构造消息",
                "The schema did not compile; message construction is unavailable",
            )
            .to_owned();

        let mut budget = ResourceBudget::configured();
        if let Ok(schema) = pbs::compile_with_budget(&proto, "schema.proto", language, &mut budget)
        {
            match pbs::encode_with_budget(&schema, &message, &json, language, &mut budget) {
                Ok(encoded) => {
                    phase = Phase::Done;
                    meta = vec![
                        (
                            language.text("消息", "Message").to_owned(),
                            encoded.message.clone(),
                        ),
                        (
                            language.text("输出字节", "Output bytes").to_owned(),
                            encoded.bytes.to_string(),
                        ),
                        (
                            language.text("字段数", "Fields").to_owned(),
                            encoded.rows.len().to_string(),
                        ),
                    ];
                    hex = encoded.hex;
                    base64 = encoded.base64;
                    rows = encoded.rows;
                    limit = encoded.limit;
                }
                Err(err) => error = err,
            }
        } else {
            schema_unavailable = true;
        }
    }

    Ok(view! {
        match phase {
            Phase::Idle => <div class="empty">(language.text("尚未提交 JSON", "No JSON submitted"))</div>,

            Phase::Failed => {
                if schema_unavailable {
                    passive_actionable_error(detail: error, language: language)
                } else {
                    actionable_error(detail: error, language: language)
                }
            },

            Phase::Done => {
                <div class="result-state result-state-ok" role="status">
                    (if limit.is_some() {
                        language.text("序列化完成，结果已部分展示", "Serialization complete; result is partially shown")
                    } else {
                        language.text("序列化完成", "Serialization complete")
                    })
                </div>
                metrics(items: meta)
                if let Some(limit) = limit {
                    <div class="banner banner-info">(limit.message(language))</div>
                }
                <div class="sect">
                    <div class="output-head">
                        <p class="sect-label">"hex"</p>
                        copy_button(
                            target: "schema-encode-hex",
                            chinese_label: "复制",
                            english_label: "Copy",
                            language: language,
                        )
                    </div>
                    <pre id="schema-encode-hex" class="dump">(hex)</pre>
                </div>
                <div class="sect">
                    <div class="output-head">
                        <p class="sect-label">"base64"</p>
                        copy_button(
                            target: "schema-encode-base64",
                            chinese_label: "复制",
                            english_label: "Copy",
                            language: language,
                        )
                    </div>
                    <pre id="schema-encode-base64" class="dump">(base64)</pre>
                </div>
                <div class="sect">
                    <p class="sect-label">(language.text("字段结构", "Field structure"))</p>
                    schema_table(rows: rows, language: language)
                </div>
            },
        }
    })
}

fn unknown_text(unknown: &[u32], language: Language) -> String {
    if unknown.is_empty() {
        language.text("无", "None").to_owned()
    } else {
        unknown
            .iter()
            .map(|n| format!("#{n}"))
            .collect::<Vec<_>>()
            .join(" ")
    }
}
