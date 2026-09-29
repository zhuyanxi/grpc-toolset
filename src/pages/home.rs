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
+---------------+-------------------------------+-------------------------------+";
const FRAME_DUMP_EN: &str =
    "+---------------+-------------------------------+-------------------------------+
| 1 byte        | 4 bytes (big-endian)          | N bytes                       |
| compression   | message length                | message payload (protobuf)    |
| flag          |                               |                               |
| 0=identity    |                               |                               |
| 1=compressed  |                               |                               |
+---------------+-------------------------------+-------------------------------+";

#[page("/")]
async fn home(cx: &Cx) -> Result<impl View> {
    let language = language_from_request(cx);
    let wire_href = format!("{}&example=1", language_href("/wire", language));
    let schema_href = language_href("/schema", language);

    Ok(view! {
        <div class="page-head">
            <h1 class="page-title">(language.text("gRPC 消息调试与处理", "gRPC Message Workbench"))</h1>
            <p class="page-sub">
                (language.text(
                    "面向 gRPC / protobuf 的线上调试工具。两条路径：没有 proto 时按线格式启发式还原字段树；有 proto 时用动态反射做严格的结构化序列化与反序列化。",
                    "An online debugger for gRPC / protobuf. Choose wire-format heuristics when you do not have a proto, or strict reflection-based serialization and deserialization when you do."
                ))
            </p>
        </div>

        <div class="stack">
            <section class="task-picker" aria-labelledby="task-picker-title">
                <div class="task-picker-head">
                    <div>
                        <p class="sect-label">(language.text("从任务开始", "Start with a task"))</p>
                        <h2 id="task-picker-title" class="task-picker-title">
                            (language.text("你手里有 .proto Schema 吗？", "Do you have a .proto schema?"))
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
                                "粘贴 hex 或 base64，查看 gRPC 帧边界、字段树和候选解释。",
                                "Paste hex or base64 to inspect gRPC frame boundaries, fields, and candidate readings."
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
                </div>
            </section>

            <section class="panel">
                <div class="panel-head">
                    <h2 class="panel-title">(language.text("两条解析路径", "Two decoding paths"))</h2>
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
                            <p class="hint">(language.text("适用于：线上抓包、日志里的裸字节、丢失 proto 的历史数据。", "Useful for packet captures, raw bytes in logs, and historical data without a proto."))</p>
                        </div>
                        <div>
                            <p class="sect-label">(language.text("路径二 · 有 Schema 序列化 / 反序列化", "Path 2 · Schema serialization / deserialization"))</p>
                            <p>
                                (language.text(
                                    "粘贴 .proto 源码，工具在内存中编译（无需 protoc），然后用反射完成字节 → 结构化字段 → JSON，以及 JSON → 字节两个方向。字段名、枚举名、嵌套消息、repeated / map / oneof 都会按 schema 还原。",
                                    "Paste .proto source, compile it in memory (no protoc required), and use reflection in both directions: bytes → structured fields → JSON and JSON → bytes. Field names, enum names, nested messages, repeated fields, maps, and oneofs follow the schema."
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
                            "选择“按 gRPC 帧解析”时，工具会逐帧剥离这 5 字节前缀并分别解析载荷；压缩帧需在无 Schema 页面显式选择 gzip 才会解压。",
                            "When parsing gRPC frames, the tool removes the 5-byte prefix and decodes each payload separately. Select gzip on the Schema-free page to decompress frames with compression flag 1."
                        ))
                    </p>
                </div>
            </section>
        </div>
    })
}
