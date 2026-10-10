//! Schema 编解码页：在临时的多文件 .proto 工作区中双向转换字节与 JSON。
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
        actionable_error, copy_button, data_notice, download_button, export_notice, metrics,
        passive_actionable_error, schema_table, unknown_fields_notice,
    },
    i18n::{Language, language_from_request},
    pb::{
        codec,
        limits::{LimitReport, ResourceBudget},
        schema as pbs, schema_diff,
    },
    rpc,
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

service Greeter {
    rpc SayHello(HelloRequest) returns (HelloReply);
    rpc WatchHello(HelloRequest) returns (stream HelloReply);
}
"#;

const SAMPLE_MESSAGE: &str = "helloworld.HelloReply";
const SAMPLE_PAYLOAD: &str = "0a 02 68 69 10 80 e2 cf aa 06";
const SAMPLE_FILE_NAME: &str = "schema.proto";
const DESCRIPTOR_SET_ENTRY: &str = "__grpc_toolset_descriptor_set__.binpb";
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
const SAMPLE_RPC_JSON: &str = r#"{
    "name": "Ada",
    "count": 1,
    "tags": ["synthetic-test"],
    "status": "STATUS_OK",
    "meta": { "region": "test", "score": 1 }
}"#;

struct RpcMethodOption {
    full_name: String,
    request_message: String,
    response_message: String,
}

fn schema_sources(files: [(String, String); 4]) -> Vec<pbs::SchemaSource> {
    files
        .into_iter()
        .filter(|(name, source)| !name.is_empty() || !source.is_empty())
        .map(|(name, source)| pbs::SchemaSource::new(name, source))
        .collect()
}

fn compile_schema_workspace(
    entry_file: &str,
    entry_source: &str,
    imports: [(String, String); 3],
    language: Language,
    budget: &mut ResourceBudget,
) -> Result<pbs::Schema, String> {
    if entry_file == DESCRIPTOR_SET_ENTRY {
        let bytes =
            codec::decode_with_budget(entry_source, codec::Encoding::Base64, language, budget)?;
        pbs::compile_descriptor_set_with_budget(&bytes, language, budget)
    } else {
        let sources = schema_sources([
            (entry_file.to_owned(), entry_source.to_owned()),
            imports[0].clone(),
            imports[1].clone(),
            imports[2].clone(),
        ]);
        pbs::compile_sources_with_budget(&sources, entry_file, language, budget)
    }
}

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
    let (rpc_targets, rpc_config_invalid) = match rpc::load_targets() {
        Ok(targets) => (targets, false),
        Err(_) => (Vec::new(), true),
    };
    let initial_rpc_target = rpc_targets
        .first()
        .map(|target| target.id.clone())
        .unwrap_or_default();
    let rpc_target = signal(cx, move || initial_rpc_target.clone());
    let rpc_method = signal(cx, || String::new());
    let rpc_request_json = signal(cx, || SAMPLE_RPC_JSON.to_owned());
    let rpc_bearer_token = signal(cx, || String::new());
    let rpc_call_id = signal(cx, || 0usize);
    let rpc_target_submitted = signal(cx, || String::new());
    let rpc_method_submitted = signal(cx, || String::new());
    let rpc_descriptor_submitted = signal(cx, || String::new());
    let rpc_json_submitted = signal(cx, || String::new());
    let rpc_token_submitted = signal(cx, || String::new());
    let schema_mode = signal(cx, || "proto".to_owned());
    let descriptor_set_base64 = signal(cx, || String::new());
    let entry_file = signal(cx, || SAMPLE_FILE_NAME.to_owned());
    let proto = signal(cx, || SAMPLE_PROTO.to_owned());
    let applied_entry_file = signal(cx, || SAMPLE_FILE_NAME.to_owned());
    let applied = signal(cx, || SAMPLE_PROTO.to_owned());
    let file_count = signal(cx, || 1usize);
    let import_2_name = signal(cx, || String::new());
    let import_2_source = signal(cx, || String::new());
    let import_3_name = signal(cx, || String::new());
    let import_3_source = signal(cx, || String::new());
    let import_4_name = signal(cx, || String::new());
    let import_4_source = signal(cx, || String::new());
    let applied_import_2_name = signal(cx, || String::new());
    let applied_import_2_source = signal(cx, || String::new());
    let applied_import_3_name = signal(cx, || String::new());
    let applied_import_3_source = signal(cx, || String::new());
    let applied_import_4_name = signal(cx, || String::new());
    let applied_import_4_source = signal(cx, || String::new());
    let message = signal(cx, || SAMPLE_MESSAGE.to_owned());

    let payload = signal(cx, || SAMPLE_PAYLOAD.to_owned());
    let payload_committed = signal(cx, || SAMPLE_PAYLOAD.to_owned());
    let encoding = signal(cx, || "auto".to_owned());

    let json = signal(cx, || SAMPLE_JSON.to_owned());
    let json_committed = signal(cx, || SAMPLE_JSON.to_owned());
    let compatibility_old = signal(cx, || String::new());
    let compatibility_new = signal(cx, || String::new());
    let compatibility_old_committed = signal(cx, || String::new());
    let compatibility_new_committed = signal(cx, || String::new());
    let descriptor_max_bytes = ResourceBudget::configured()
        .limits()
        .max_payload_bytes
        .to_string();

    // 服务端读取「已应用」的源码：点击「应用 Schema」时整页重渲染，
    // 从而刷新编译结果与消息列表。
    let applied_entry_file_text = applied_entry_file.get();
    let mut compile_budget = ResourceBudget::configured();
    let (schema_error, messages, rpc_methods, rpc_stream_methods, rpc_descriptor_set) =
        match compile_schema_workspace(
            &applied_entry_file_text,
            &applied.get(),
            [
                (applied_import_2_name.get(), applied_import_2_source.get()),
                (applied_import_3_name.get(), applied_import_3_source.get()),
                (applied_import_4_name.get(), applied_import_4_source.get()),
            ],
            language,
            &mut compile_budget,
        ) {
            Ok(parsed) => {
                let mut rpc_methods = Vec::new();
                let mut rpc_stream_methods = Vec::new();
                for service in parsed.services() {
                    let service_name = service.full_name().to_owned();
                    for method in service.methods() {
                        if method.is_client_streaming() {
                            continue;
                        }
                        let option = RpcMethodOption {
                            full_name: format!("{service_name}/{}", method.name()),
                            request_message: method.input().full_name().to_owned(),
                            response_message: method.output().full_name().to_owned(),
                        };
                        if method.is_server_streaming() {
                            rpc_stream_methods.push(option);
                        } else {
                            rpc_methods.push(option);
                        }
                    }
                }
                let rpc_descriptor_set = if rpc_targets.iter().any(|target| {
                    rpc_methods
                        .iter()
                        .any(|method| rpc::is_method_allowed(target, &method.full_name))
                        || rpc_stream_methods
                            .iter()
                            .any(|method| rpc::is_method_allowed(target, &method.full_name))
                }) {
                    codec::to_base64(&parsed.descriptor_set_bytes())
                } else {
                    String::new()
                };
                (
                    String::new(),
                    parsed.messages().to_vec(),
                    rpc_methods,
                    rpc_stream_methods,
                    rpc_descriptor_set,
                )
            }
            Err(err) => (
                format!(
                    "{}: {err}",
                    language.text("schema 编译失败", "Schema compilation failed")
                ),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                String::new(),
            ),
        };
    let has_allowed_rpc_method = rpc_targets.iter().any(|target| {
        rpc_methods
            .iter()
            .any(|method| rpc::is_method_allowed(target, &method.full_name))
    });
    let has_allowed_rpc_stream_method = rpc_targets.iter().any(|target| {
        rpc_stream_methods
            .iter()
            .any(|method| rpc::is_method_allowed(target, &method.full_name))
    });

    Ok(view! {
        <div class="page-head">
            <h1 class="page-title">(language.text("有 Schema 的序列化与反序列化", "Schema serialization and deserialization"))</h1>
            <p class="page-sub">
                (language.text(
                    "可添加最多 4 个 .proto 文件并解析工作区内的相对 import，也可导入二进制 FileDescriptorSet；两种模式都在内存中处理并支持 protobuf/JSON 双向转换。",
                    "Add up to 4 .proto files with workspace-local imports, or import a binary FileDescriptorSet. Both modes stay in memory and support protobuf/JSON conversion."
                ))
            </p>
        </div>

        <div class="stack">
            <section class="panel">
                <div class="panel-head">
                    <h2 class="panel-title">(language.text("Schema 工作区", "Schema workspace"))</h2>
                    <span class="panel-tag">(if schema_mode.get() == "descriptor-set" { "FileDescriptorSet" } else { "proto" })</span>
                    <div class="panel-actions">
                        <button class="btn btn-sm" @click=$(|_e| {
                            schema_mode.set("proto".to_owned());
                            descriptor_set_base64.set("".to_owned());
                            entry_file.set(SAMPLE_FILE_NAME.to_owned());
                            proto.set(SAMPLE_PROTO.to_owned());
                            file_count.set(1);
                            import_2_name.set("".to_owned());
                            import_2_source.set("".to_owned());
                            import_3_name.set("".to_owned());
                            import_3_source.set("".to_owned());
                            import_4_name.set("".to_owned());
                            import_4_source.set("".to_owned());
                        })>
                            (language.text("重置为示例", "Reset example"))
                        </button>
                        <button class="btn btn-sm" @click=$(|_e| {
                            if schema_mode.get() == "descriptor-set" {
                                descriptor_set_base64.set("".to_owned());
                            } else {
                                proto.set("".to_owned());
                                file_count.set(1);
                                import_2_name.set("".to_owned());
                                import_2_source.set("".to_owned());
                                import_3_name.set("".to_owned());
                                import_3_source.set("".to_owned());
                                import_4_name.set("".to_owned());
                                import_4_source.set("".to_owned());
                            }
                        })>
                            (language.text("清空", "Clear"))
                        </button>
                        if schema_mode.get() == "proto" && file_count.get() < 4 {
                            <button
                                id="schema-add-file"
                                class="btn btn-sm"
                                type="button"
                                @click=$(|_e| file_count.set(file_count.get() + 1))
                            >
                                (language.text("添加文件", "Add file"))
                            </button>
                        }
                        <button
                            id="schema-apply"
                            class="btn btn-sm btn-primary"
                            @click=$(|_e| {
                                if schema_mode.get() == "descriptor-set" {
                                    applied_entry_file.set(DESCRIPTOR_SET_ENTRY.to_owned());
                                    applied.set(descriptor_set_base64.get());
                                    applied_import_2_name.set("".to_owned());
                                    applied_import_2_source.set("".to_owned());
                                    applied_import_3_name.set("".to_owned());
                                    applied_import_3_source.set("".to_owned());
                                    applied_import_4_name.set("".to_owned());
                                    applied_import_4_source.set("".to_owned());
                                } else {
                                    applied_entry_file.set(entry_file.get());
                                    applied.set(proto.get());
                                    applied_import_2_name.set(import_2_name.get());
                                    applied_import_2_source.set(import_2_source.get());
                                    applied_import_3_name.set(import_3_name.get());
                                    applied_import_3_source.set(import_3_source.get());
                                    applied_import_4_name.set(import_4_name.get());
                                    applied_import_4_source.set(import_4_source.get());
                                }
                            })
                        >
                            (language.text("应用 Schema", "Apply schema"))
                        </button>
                    </div>
                </div>
                <div class="panel-body">
                    data_notice(language: language)
                    <div class="field">
                        <label class="label" for="schema-mode">(language.text("输入模式", "Input mode"))</label>
                        <select
                            id="schema-mode"
                            class="select"
                            :value=$(schema_mode.get())
                            @change=$(|e: Event| schema_mode.set(e.target.value))
                        >
                            <option value="proto">".proto workspace"</option>
                            <option value="descriptor-set">"FileDescriptorSet"</option>
                        </select>
                    </div>
                    if schema_mode.get() == "proto" {
                    <div class="field">
                        <label class="label" for="schema-entry-file">(language.text("入口文件名", "Entry file name"))</label>
                        <input
                            id="schema-entry-file"
                            class="input"
                            spellcheck="false"
                            aria-invalid=(if schema_error.is_empty() { "false" } else { "true" })
                            aria-describedby="schema-apply-result"
                            aria-errormessage="schema-apply-result"
                            data-submit-target="schema-apply"
                            :value=$(entry_file.get())
                            @input=$(|e: Event| entry_file.set(e.target.value))
                        >
                    </div>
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

                    if file_count.get() >= 2 {
                        <div class="sect schema-import-file">
                            <div class="output-head">
                                <p class="sect-label">(language.text("导入文件 2", "Import file 2"))</p>
                                if file_count.get() == 2 {
                                    <button id="schema-remove-file-2" class="btn btn-sm" type="button" @click=$(|_e| {
                                        import_2_name.set("".to_owned());
                                        import_2_source.set("".to_owned());
                                        file_count.set(1);
                                    })>
                                        (language.text("移除", "Remove"))
                                    </button>
                                }
                            </div>
                            <div class="field">
                                <label class="label" for="schema-file-2-name">(language.text("相对文件名", "Relative file name"))</label>
                                <input
                                    id="schema-file-2-name"
                                    class="input"
                                    spellcheck="false"
                                    aria-invalid=(if schema_error.is_empty() { "false" } else { "true" })
                                    aria-describedby="schema-apply-result"
                                    aria-errormessage="schema-apply-result"
                                    data-submit-target="schema-apply"
                                    :value=$(import_2_name.get())
                                    @input=$(|e: Event| import_2_name.set(e.target.value))
                                >
                            </div>
                            <div class="field">
                                <label class="label" for="schema-file-2-source">".proto"</label>
                                <textarea
                                    id="schema-file-2-source"
                                    class="textarea proto"
                                    spellcheck="false"
                                    aria-invalid=(if schema_error.is_empty() { "false" } else { "true" })
                                    aria-describedby="schema-apply-result"
                                    aria-errormessage="schema-apply-result"
                                    data-submit-target="schema-apply"
                                    :value=$(import_2_source.get())
                                    @input=$(|e: Event| import_2_source.set(e.target.value))
                                ></textarea>
                            </div>
                        </div>
                    }

                    if file_count.get() >= 3 {
                        <div class="sect schema-import-file">
                            <div class="output-head">
                                <p class="sect-label">(language.text("导入文件 3", "Import file 3"))</p>
                                if file_count.get() == 3 {
                                    <button id="schema-remove-file-3" class="btn btn-sm" type="button" @click=$(|_e| {
                                        import_3_name.set("".to_owned());
                                        import_3_source.set("".to_owned());
                                        file_count.set(2);
                                    })>
                                        (language.text("移除", "Remove"))
                                    </button>
                                }
                            </div>
                            <div class="field">
                                <label class="label" for="schema-file-3-name">(language.text("相对文件名", "Relative file name"))</label>
                                <input
                                    id="schema-file-3-name"
                                    class="input"
                                    spellcheck="false"
                                    aria-invalid=(if schema_error.is_empty() { "false" } else { "true" })
                                    aria-describedby="schema-apply-result"
                                    aria-errormessage="schema-apply-result"
                                    data-submit-target="schema-apply"
                                    :value=$(import_3_name.get())
                                    @input=$(|e: Event| import_3_name.set(e.target.value))
                                >
                            </div>
                            <div class="field">
                                <label class="label" for="schema-file-3-source">".proto"</label>
                                <textarea
                                    id="schema-file-3-source"
                                    class="textarea proto"
                                    spellcheck="false"
                                    aria-invalid=(if schema_error.is_empty() { "false" } else { "true" })
                                    aria-describedby="schema-apply-result"
                                    aria-errormessage="schema-apply-result"
                                    data-submit-target="schema-apply"
                                    :value=$(import_3_source.get())
                                    @input=$(|e: Event| import_3_source.set(e.target.value))
                                ></textarea>
                            </div>
                        </div>
                    }

                    if file_count.get() >= 4 {
                        <div class="sect schema-import-file">
                            <div class="output-head">
                                <p class="sect-label">(language.text("导入文件 4", "Import file 4"))</p>
                                <button id="schema-remove-file-4" class="btn btn-sm" type="button" @click=$(|_e| {
                                    import_4_name.set("".to_owned());
                                    import_4_source.set("".to_owned());
                                    file_count.set(3);
                                })>
                                    (language.text("移除", "Remove"))
                                </button>
                            </div>
                            <div class="field">
                                <label class="label" for="schema-file-4-name">(language.text("相对文件名", "Relative file name"))</label>
                                <input
                                    id="schema-file-4-name"
                                    class="input"
                                    spellcheck="false"
                                    aria-invalid=(if schema_error.is_empty() { "false" } else { "true" })
                                    aria-describedby="schema-apply-result"
                                    aria-errormessage="schema-apply-result"
                                    data-submit-target="schema-apply"
                                    :value=$(import_4_name.get())
                                    @input=$(|e: Event| import_4_name.set(e.target.value))
                                >
                            </div>
                            <div class="field">
                                <label class="label" for="schema-file-4-source">".proto"</label>
                                <textarea
                                    id="schema-file-4-source"
                                    class="textarea proto"
                                    spellcheck="false"
                                    aria-invalid=(if schema_error.is_empty() { "false" } else { "true" })
                                    aria-describedby="schema-apply-result"
                                    aria-errormessage="schema-apply-result"
                                    data-submit-target="schema-apply"
                                    :value=$(import_4_source.get())
                                    @input=$(|e: Event| import_4_source.set(e.target.value))
                                ></textarea>
                            </div>
                        </div>
                    }
                    <p class="hint">(language.text(
                        "最多 4 个文件；只接受规范相对 .proto 路径，import 仅查找工作区文件和 google/protobuf 标准库。",
                        "Up to 4 files. Only normalized relative .proto paths are accepted; imports resolve only within this workspace or google/protobuf."
                    ))</p>
                    } else {
                        <div class="field">
                            <label class="label" for="schema-descriptor-file">(language.text("二进制描述符文件", "Binary descriptor file"))</label>
                            <input
                                id="schema-descriptor-file"
                                class="input"
                                type="file"
                                accept=".binpb,.pb,application/octet-stream"
                                data-descriptor-set-file="true"
                                data-descriptor-target="schema-descriptor-base64"
                                data-descriptor-status="schema-descriptor-file-status"
                                data-descriptor-max-bytes=(descriptor_max_bytes)
                                data-descriptor-too-large=(language.text("文件超过当前 payload 字节上限。", "File exceeds the current payload byte limit."))
                                data-descriptor-ready=(language.text("文件已在本地读取；点击「应用 Schema」后才会提交。", "File read locally; it is submitted only after you click Apply schema."))
                                data-descriptor-failure=(language.text("文件读取失败，请重试或粘贴 Base64。", "Could not read the file; retry or paste Base64."))
                            >
                            <span id="schema-descriptor-file-status" class="hint" role="status" aria-live="polite"></span>
                        </div>
                        <div class="field">
                            <label class="label" for="schema-descriptor-base64">"FileDescriptorSet Base64"</label>
                            <textarea
                                id="schema-descriptor-base64"
                                class="textarea proto"
                                spellcheck="false"
                                aria-invalid=(if schema_error.is_empty() { "false" } else { "true" })
                                aria-describedby="schema-descriptor-hint schema-apply-result"
                                aria-errormessage="schema-apply-result"
                                data-submit-target="schema-apply"
                                :value=$(descriptor_set_base64.get())
                                @input=$(|e: Event| descriptor_set_base64.set(e.target.value))
                            ></textarea>
                            <span id="schema-descriptor-hint" class="hint">(language.text(
                                "粘贴 protoc --descriptor_set_out 或 Buf 生成的二进制 FileDescriptorSet 的 Base64。提交时仍会发送到服务端处理。",
                                "Paste Base64 for a binary FileDescriptorSet generated by protoc --descriptor_set_out or Buf. It is sent to the server only when submitted."
                            ))</span>
                        </div>
                    }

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
                                payload_committed.set(payload.get());
                            })
                        >
                            (language.text("反序列化", "Deserialize"))
                        </button>
                        <div id="schema-decode-result" class="sect result-region" aria-live="polite" aria-atomic="true">
                            decode_result(
                                language: $(language_code.get()),
                                entry_file: $(applied_entry_file.get()),
                                entry_source: $(applied.get()),
                                import_2_name: $(applied_import_2_name.get()),
                                import_2_source: $(applied_import_2_source.get()),
                                import_3_name: $(applied_import_3_name.get()),
                                import_3_source: $(applied_import_3_source.get()),
                                import_4_name: $(applied_import_4_name.get()),
                                import_4_source: $(applied_import_4_source.get()),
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
                                json_committed.set(json.get());
                            })
                        >
                            (language.text("序列化", "Serialize"))
                        </button>
                        <div id="schema-encode-result" class="sect result-region" aria-live="polite" aria-atomic="true">
                            encode_result(
                                language: $(language_code.get()),
                                entry_file: $(applied_entry_file.get()),
                                entry_source: $(applied.get()),
                                import_2_name: $(applied_import_2_name.get()),
                                import_2_source: $(applied_import_2_source.get()),
                                import_3_name: $(applied_import_3_name.get()),
                                import_3_source: $(applied_import_3_source.get()),
                                import_4_name: $(applied_import_4_name.get()),
                                import_4_source: $(applied_import_4_source.get()),
                                message: $(message.get()),
                                json: $(json_committed.get()),
                            )
                        </div>
                    </div>
                </section>
            </div>

            <section id="schema-rpc-call" class="panel">
                <div class="panel-head">
                    <h2 class="panel-title">(language.text("调用受控测试服务", "Call an allowlisted test service"))</h2>
                    <span class="panel-tag">"unary RPC"</span>
                </div>
                <div class="panel-body">
                    <aside id="schema-rpc-data-notice" class="data-notice" role="note">
                        <div class="data-notice-title">(language.text("真实出站调用", "Real outbound call"))</div>
                        <p>
                            (language.text(
                                "点击发送后，已应用的 Schema、请求 JSON 和可选 Bearer token 会提交到本站，再由本站通过 TLS 转发到部署方预先允许的测试服务。仅使用合成数据；请求、响应和凭据不会写入 URL、历史、缓存或应用日志。",
                                "When you click Send, the applied schema, request JSON, and optional Bearer token are submitted to this server, which relays one TLS call to a deployment-allowlisted test service. Use synthetic data only; requests, responses, and credentials are not written to URLs, history, cache, or application logs."
                            ))
                        </p>
                    </aside>

                    if rpc_config_invalid {
                        <div class="banner banner-err" role="alert">
                            (language.text(
                                "部署方 RPC allowlist 配置无效，出站调用已禁用。",
                                "The deployment RPC allowlist is invalid; outbound calls are disabled."
                            ))
                        </div>
                    } else if rpc_targets.is_empty() {
                        <div class="banner banner-info" role="status">
                            (language.text(
                                "此部署未配置 RPC 测试目标，真实调用默认关闭。",
                                "No RPC test targets are configured; real calls are disabled by default."
                            ))
                        </div>
                    } else if !has_allowed_rpc_method {
                        <div class="banner banner-info" role="status">
                            (language.text(
                                "当前 Schema 没有被目标 allowlist 允许的一元方法。",
                                "The applied schema has no unary method allowed by a configured target."
                            ))
                        </div>
                    }

                    <div class="row-2">
                        <div class="field">
                            <label class="label" for="schema-rpc-target">(language.text("测试目标", "Test target"))</label>
                            <select
                                id="schema-rpc-target"
                                class="select"
                                disabled=(rpc_config_invalid || rpc_targets.is_empty())
                                :value=$(rpc_target.get())
                                @change=$(|e: Event| {
                                    rpc_target.set(e.target.value);
                                    rpc_method.set("".to_owned());
                                })
                            >
                                <option value="">(language.text("选择部署方目标", "Select a deployment target"))</option>
                                for target in rpc_targets.iter() {
                                    <option value=(target.id.clone())>(target.label.clone())</option>
                                }
                            </select>
                        </div>
                        <div class="field">
                            <label class="label" for="schema-rpc-method">(language.text("一元方法", "Unary method"))</label>
                            <select
                                id="schema-rpc-method"
                                class="select"
                                disabled=(rpc_config_invalid || rpc_targets.is_empty() || !has_allowed_rpc_method)
                                :value=$(rpc_method.get())
                                @change=$(|e: Event| rpc_method.set(e.target.value))
                            >
                                <option value="">(language.text("选择允许的方法", "Select an allowed method"))</option>
                                for method in rpc_methods.iter() {
                                    if rpc_targets.iter().any(|target| {
                                        target.id == rpc_target.get()
                                            && rpc::is_method_allowed(target, &method.full_name)
                                    }) {
                                        <option value=(method.full_name.clone())>
                                            (format!("{} ({} -> {})", method.full_name, method.request_message, method.response_message))
                                        </option>
                                    }
                                }
                            </select>
                        </div>
                    </div>

                    <div class="field">
                        <label class="label" for="schema-rpc-json">(language.text("请求 JSON", "Request JSON"))</label>
                        <textarea
                            id="schema-rpc-json"
                            class="textarea tall"
                            spellcheck="false"
                            aria-describedby="schema-rpc-hint schema-rpc-result"
                            data-submit-target="schema-rpc-send"
                            :value=$(rpc_request_json.get())
                            @input=$(|e: Event| rpc_request_json.set(e.target.value))
                        ></textarea>
                    </div>
                    <div class="field">
                        <label class="label" for="schema-rpc-token">(language.text("Bearer token（可选）", "Bearer token (optional)"))</label>
                        <input
                            id="schema-rpc-token"
                            class="input"
                            type="password"
                            autocomplete="off"
                            spellcheck="false"
                            aria-describedby="schema-rpc-hint"
                            data-submit-target="schema-rpc-send"
                            :value=$(rpc_bearer_token.get())
                            @input=$(|e: Event| rpc_bearer_token.set(e.target.value))
                        >
                    </div>
                    <p id="schema-rpc-hint" class="hint">
                        (language.text(
                            "只显示目标 allowlist 与当前 Schema 的交集。连接目标不可编辑；token 仅作为 TLS 请求的 authorization metadata 发送，提交后输入框清空。",
                            "Only methods allowed by both the target and applied schema are listed. The endpoint is not editable; a token is sent only as TLS authorization metadata, and the password field clears on submit."
                        ))
                    </p>
                    <div class="panel-actions">
                        <button
                            id="schema-rpc-send"
                            class="btn btn-primary"
                            type="button"
                            aria-controls="schema-rpc-result"
                            disabled=(rpc_config_invalid || rpc_targets.is_empty() || !has_allowed_rpc_method || rpc_method.get().is_empty())
                            @click=$(|_e| {
                                rpc_target_submitted.set(rpc_target.get());
                                rpc_method_submitted.set(rpc_method.get());
                                rpc_descriptor_submitted.set(rpc_descriptor_set.to_owned());
                                rpc_json_submitted.set(rpc_request_json.get());
                                rpc_token_submitted.set(rpc_bearer_token.get());
                                rpc_bearer_token.set("".to_owned());
                                rpc_call_id.set(rpc_call_id.get() + 1);
                            })
                        >
                            (language.text("发送 unary RPC", "Send unary RPC"))
                        </button>
                        <button
                            id="schema-rpc-clear"
                            class="btn btn-sm"
                            type="button"
                            disabled=(rpc_call_id.get() == 0)
                            @click=$(|_e| {
                                rpc_call_id.set(0);
                                rpc_request_json.set("".to_owned());
                                rpc_bearer_token.set("".to_owned());
                                rpc_target_submitted.set("".to_owned());
                                rpc_method_submitted.set("".to_owned());
                                rpc_descriptor_submitted.set("".to_owned());
                                rpc_json_submitted.set("".to_owned());
                                rpc_token_submitted.set("".to_owned());
                            })
                        >
                            (language.text("清除已提交内容", "Clear submitted data"))
                        </button>
                    </div>
                    <div id="schema-rpc-result" class="result-region" aria-live="polite" aria-atomic="true">
                        rpc_call_result(
                            language: $(language_code.get()),
                            call_id: $(rpc_call_id.get()),
                            target_id: $(rpc_target_submitted.get()),
                            method_full_name: $(rpc_method_submitted.get()),
                            descriptor_set_base64: $(rpc_descriptor_submitted.get()),
                            json: $(rpc_json_submitted.get()),
                            bearer_token: $(rpc_token_submitted.get()),
                        )
                    </div>
                </div>
            </section>

            <section id="schema-rpc-stream" class="panel" data-language=(language.code())>
                <div class="panel-head">
                    <h2 class="panel-title">(language.text("检查服务端流", "Inspect server stream"))</h2>
                    <span class="panel-tag">"server streaming"</span>
                </div>
                <div class="panel-body">
                    <aside class="data-notice" role="note">
                        <div class="data-notice-title">(language.text("逐条转发到受控测试服务", "Stream to an allowlisted test service"))</div>
                        <p>
                            (language.text(
                                "点击开始后，已应用的 Schema、单个请求 JSON 和可选 Bearer token 会提交到本站，并由本站通过 TLS 转发到所选测试目标。只用合成数据；取消、离开页面或达到预算会关闭上游流。",
                                "When you click Start, the applied schema, one request JSON, and optional Bearer token are submitted to this server and relayed over TLS to the selected test target. Use synthetic data only; cancel, page navigation, or a budget limit closes the upstream stream."
                            ))
                        </p>
                    </aside>
                    if rpc_config_invalid {
                        <div class="banner banner-err" role="alert">
                            (language.text(
                                "部署方 RPC allowlist 配置无效，流式调用已禁用。",
                                "The deployment RPC allowlist is invalid; streaming calls are disabled."
                            ))
                        </div>
                    } else if rpc_targets.is_empty() {
                        <div class="banner banner-info" role="status">
                            (language.text(
                                "此部署未配置 RPC 测试目标，真实流式调用默认关闭。",
                                "No RPC test targets are configured; real streaming calls are disabled by default."
                            ))
                        </div>
                    } else if !has_allowed_rpc_stream_method {
                        <div class="banner banner-info" role="status">
                            (language.text(
                                "当前 Schema 没有被目标 allowlist 允许的服务端流式方法。",
                                "The applied schema has no server-streaming method allowed by a configured target."
                            ))
                        </div>
                    }

                    <input
                        id="schema-rpc-stream-descriptor"
                        type="hidden"
                        value=(rpc_descriptor_set)
                        aria-hidden="true"
                    >
                    <div class="row-2">
                        <div class="field">
                            <label class="label" for="schema-rpc-stream-target">(language.text("测试目标", "Test target"))</label>
                            <select
                                id="schema-rpc-stream-target"
                                class="select"
                                disabled=(rpc_config_invalid || rpc_targets.is_empty() || !has_allowed_rpc_stream_method)
                            >
                                <option value="">(language.text("选择部署方目标", "Select a deployment target"))</option>
                                for target in rpc_targets.iter() {
                                    <option
                                        value=(target.id.clone())
                                        selected=(rpc_targets.first().is_some_and(|first| first.id == target.id))
                                    >(target.label.clone())</option>
                                }
                            </select>
                        </div>
                        <div class="field">
                            <label class="label" for="schema-rpc-stream-method">(language.text("服务端流式方法", "Server-streaming method"))</label>
                            <select
                                id="schema-rpc-stream-method"
                                class="select"
                                disabled=(rpc_config_invalid || rpc_targets.is_empty() || !has_allowed_rpc_stream_method)
                            >
                                <option value="">(language.text("选择允许的方法", "Select an allowed method"))</option>
                                for target in rpc_targets.iter() {
                                    for method in rpc_stream_methods.iter() {
                                        if rpc::is_method_allowed(target, &method.full_name) {
                                            <option
                                                value=(format!("{}|{}", target.id, method.full_name))
                                                data-target-id=(target.id.clone())
                                                data-method-name=(method.full_name.clone())
                                            >(format!("{} ({} -> {})", method.full_name, method.request_message, method.response_message))</option>
                                        }
                                    }
                                }
                            </select>
                        </div>
                    </div>
                    <div class="field">
                        <label class="label" for="schema-rpc-stream-json">(language.text("单个请求 JSON", "Single request JSON"))</label>
                        <textarea
                            id="schema-rpc-stream-json"
                            class="textarea"
                            spellcheck="false"
                            aria-describedby="schema-rpc-stream-hint"
                        >(SAMPLE_RPC_JSON)</textarea>
                    </div>
                    <div class="field">
                        <label class="label" for="schema-rpc-stream-token">(language.text("Bearer token（可选）", "Bearer token (optional)"))</label>
                        <input
                            id="schema-rpc-stream-token"
                            class="input"
                            type="password"
                            autocomplete="off"
                            spellcheck="false"
                            aria-describedby="schema-rpc-stream-hint"
                        >
                    </div>
                    <p id="schema-rpc-stream-hint" class="hint">
                        (language.text(
                            "仅支持一请求、多响应。token 仅在本次 TLS authorization metadata 中发送，开始后输入框清空；响应逐条显示，最终只展示状态和 trailer 数量，不显示 trailer 值。",
                            "One request and many responses only. The token is sent only as TLS authorization metadata for this call and the field clears on Start. Responses appear one by one; the final status and trailer count are shown, not trailer values."
                        ))
                    </p>
                    <div class="panel-actions">
                        <button
                            id="schema-rpc-stream-start"
                            class="btn btn-primary"
                            type="button"
                            disabled=(rpc_config_invalid || rpc_targets.is_empty() || !has_allowed_rpc_stream_method)
                        >(language.text("开始流式调用", "Start stream"))</button>
                        <button
                            id="schema-rpc-stream-cancel"
                            class="btn btn-sm"
                            type="button"
                            disabled=(true)
                        >(language.text("取消流", "Cancel stream"))</button>
                    </div>
                    <p id="schema-rpc-stream-status" class="rpc-stream-status hint" role="status" aria-live="polite">
                        (language.text("尚未开始流式调用。", "No stream has been started."))
                    </p>
                    <div id="schema-rpc-stream-events" class="rpc-stream-events" role="log" aria-live="polite" aria-relevant="additions text"></div>
                </div>
            </section>

            <section id="schema-compatibility" class="panel">
                <div class="panel-head">
                    <h2 class="panel-title">(language.text("比较 Schema 版本", "Compare schema versions"))</h2>
                    <span class="panel-tag">"compatibility"</span>
                </div>
                <div class="panel-body">
                    data_notice(language: language)
                    <div class="grid-even">
                        <div class="field">
                            <label class="label" for="schema-compat-old">(language.text("旧版 .proto", "Old .proto"))</label>
                            <textarea
                                id="schema-compat-old"
                                class="textarea proto"
                                spellcheck="false"
                                aria-describedby="schema-compat-hint schema-compat-result"
                                data-submit-target="schema-compat-submit"
                                :value=$(compatibility_old.get())
                                @input=$(|e: Event| compatibility_old.set(e.target.value))
                            ></textarea>
                        </div>
                        <div class="field">
                            <label class="label" for="schema-compat-new">(language.text("新版 .proto", "New .proto"))</label>
                            <textarea
                                id="schema-compat-new"
                                class="textarea proto"
                                spellcheck="false"
                                aria-describedby="schema-compat-hint schema-compat-result"
                                data-submit-target="schema-compat-submit"
                                :value=$(compatibility_new.get())
                                @input=$(|e: Event| compatibility_new.set(e.target.value))
                            ></textarea>
                        </div>
                    </div>
                    <p id="schema-compat-hint" class="hint">
                        (language.text(
                            "每侧提交一份可独立编译的 .proto；分析按消息全名、字段号和枚举数值匹配。结果是有限规则提示，不构成兼容保证。",
                            "Submit one independently compilable .proto per side. Analysis matches message names, field numbers, and enum numbers; findings are rule-based guidance, not a compatibility guarantee."
                        ))
                    </p>
                    <button
                        id="schema-compat-submit"
                        class="btn btn-primary"
                        aria-controls="schema-compat-result"
                        @click=$(|_e| {
                            compatibility_old_committed.set(compatibility_old.get());
                            compatibility_new_committed.set(compatibility_new.get());
                        })
                    >
                        (language.text("比较版本", "Compare versions"))
                    </button>
                    <div id="schema-compat-result" class="result-region" aria-live="polite" aria-atomic="true">
                        compatibility_result(
                            language: $(language_code.get()),
                            old_source: $(compatibility_old_committed.get()),
                            new_source: $(compatibility_new_committed.get()),
                        )
                    </div>
                </div>
            </section>
        </div>
    })
}

#[shard]
async fn rpc_call_result(
    language: String,
    call_id: usize,
    target_id: String,
    method_full_name: String,
    descriptor_set_base64: String,
    json: String,
    bearer_token: String,
) -> Result<impl View> {
    let language = Language::from_code(&language);
    let no_submission = call_id == 0;
    let mut output = None;
    let mut error_message = String::new();
    let mut remote_status_code = String::new();

    if !no_submission {
        let mut budget = ResourceBudget::configured();
        match compile_schema_workspace(
            DESCRIPTOR_SET_ENTRY,
            &descriptor_set_base64,
            [
                ("".to_owned(), "".to_owned()),
                ("".to_owned(), "".to_owned()),
                ("".to_owned(), "".to_owned()),
            ],
            language,
            &mut budget,
        ) {
            Err(_) => {
                error_message = language
                    .text(
                        "已提交的 Schema 无法编译；请重新应用 Schema。",
                        "The submitted schema could not be compiled; apply it again.",
                    )
                    .to_owned();
            }
            Ok(schema) => {
                match rpc::call_unary(&target_id, &method_full_name, &schema, &json, &bearer_token)
                    .await
                {
                    Ok(result) => output = Some(result),
                    Err(rpc::RpcCallError::RemoteStatus { code }) => {
                        remote_status_code = code;
                        error_message = language
                            .text(
                                "远端服务返回非成功 gRPC 状态；为避免回显数据，未显示远端错误文本。",
                                "The remote service returned a non-OK gRPC status. Its error text is omitted to avoid reflecting submitted data.",
                            )
                            .to_owned();
                    }
                    Err(error) => error_message = rpc_error_text(error, language),
                }
            }
        }
    }

    let has_output = output.is_some();
    let response_json = output
        .as_ref()
        .map(|result| result.response_json.clone())
        .unwrap_or_default();
    let success_summary = output
        .as_ref()
        .map(|result| {
            format!(
                "{} · gRPC {} · {} bytes sent · {} bytes received",
                language.text("调用成功", "RPC completed"),
                result.grpc_code,
                result.request_bytes,
                result.response_bytes
            )
        })
        .unwrap_or_default();

    Ok(view! {
        if no_submission {
            <p class="hint">(language.text("尚未发送 RPC。", "No RPC has been sent."))</p>
        } else if has_output {
            <div class="result-state" role="status">(success_summary)</div>
            <p class="sect-label">(language.text("响应 JSON", "Response JSON"))</p>
            <pre id="schema-rpc-response" class="json">(response_json)</pre>
        } else {
            <div class="banner banner-err" role="alert">
                if !remote_status_code.is_empty() {
                    <strong>(format!("Remote gRPC status: {remote_status_code}"))</strong>
                }
                <p>(error_message)</p>
            </div>
        }
    })
}

fn rpc_error_text(error: rpc::RpcCallError, language: Language) -> String {
    match error {
        rpc::RpcCallError::Disabled => language.text(
            "此部署未启用真实 RPC。",
            "Real RPC is disabled on this deployment.",
        ),
        rpc::RpcCallError::Configuration => language.text(
            "部署方 RPC allowlist 配置无效。",
            "The deployment RPC allowlist is invalid.",
        ),
        rpc::RpcCallError::TargetUnavailable => language.text(
            "所选目标不再位于部署方 allowlist 中。",
            "The selected target is no longer in the deployment allowlist.",
        ),
        rpc::RpcCallError::MethodNotAllowed => language.text(
            "部署方未允许调用此方法。",
            "The deployment does not allow this method.",
        ),
        rpc::RpcCallError::MethodUnavailable => language.text(
            "当前 Schema 中找不到此方法。",
            "The current schema does not contain this method.",
        ),
        rpc::RpcCallError::NotServerStreaming => language.text(
            "所选方法不是服务端流式 RPC。",
            "The selected method is not server-streaming.",
        ),
        rpc::RpcCallError::StreamingMethod => language.text(
            "首期仅支持一元 RPC。",
            "Only unary RPC methods are supported.",
        ),
        rpc::RpcCallError::RequestTooLarge => {
            language.text("请求超过大小上限。", "The request exceeded its size limit.")
        }
        rpc::RpcCallError::InvalidRequest => language.text(
            "请求 JSON 无法按所选输入消息编码。",
            "Request JSON could not be encoded with the selected input message.",
        ),
        rpc::RpcCallError::InvalidCredential => language.text(
            "Bearer token 格式无效。",
            "The Bearer token format is invalid.",
        ),
        rpc::RpcCallError::RateLimited => language.text(
            "此测试目标已达到调用频率上限，请稍后再试。",
            "This test target reached its call-rate limit; try again later.",
        ),
        rpc::RpcCallError::Busy => language.text(
            "RPC 并发额度已满，请稍后再试。",
            "The RPC concurrency limit is full; try again later.",
        ),
        rpc::RpcCallError::ConnectTimeout => language.text(
            "连接测试目标超时。",
            "Connecting to the test target timed out.",
        ),
        rpc::RpcCallError::ConnectFailed => language.text(
            "无法连接到测试目标。",
            "Could not connect to the test target.",
        ),
        rpc::RpcCallError::TlsFailure => language.text(
            "TLS 握手或证书域名校验失败。",
            "TLS handshake or certificate hostname verification failed.",
        ),
        rpc::RpcCallError::CallTimeout => language.text(
            "RPC 响应超时；未自动重试。",
            "The RPC response timed out; it was not retried.",
        ),
        rpc::RpcCallError::ResponseTooLarge => language.text(
            "远端响应超过大小上限。",
            "The remote response exceeded its size limit.",
        ),
        rpc::RpcCallError::ResponseDecode => language.text(
            "远端响应无法按所选输出消息解码。",
            "The remote response could not be decoded with the selected output message.",
        ),
        rpc::RpcCallError::ResponseFormat => language.text(
            "远端响应无法转换为 JSON。",
            "The remote response could not be converted to JSON.",
        ),
        rpc::RpcCallError::RemoteStatus { .. } => language.text(
            "远端服务返回非成功 gRPC 状态。",
            "The remote service returned a non-OK gRPC status.",
        ),
    }
    .to_owned()
}

#[shard]
async fn compatibility_result(
    language: String,
    old_source: String,
    new_source: String,
) -> Result<impl View> {
    let language = Language::from_code(&language);
    let mut error = String::new();
    let mut comparison = None;

    if old_source.trim().is_empty() && new_source.trim().is_empty() {
    } else if old_source.trim().is_empty() {
        error = language
            .text("旧版 Schema 不能为空。", "The old schema is required.")
            .to_owned();
    } else if new_source.trim().is_empty() {
        error = language
            .text("新版 Schema 不能为空。", "The new schema is required.")
            .to_owned();
    } else {
        let mut budget = ResourceBudget::configured();
        match schema_diff::compare_proto_sources_with_budget(
            &old_source,
            &new_source,
            language,
            &mut budget,
        ) {
            Ok(result) => comparison = Some(result),
            Err(detail) => error = detail,
        }
    }

    let summary = comparison.as_ref().map(|result| {
        vec![
            (
                language.text("旧版消息", "Old messages").to_owned(),
                result.old_messages.to_string(),
            ),
            (
                language.text("新版消息", "New messages").to_owned(),
                result.new_messages.to_string(),
            ),
            (
                language.text("旧版枚举", "Old enums").to_owned(),
                result.old_enums.to_string(),
            ),
            (
                language.text("新版枚举", "New enums").to_owned(),
                result.new_enums.to_string(),
            ),
            (
                language.text("检测到的变更", "Detected changes").to_owned(),
                result.findings.len().to_string(),
            ),
        ]
    });

    Ok(view! {
        if old_source.trim().is_empty() && new_source.trim().is_empty() {
            <div class="empty">(language.text("输入两个版本并提交比较。", "Enter both schema versions and submit the comparison."))</div>
        } else if !error.is_empty() {
            actionable_error(detail: error, language: language)
        } else if let Some(result) = comparison {
            <div class=(if result.findings.is_empty() { "result-state result-state-ok" } else { "result-state" }) role="status">
                (if result.findings.is_empty() {
                    language.text("未检测到变更（不构成兼容保证）", "No detected changes (not a compatibility guarantee)")
                } else {
                    language.text("检测到变更；请逐项核查规则提示", "Changes detected; review each rule-based finding")
                })
            </div>
            if let Some(items) = summary {
                metrics(items: items)
            }
            if result.findings.is_empty() {
                <div class="empty">(language.text("两份 Schema 在当前检测规则范围内相同。", "The schemas match under the current detection rules."))</div>
            } else {
                <div class="compatibility-findings">
                    for finding in result.findings {
                        <details class="compatibility-finding">
                            <summary>
                                <span class=(format!("badge {}", finding.risk.class()))>(finding.risk.label(language))</span>
                                <span class="compatibility-kind">(finding.kind.label(language))</span>
                                <code class="compatibility-path">(finding.path)</code>
                            </summary>
                            <div class="compatibility-detail">
                                <dl class="compatibility-values">
                                    <div>
                                        <dt>(language.text("旧版", "Before"))</dt>
                                        <dd><code>(finding.before)</code></dd>
                                    </div>
                                    <div>
                                        <dt>(language.text("新版", "After"))</dt>
                                        <dd><code>(finding.after)</code></dd>
                                    </div>
                                </dl>
                                <p>(finding.explanation)</p>
                            </div>
                        </details>
                    }
                </div>
            }
        }
    })
}

#[shard]
async fn decode_result(
    language: String,
    entry_file: String,
    entry_source: String,
    import_2_name: String,
    import_2_source: String,
    import_3_name: String,
    import_3_source: String,
    import_4_name: String,
    import_4_source: String,
    message: String,
    payload: String,
    encoding: String,
) -> Result<impl View> {
    let language = Language::from_code(&language);
    let mut phase = Phase::Idle;
    let mut error = String::new();
    let mut rows: Vec<pbs::Row> = Vec::new();
    let mut json = String::new();
    let mut json_complete = false;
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
        if let Ok(schema) = compile_schema_workspace(
            &entry_file,
            &entry_source,
            [
                (import_2_name, import_2_source),
                (import_3_name, import_3_source),
                (import_4_name, import_4_source),
            ],
            language,
            &mut budget,
        ) {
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
                            json_complete = decoded.json_complete;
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

    let fields_available = !rows.is_empty();
    let fields_complete = limit.is_none();
    let fields_reason = limit
        .map(|report| report.message(language))
        .unwrap_or_default();
    let json_export_reason = if json_complete && !json.is_empty() {
        String::new()
    } else if !json_complete {
        language
            .text(
                "JSON 已达到输出上限，不能导出不完整文件。",
                "The JSON output reached its limit and cannot be exported as an incomplete file.",
            )
            .to_owned()
    } else {
        language
            .text("没有 JSON 结果可导出", "No JSON result to export")
            .to_owned()
    };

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
                export_notice(language: language)
                metrics(items: meta)
                if let Some(limit) = limit {
                    <div class="banner banner-info">(limit.message(language))</div>
                }
                if !unknown.is_empty() {
                    unknown_fields_notice(unknown: unknown, language: language)
                }
                <div class="sect output-head">
                    <p class="sect-label">(language.text("字段表 JSON", "Field table JSON"))</p>
                    download_button(
                        target: "schema-decode-result",
                        filename: "grpc-toolset-schema-decode-fields.json",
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
                schema_table(rows: rows, language: language)
                <div class="sect">
                    <div class="output-head">
                        <p class="sect-label">"JSON"</p>
                        <div class="panel-actions">
                            copy_button(
                                target: "schema-decode-json",
                                chinese_label: "复制",
                                english_label: "Copy",
                                language: language,
                            )
                            download_button(
                                target: "schema-decode-json",
                                filename: "grpc-toolset-schema-decode.json",
                                mime_type: "application/json;charset=utf-8",
                                format: "text",
                                chinese_label: "下载 JSON",
                                english_label: "Download JSON",
                                disabled: !json_complete || json.is_empty(),
                                complete: json_complete,
                                reason: json_export_reason.clone(),
                                language: language,
                            )
                        </div>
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
    entry_file: String,
    entry_source: String,
    import_2_name: String,
    import_2_source: String,
    import_3_name: String,
    import_3_source: String,
    import_4_name: String,
    import_4_source: String,
    message: String,
    json: String,
) -> Result<impl View> {
    let language = Language::from_code(&language);
    let mut phase = Phase::Idle;
    let mut error = String::new();
    let mut rows: Vec<pbs::Row> = Vec::new();
    let mut hex = String::new();
    let mut base64 = String::new();
    let mut hex_complete = false;
    let mut base64_complete = false;
    let mut encoded_bytes = 0usize;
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
        if let Ok(schema) = compile_schema_workspace(
            &entry_file,
            &entry_source,
            [
                (import_2_name, import_2_source),
                (import_3_name, import_3_source),
                (import_4_name, import_4_source),
            ],
            language,
            &mut budget,
        ) {
            match pbs::encode_with_budget(&schema, &message, &json, language, &mut budget) {
                Ok(encoded) => {
                    encoded_bytes = encoded.bytes;
                    hex_complete = encoded.hex.len() == encoded.bytes.saturating_mul(2);
                    base64_complete = encoded.base64.len() == encoded.bytes.div_ceil(3) * 4;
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

    let fields_available = !rows.is_empty();
    let fields_complete = limit.is_none();
    let fields_reason = limit
        .map(|report| report.message(language))
        .unwrap_or_default();
    let hex_export_reason = if encoded_bytes == 0 {
        language
            .text("没有 hex 结果可导出", "No hex result to export")
            .to_owned()
    } else if !hex_complete {
        language
            .text(
                "hex 输出已截断，不能按完整结果导出。",
                "The hex output is truncated and cannot be exported as a complete result.",
            )
            .to_owned()
    } else {
        String::new()
    };
    let base64_export_reason = if encoded_bytes == 0 {
        language
            .text("没有 base64 结果可导出", "No base64 result to export")
            .to_owned()
    } else if !base64_complete {
        language
            .text(
                "base64 输出已截断，不能按完整结果导出。",
                "The base64 output is truncated and cannot be exported as a complete result.",
            )
            .to_owned()
    } else {
        String::new()
    };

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
                export_notice(language: language)
                metrics(items: meta)
                if let Some(limit) = limit {
                    <div class="banner banner-info">(limit.message(language))</div>
                }
                <div class="sect">
                    <div class="output-head">
                        <p class="sect-label">"hex"</p>
                        <div class="panel-actions">
                            copy_button(
                                target: "schema-encode-hex",
                                chinese_label: "复制",
                                english_label: "Copy",
                                language: language,
                            )
                            download_button(
                                target: "schema-encode-hex",
                                filename: "grpc-toolset-schema-encode.hex",
                                mime_type: "text/plain;charset=utf-8",
                                format: "text",
                                chinese_label: "下载 hex",
                                english_label: "Download hex",
                                disabled: !hex_complete || encoded_bytes == 0,
                                complete: hex_complete,
                                reason: hex_export_reason.clone(),
                                language: language,
                            )
                        </div>
                    </div>
                    <pre id="schema-encode-hex" class="dump">(hex)</pre>
                </div>
                <div class="sect">
                    <div class="output-head">
                        <p class="sect-label">"base64"</p>
                        <div class="panel-actions">
                            copy_button(
                                target: "schema-encode-base64",
                                chinese_label: "复制",
                                english_label: "Copy",
                                language: language,
                            )
                            download_button(
                                target: "schema-encode-base64",
                                filename: "grpc-toolset-schema-encode-base64.txt",
                                mime_type: "text/plain;charset=utf-8",
                                format: "text",
                                chinese_label: "下载",
                                english_label: "Download",
                                disabled: !base64_complete || encoded_bytes == 0,
                                complete: base64_complete,
                                reason: base64_export_reason.clone(),
                                language: language,
                            )
                        </div>
                    </div>
                    <pre id="schema-encode-base64" class="dump">(base64)</pre>
                </div>
                <div class="sect">
                    <div class="output-head">
                        <p class="sect-label">(language.text("字段结构", "Field structure"))</p>
                        download_button(
                            target: "schema-encode-result",
                            filename: "grpc-toolset-schema-encode-fields.json",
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
