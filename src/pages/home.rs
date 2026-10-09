//! 概览页：工具定位、线格式速查与 gRPC 分帧说明。

use topcoat::{
    Result,
    context::Cx,
    router::page,
    view::{View, view},
};

use crate::i18n::{language_from_request, language_href};

const WIRE_TYPES: [(&str, &str, &str, &str); 6] = [
    (
        "0",
        "varint",
        "int32 / int64 / uint32 / uint64 / sint32 / sint64 / bool / enum",
        "int32 / int64 / uint32 / uint64 / sint32 / sint64 / bool / enum",
    ),
    (
        "1",
        "64-bit",
        "fixed64 / sfixed64 / double",
        "fixed64 / sfixed64 / double",
    ),
    (
        "2",
        "length-delimited",
        "string / bytes / 嵌套消息 / packed 重复字段",
        "string / bytes / nested messages / packed repeated fields",
    ),
    (
        "3",
        "start group",
        "group（已废弃，proto2 遗留）",
        "group (deprecated, legacy proto2)",
    ),
    (
        "4",
        "end group",
        "group 结束标记（已废弃）",
        "group end marker (deprecated)",
    ),
    (
        "5",
        "32-bit",
        "fixed32 / sfixed32 / float",
        "fixed32 / sfixed32 / float",
    ),
];

const FRAME_DUMP_ZH: &str =
    "+---------------+-------------------------------+-------------------------------+
| 1 字节        | 4 字节（大端）                | N 字节                        |
| 压缩标志      | 消息长度                      | 消息载荷（protobuf）          |
| 0=identity    |                               |                               |
| 1=compressed  |                               |                               |
| 0x80=trailer  |                               | trailer 头部（gRPC-Web）      |
+---------------+-------------------------------+-------------------------------+";
const FRAME_DUMP_EN: &str =
    "+---------------+-------------------------------+-------------------------------+
| 1 byte        | 4 bytes (big-endian)          | N bytes                       |
| compression   | message length                | message payload (protobuf)    |
| flag          |                               |                               |
| 0=identity    |                               |                               |
| 1=compressed  |                               |                               |
| 0x80=trailer  |                               | trailer headers (gRPC-Web)    |
+---------------+-------------------------------+-------------------------------+";

#[page("/")]
async fn home(cx: &Cx) -> Result<impl View> {
    let language = language_from_request(cx);
    let wire_href = format!("{}&example=1", language_href("/wire", language));
    let metadata_href = language_href("/metadata", language);
    let schema_href = language_href("/schema", language);

    Ok(view! {
        <div class="page-head">
            <h1 class="page-title">(language.text("gRPC 消息调试与处理", "gRPC Message Workbench"))</h1>
            <p class="page-sub">
                (language.text(
                    "面向 gRPC / protobuf 的调试工具。无 Schema 时可选服务端或浏览器本地线格式解析；有 Schema 时使用动态反射编解码。",
                    "A gRPC / protobuf debugger. Inspect schema-free wire data on the server or locally in your browser, and use dynamic reflection for schema-based codecs."
                ))
            </p>
        </div>

        <div class="stack">
            <section class="task-picker" aria-labelledby="task-picker-title">
                <div class="task-picker-head">
                    <div>
                        <p class="sect-label">(language.text("从任务开始", "Start with a task"))</p>
                        <h2 id="task-picker-title" class="task-picker-title">
                            (language.text("你要检查哪类 gRPC 线索？", "What kind of gRPC data are you inspecting?"))
                        </h2>
                    </div>
                    <span class="panel-tag">"choose"</span>
                </div>
                <div class="task-grid">
                    <a class="task-card" href=(wire_href)>
                        <span class="task-card-kicker">"01 / wire"</span>
                        <strong>(language.text("没有 .proto，检查原始字节", "No .proto, inspect raw bytes"))</strong>
                        <span class="task-card-copy">
                            (language.text(
                                    "可在服务端或浏览器本地检查 raw/未压缩 gRPC 载荷，并比较调用前后的字段。",
                                    "Inspect raw or uncompressed gRPC payloads on the server or locally in your browser, and compare before/after fields."
                            ))
                        </span>
                        <span class="task-card-action">(language.text("打开并载入示例 →", "Open with example →"))</span>
                    </a>
                    <a class="task-card" href=(schema_href)>
                        <span class="task-card-kicker">"02 / schema"</span>
                        <strong>(language.text("有 .proto，编解码 JSON / 字节", "Have a .proto, encode / decode"))</strong>
                        <span class="task-card-copy">
                            (language.text(
                                "粘贴 Schema，在内存中编译，并在 JSON 与 protobuf 字节之间转换。",
                                "Paste a schema, compile it in memory, and convert between JSON and protobuf bytes."
                            ))
                        </span>
                        <span class="task-card-action">(language.text("打开 Schema 工作台 →", "Open schema workbench →"))</span>
                    </a>
                    <a class="task-card" href=(metadata_href)>
                        <span class="task-card-kicker">"03 / metadata"</span>
                        <strong>(language.text("有 Headers / Trailers，检查状态", "Have headers / trailers, inspect status"))</strong>
                        <span class="task-card-copy">
                            (language.text(
                                "区分 HTTP 与 gRPC 状态，检查 grpc-message 和已脱敏的 metadata。",
                                "Separate HTTP and gRPC status, inspect grpc-message, and review redacted metadata."
                            ))
                        </span>
                        <span class="task-card-action">(language.text("打开 Metadata 检查器 →", "Open metadata inspector →"))</span>
                    </a>
                </div>
            </section>

            <section class="panel">
                <div class="panel-head">
                    <h2 class="panel-title">(language.text("Wire 与 Schema 工作流", "Wire and Schema workflows"))</h2>
                    <span class="panel-tag">"overview"</span>
                </div>
                <div class="panel-body">
                    <div class="grid-even">
                        <div>
                            <p class="sect-label">(language.text("路径一 · 无 Schema 反序列化", "Path 1 · Schema-free decoding"))</p>
                            <p>
                                (language.text(
                                    "直接粘贴抓包得到的 hex / base64 载荷。工具按 protobuf 线格式逐字段还原，并对每个字段给出一组候选解释：varint 同时展示 uint64 / int64 / zigzag / bool，length-delimited 同时尝试 string、嵌套消息与 packed 数组。",
                                    "Paste a hex / base64 payload from a capture. The tool reconstructs each field from the protobuf wire format and shows candidate interpretations: uint64 / int64 / zigzag / bool for varints, plus strings, nested messages, and packed arrays for length-delimited values."
                                ))
                            </p>
                            <p class="hint">(language.text("Wire 页可选服务端处理，或在浏览器本地处理 raw / 未压缩 gRPC 帧。", "The Wire page offers server processing or browser-local parsing for raw / uncompressed gRPC frames."))</p>
                        </div>
                        <div>
                            <p class="sect-label">(language.text("路径二 · 有 Schema 序列化 / 反序列化", "Path 2 · Schema serialization / deserialization"))</p>
                            <p>
                                (language.text(
                                    "添加最多 4 个 .proto 文件并解析工作区内的相对 import，或导入二进制 FileDescriptorSet；还可比较两版 Schema 的字段与 wire 风险。",
                                    "Add up to 4 .proto files with workspace-local imports, import a binary FileDescriptorSet, or compare field and wire risks between schema versions."
                                ))
                            </p>
                            <p class="hint">(language.text("适用于：接口联调、构造请求体、校验对端返回值。", "Useful for API integration, constructing request bodies, and checking responses."))</p>
                        </div>
                    </div>
                </div>
            </section>

            <section class="panel">
                <div class="panel-head">
                    <h2 class="panel-title">(language.text("protobuf 线类型速查", "Protobuf wire-type reference"))</h2>
                    <span class="panel-tag">"reference"</span>
                </div>
                <div class="panel-body">
                    <div class="table-wrap">
                        <table class="ftable">
                            <thead>
                                <tr>
                                    <th>(language.text("线类型", "Wire type"))</th>
                                    <th>(language.text("名称", "Name"))</th>
                                    <th>(language.text("可能的字段类型", "Possible field types"))</th>
                                </tr>
                            </thead>
                            <tbody>
                                for (id, name, chinese, english) in WIRE_TYPES {
                                    <tr>
                                        <td class="num">(id)</td>
                                        <td class="kind">(name)</td>
                                        <td class="val">(language.text(chinese, english))</td>
                                    </tr>
                                }
                            </tbody>
                        </table>
                    </div>
                </div>
            </section>

            <section class="panel">
                <div class="panel-head">
                    <h2 class="panel-title">(language.text("gRPC 分帧格式", "gRPC framing format"))</h2>
                    <span class="panel-tag">"framing"</span>
                </div>
                <div class="panel-body">
                    <pre class="dump">(language.text(FRAME_DUMP_ZH, FRAME_DUMP_EN))</pre>
                    <p class="hint">
                        (language.text(
                            "选择 gRPC 帧或 gRPC-Web Binary/Text 模式时，工具会区分数据帧与 trailer 帧；压缩数据帧需显式选择 gzip 才会解压，trailer 值不会展示。",
                            "Select gRPC framing or gRPC-Web Binary/Text to inspect data and trailer frames separately. Compressed data frames require explicit gzip selection; trailer values are never displayed."
                        ))
                    </p>
                </div>
            </section>
        </div>
    })
}
