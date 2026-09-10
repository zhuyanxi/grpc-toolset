//! Schema 编解码页：粘贴 .proto 源码，双向转换字节与 JSON。

use topcoat::{
    Result,
    context::Cx,
    router::page,
    runtime::{Event, shard, signal},
    view::{View, view},
};

use crate::{
    components::{banner, metrics, schema_table},
    pb::{codec, schema as pbs},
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
async fn schema_page() -> Result<impl View> {
    Ok(view! {
        <div class="page-head">
            <h1 class="page-title">"有 Schema 的序列化与反序列化"</h1>
            <p class="page-sub">
                "粘贴 .proto 源码，工具在内存中编译（无需 protoc），再用反射完成双向转换："
                "字节 → 结构化字段 → JSON，以及 JSON → 字节。字段名、枚举名、嵌套消息、repeated 与 map 都按 schema 还原。"
            </p>
        </div>

        workbench()
    })
}

#[shard]
async fn workbench(cx: &Cx) -> Result<impl View> {
    let proto = signal(cx, || SAMPLE_PROTO.to_owned());
    let message = signal(cx, || SAMPLE_MESSAGE.to_owned());

    let payload = signal(cx, || SAMPLE_PAYLOAD.to_owned());
    let payload_committed = signal(cx, || SAMPLE_PAYLOAD.to_owned());
    let encoding = signal(cx, || "auto".to_owned());

    let json = signal(cx, || SAMPLE_JSON.to_owned());
    let json_committed = signal(cx, || SAMPLE_JSON.to_owned());

    let proto_text = proto.get();
    let message_name = message.get();
    let payload_text = payload_committed.get();
    let enc = encoding.get();
    let json_text = json_committed.get();

    // --- 编译 schema -------------------------------------------------------
    let mut schema_error = String::new();
    let mut messages: Vec<String> = Vec::new();
    let mut compiled: Option<pbs::Schema> = None;

    match pbs::compile(&proto_text, "schema.proto") {
        Ok(parsed) => {
            messages = parsed.messages().to_vec();
            compiled = Some(parsed);
        }
        Err(err) => schema_error = err,
    }

    // --- 反序列化 ----------------------------------------------------------
    let mut decode_phase = Phase::Idle;
    let mut decode_error = String::new();
    let mut decode_rows: Vec<pbs::Row> = Vec::new();
    let mut decode_json = String::new();
    let mut decode_meta: Vec<(String, String)> = Vec::new();

    if !schema_error.is_empty() {
        decode_phase = Phase::Failed;
        decode_error = "schema 尚未编译通过，无法解析".to_owned();
    } else if !payload_text.trim().is_empty() {
        match codec::decode(&payload_text, codec::Encoding::parse(&enc)) {
            Err(err) => {
                decode_phase = Phase::Failed;
                decode_error = err;
            }
            Ok(bytes) => {
                match pbs::decode(
                    compiled.as_ref().expect("schema 已编译通过"),
                    &message_name,
                    &bytes,
                ) {
                    Ok(decoded) => {
                        decode_phase = Phase::Done;
                        decode_meta = vec![
                            ("消息".to_owned(), decoded.message.clone()),
                            ("输入字节".to_owned(), bytes.len().to_string()),
                            ("字段数".to_owned(), decoded.rows.len().to_string()),
                            (
                                "未知字段".to_owned(),
                                if decoded.unknown.is_empty() {
                                    "无".to_owned()
                                } else {
                                    decoded
                                        .unknown
                                        .iter()
                                        .map(|n| format!("#{n}"))
                                        .collect::<Vec<_>>()
                                        .join(" ")
                                },
                            ),
                        ];
                        decode_rows = decoded.rows;
                        decode_json = decoded.json;
                    }
                    Err(err) => {
                        decode_phase = Phase::Failed;
                        decode_error = err;
                    }
                }
            }
        }
    }

    // --- 序列化 ------------------------------------------------------------
    let mut encode_phase = Phase::Idle;
    let mut encode_error = String::new();
    let mut encode_rows: Vec<pbs::Row> = Vec::new();
    let mut encode_hex = String::new();
    let mut encode_b64 = String::new();
    let mut encode_meta: Vec<(String, String)> = Vec::new();

    if !schema_error.is_empty() {
        encode_phase = Phase::Failed;
        encode_error = "schema 尚未编译通过，无法构造消息".to_owned();
    } else if !json_text.trim().is_empty() {
        match pbs::encode(
            compiled.as_ref().expect("schema 已编译通过"),
            &message_name,
            &json_text,
        ) {
            Ok(encoded) => {
                encode_phase = Phase::Done;
                encode_meta = vec![
                    ("消息".to_owned(), encoded.message.clone()),
                    ("输出字节".to_owned(), encoded.bytes.to_string()),
                    ("字段数".to_owned(), encoded.rows.len().to_string()),
                ];
                encode_hex = encoded.hex;
                encode_b64 = encoded.base64;
                encode_rows = encoded.rows;
            }
            Err(err) => {
                encode_phase = Phase::Failed;
                encode_error = err;
            }
        }
    }

    Ok(view! {
        <div class="stack">
            <section class="panel">
                <div class="panel-head">
                    <h2 class="panel-title">"Schema 定义"</h2>
                    <span class="panel-tag">"proto"</span>
                    <div class="panel-actions">
                        <button class="btn btn-sm" @click=$(|_e| proto.set(SAMPLE_PROTO.to_owned()))>"重置为示例"</button>
                        <button class="btn btn-sm" @click=$(|_e| proto.set("".to_owned()))>"清空"</button>
                    </div>
                </div>
                <div class="panel-body">
                    <div class="field">
                        <label class="label" for="schema-src">".proto 源码（改动即时编译）"</label>
                        <textarea
                            id="schema-src"
                            class="textarea proto"
                            spellcheck="false"
                            :value=$(proto.get())
                            @input=$(|e: Event| proto.set(e.target.value))
                        ></textarea>
                    </div>

                    if !schema_error.is_empty() {
                        <div class="banner banner-err">
                            <div class="banner-title">"schema 编译失败"</div>
                            <div>(schema_error.clone())</div>
                        </div>
                    }

                    if schema_error.is_empty() {
                        <div class="field">
                            <span class="sect-label">"已定义的消息（点击填入目标消息名）"</span>
                            <div class="msgpick">
                                for name in messages {
                                    <button @click=$(|_e| message.set(name.to_owned()))>(name)</button>
                                }
                            </div>
                        </div>
                    }
                </div>
            </section>

            <div class="grid-even">
                <section class="panel">
                    <div class="panel-head">
                        <h2 class="panel-title">"反序列化：字节 → 结构"</h2>
                        <span class="panel-tag">"decode"</span>
                    </div>
                    <div class="panel-body">
                        <div class="row-2">
                            <div class="field">
                                <label class="label" for="schema-msg">"目标消息名"</label>
                                <input
                                    id="schema-msg"
                                    class="input"
                                    spellcheck="false"
                                    :value=$(message.get())
                                    @input=$(|e: Event| message.set(e.target.value))
                                >
                            </div>
                            <div class="field">
                                <label class="label" for="schema-enc">"输入编码"</label>
                                <select
                                    id="schema-enc"
                                    class="select"
                                    :value=$(encoding.get())
                                    @change=$(|e: Event| encoding.set(e.target.value))
                                >
                                    <option value="auto">"自动识别"</option>
                                    <option value="hex">"hex"</option>
                                    <option value="base64">"base64"</option>
                                </select>
                            </div>
                        </div>

                        <div class="field">
                            <label class="label" for="schema-payload">"消息载荷"</label>
                            <textarea
                                id="schema-payload"
                                class="textarea"
                                spellcheck="false"
                                :value=$(payload.get())
                                @input=$(|e: Event| payload.set(e.target.value))
                            ></textarea>
                        </div>

                        <button
                            class="btn btn-primary"
                            @click=$(|_e| payload_committed.set(payload.get()))
                        >
                            "反序列化"
                        </button>

                        <div class="sect">
                            match decode_phase {
                                Phase::Idle => <div class="empty">"尚未提交载荷"</div>,

                                Phase::Failed => banner(
                                    tone: "err",
                                    title: "反序列化失败",
                                    body: decode_error,
                                ),

                                Phase::Done => {
                                    metrics(items: decode_meta)
                                    schema_table(rows: decode_rows)
                                    <div class="sect">
                                        <p class="sect-label">"JSON"</p>
                                        <pre class="json">(decode_json)</pre>
                                    </div>
                                },
                            }
                        </div>
                    </div>
                </section>

                <section class="panel">
                    <div class="panel-head">
                        <h2 class="panel-title">"序列化：JSON → 字节"</h2>
                        <span class="panel-tag">"encode"</span>
                    </div>
                    <div class="panel-body">
                        <div class="field">
                            <label class="label" for="schema-json">"消息 JSON（规范 JSON 映射，int64 也可写字符串）"</label>
                            <textarea
                                id="schema-json"
                                class="textarea tall"
                                spellcheck="false"
                                :value=$(json.get())
                                @input=$(|e: Event| json.set(e.target.value))
                            ></textarea>
                        </div>

                        <button
                            class="btn btn-primary"
                            @click=$(|_e| json_committed.set(json.get()))
                        >
                            "序列化"
                        </button>

                        <div class="sect">
                            match encode_phase {
                                Phase::Idle => <div class="empty">"尚未提交 JSON"</div>,

                                Phase::Failed => banner(
                                    tone: "err",
                                    title: "序列化失败",
                                    body: encode_error,
                                ),

                                Phase::Done => {
                                    metrics(items: encode_meta)
                                    <div class="sect">
                                        <p class="sect-label">"hex"</p>
                                        <pre class="dump">(encode_hex)</pre>
                                    </div>
                                    <div class="sect">
                                        <p class="sect-label">"base64"</p>
                                        <pre class="dump">(encode_b64)</pre>
                                    </div>
                                    <div class="sect">
                                        <p class="sect-label">"字段结构"</p>
                                        schema_table(rows: encode_rows)
                                    </div>
                                },
                            }
                        </div>
                    </div>
                </section>
            </div>
        </div>
    })
}
