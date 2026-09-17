//! 结果展示用的展示型组件。

use topcoat::{
    Result,
    view::{View, component, view},
};

use crate::{
    i18n::{Language, language_href},
    pb::{schema, wire},
};

/// 顶部的指标条。
#[component]
pub async fn metrics(items: Vec<(String, String)>) -> Result<impl View> {
    Ok(view! {
        <dl class="kv">
            for (label, value) in items {
                <div>
                    <dt>(label)</dt>
                    <dd>(value)</dd>
                </div>
            }
        </dl>
    })
}

/// 提示条，`tone` 取 `err` / `ok` / `info`。
#[component]
pub async fn banner(tone: &str, title: &str, body: String) -> Result<impl View> {
    Ok(view! {
        <div
            class=(format!("banner banner-{tone}"))
            role="alert"
            aria-live="assertive"
        >
            <div class="banner-title">(title)</div>
            <div>(body)</div>
        </div>
    })
}

#[component]
pub async fn passive_error(title: &str, body: String) -> Result<impl View> {
    Ok(view! {
        <div class="banner banner-err" role="status" aria-live="polite">
            <div class="banner-title">(title)</div>
            <div>(body)</div>
        </div>
    })
}

#[component]
pub async fn data_notice(language: Language) -> Result<impl View> {
    let privacy_href = language_href("/privacy", language);

    Ok(view! {
        <aside class="data-notice" role="note">
            <div class="data-notice-title">(language.text("提交前请阅读数据处理说明", "Read before submitting data"))</div>
            <p>
                (language.text(
                    "提交的载荷、Schema 和 JSON 会发送到服务端处理；应用不提供账号、历史记录或文件存储。请先脱敏，不要粘贴密钥、PII 或未脱敏生产流量。",
                    "Submitted payloads, schemas, and JSON are sent to the server for processing; the app has no accounts, history, or file storage. Redact data first and never submit secrets, PII, or unsanitized production traffic."
                ))
            </p>
            <a href=(privacy_href)>(language.text("查看完整数据处理说明", "Read the full data processing guide"))</a>
        </aside>
    })
}

/// 无 schema 解析结果的字段表。
#[component]
pub async fn wire_table(rows: Vec<wire::Row>, language: Language) -> Result<impl View> {
    Ok(view! {
        <div class="table-wrap">
            <table class="ftable">
                <thead>
                    <tr>
                        <th>(language.text("字段", "Field"))</th>
                        <th>(language.text("线类型", "Wire type"))</th>
                        <th>(language.text("推断类型", "Inferred type"))</th>
                        <th>(language.text("值 / 候选解释", "Value / candidates"))</th>
                        <th>(language.text("原始字节", "Raw bytes"))</th>
                        <th>(language.text("偏移", "Offset"))</th>
                    </tr>
                </thead>
                <tbody>
                    for row in rows {
                        <tr>
                            <td class=(format!("path d{}", row.depth.min(4)))>(row.path)</td>
                            <td class="wire">(row.wire)</td>
                            <td class="kind">(row.kind)</td>
                            <td class="val">
                                (row.value)
                                <div class="chips">
                                    for reading in row.readings {
                                        <span class=(format!("chip{}", if reading.primary { " is-primary" } else { "" }))>
                                            <b>(reading.label)</b>
                                            " "
                                            (reading.value)
                                        </span>
                                    }
                                </div>
                            </td>
                            <td class="raw">(row.hex)</td>
                            <td class="raw">(format!("{:#x}", row.offset))</td>
                        </tr>
                    }
                </tbody>
            </table>
        </div>
    })
}

/// 有 schema 解析结果的字段表。
#[component]
pub async fn schema_table(rows: Vec<schema::Row>, language: Language) -> Result<impl View> {
    Ok(view! {
        <div class="table-wrap">
            <table class="ftable">
                <thead>
                    <tr>
                        <th>(language.text("字段", "Field"))</th>
                        <th>"#"</th>
                        <th>(language.text("类型", "Type"))</th>
                        <th>(language.text("基数", "Cardinality"))</th>
                        <th>(language.text("值", "Value"))</th>
                        <th>(language.text("载荷字节", "Payload bytes"))</th>
                    </tr>
                </thead>
                <tbody>
                    for row in rows {
                        <tr>
                            <td class=(format!("path d{}", row.depth.min(4)))>
                                (row.name)
                                if !row.note.is_empty() {
                                    " "
                                    <span class="badge">(row.note)</span>
                                }
                            </td>
                            <td class="num">(row.number)</td>
                            <td class="kind">(row.kind)</td>
                            <td class="wire">(row.cardinality)</td>
                            <td class="val">(row.value)</td>
                            <td class="raw">(row.payload_hex.unwrap_or_default())</td>
                        </tr>
                    }
                </tbody>
            </table>
        </div>
    })
}
