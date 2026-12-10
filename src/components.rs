//! 结果展示用的展示型组件。

use topcoat::{
    Result,
    view::{View, component, view},
};

use crate::{
    errors::ActionableError,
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

#[component]
pub async fn copy_button(
    target: &str,
    chinese_label: &'static str,
    english_label: &'static str,
    language: Language,
) -> Result<impl View> {
    let status_id = format!("{target}-copy-status");

    Ok(view! {
        <span class="copy-control">
            <button
                class="btn btn-sm copy-btn"
                type="button"
                data-copy-target=(target)
                data-copy-status=(status_id.clone())
                data-copy-success=(language.text("已复制", "Copied"))
                data-copy-failure=(language.text("复制失败", "Copy failed"))
                data-copy-empty=(language.text("没有可复制内容", "Nothing to copy"))
            >
                (language.text(chinese_label, english_label))
            </button>
            <span id=(status_id) class="copy-status" role="status" aria-live="polite"></span>
        </span>
    })
}

#[component]
pub async fn download_button(
    target: &str,
    filename: &str,
    mime_type: &str,
    format: &str,
    chinese_label: &'static str,
    english_label: &'static str,
    disabled: bool,
    complete: bool,
    reason: String,
    language: Language,
) -> Result<impl View> {
    let status_id = format!("{target}-download-status");

    Ok(view! {
        <span class="copy-control">
            <button
                class="btn btn-sm download-btn"
                type="button"
                data-export-target=(target)
                data-export-filename=(filename)
                data-export-mime=(mime_type)
                data-export-format=(format)
                data-export-complete=(if complete { "true" } else { "false" })
                data-export-reason=(reason.clone())
                data-export-status=(status_id.clone())
                data-export-success=(language.text("已下载", "Downloaded"))
                data-export-failure=(language.text("下载失败", "Download failed"))
                data-export-empty=(language.text("没有可导出的结果", "No result to export"))
                aria-describedby=(status_id.clone())
                title=(if reason.is_empty() { language.text("下载当前结果", "Download current result") } else { reason.as_str() })
                if disabled {
                    disabled=""
                }
            >
                (language.text(chinese_label, english_label))
            </button>
            <span id=(status_id) class="copy-status" role="status" aria-live="polite">(reason)</span>
        </span>
    })
}

#[component]
pub async fn actionable_error(detail: String, language: Language) -> Result<impl View> {
    let error = ActionableError::from_detail(detail);

    Ok(view! {
        <div class="actionable-error banner banner-err" role="alert" aria-live="assertive">
            <div class="banner-title">(error.title(language))</div>
            <p class="error-reason">(error.reason(language))</p>
            <p class="error-action">(error.action(language))</p>
            <details class="technical-details">
                <summary>(language.text("查看技术详情", "View technical details"))</summary>
                <code>(error.technical_detail())</code>
            </details>
        </div>
    })
}

#[component]
pub async fn passive_actionable_error(detail: String, language: Language) -> Result<impl View> {
    let error = ActionableError::from_detail(detail);

    Ok(view! {
        <div class="actionable-error banner banner-err" role="status" aria-live="polite">
            <div class="banner-title">(error.title(language))</div>
            <p class="error-reason">(error.reason(language))</p>
            <p class="error-action">(error.action(language))</p>
            <details class="technical-details">
                <summary>(language.text("查看技术详情", "View technical details"))</summary>
                <code>(error.technical_detail())</code>
            </details>
        </div>
    })
}

#[component]
pub async fn unknown_fields_notice(unknown: Vec<u32>, language: Language) -> Result<impl View> {
    let fields = unknown
        .iter()
        .map(|number| format!("#{number}"))
        .collect::<Vec<_>>()
        .join(" ");

    Ok(view! {
        <div class="banner banner-info" role="status" aria-live="polite">
            <div class="banner-title">(language.text("发现未知字段", "Unknown fields found"))</div>
            <div>
                (language.text(
                    "这些字段不在当前 Schema 中，可能表示 Schema 版本不匹配。",
                    "These fields are not in the current schema and may indicate a schema-version mismatch."
                ))
                " "
                <span class="raw">(fields)</span>
            </div>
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
                    "服务端模式提交的载荷、Headers/Trailers、Schema 和 JSON 会发送到服务端处理；wire 页另有浏览器本地模式。应用不提供账号、历史记录或文件存储。请先脱敏，不要粘贴密钥、PII 或未脱敏生产流量。",
                    "Inputs submitted in server mode, including payloads, headers/trailers, schemas, and JSON, are sent to the server. Wire decoding also offers a browser-local mode. The app has no accounts, history, or file storage. Redact data first and never submit secrets, PII, or unsanitized production traffic."
                ))
            </p>
            <a href=(privacy_href)>(language.text("查看完整数据处理说明", "Read the full data processing guide"))</a>
        </aside>
    })
}

#[component]
pub async fn export_notice(language: Language) -> Result<impl View> {
    Ok(view! {
        <div class="banner banner-info export-notice" role="note">
            (language.text(
                "下载文件在浏览器本地生成，不会重新上传到本站；文件可能包含敏感调试数据，请妥善保管。",
                "Downloads are generated locally in your browser and are not re-uploaded to this site. Files may contain sensitive debugging data; handle them securely."
            ))
        </div>
    })
}

/// 无 schema 解析结果的字段表。
#[component]
pub async fn wire_table(rows: Vec<wire::Row>, language: Language) -> Result<impl View> {
    Ok(view! {
        <div class="desktop-fields table-wrap">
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
                    for row in rows.clone() {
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
        <div class="mobile-fields">
            for row in rows {
                <details class="mobile-field">
                    <summary>
                        <span class="mobile-field-head">
                            <span class="mobile-field-path">(row.path)</span>
                            <span class="mobile-field-kind">(row.kind)</span>
                        </span>
                        <span class="mobile-field-value">(row.value)</span>
                    </summary>
                    <div class="mobile-field-details">
                        <dl class="mobile-kv">
                            <div>
                                <dt>(language.text("线类型", "Wire type"))</dt>
                                <dd>(row.wire)</dd>
                            </div>
                            <div>
                                <dt>(language.text("偏移", "Offset"))</dt>
                                <dd>(format!("{:#x}", row.offset))</dd>
                            </div>
                            <div>
                                <dt>(language.text("原始字节", "Raw bytes"))</dt>
                                <dd class="mobile-raw">(row.hex)</dd>
                            </div>
                        </dl>
                        <p class="mobile-detail-label">(language.text("候选解释", "Candidate readings"))</p>
                        <div class="chips">
                            for reading in row.readings {
                                <span class=(format!("chip{}", if reading.primary { " is-primary" } else { "" }))>
                                    <b>(reading.label)</b>
                                    " "
                                    (reading.value)
                                </span>
                            }
                        </div>
                    </div>
                </details>
            }
        </div>
    })
}

/// 有 schema 解析结果的字段表。
#[component]
pub async fn schema_table(rows: Vec<schema::Row>, language: Language) -> Result<impl View> {
    Ok(view! {
        <div class="desktop-fields table-wrap">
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
                    for row in rows.clone() {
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
        <div class="mobile-fields">
            for row in rows {
                <details class="mobile-field">
                    <summary>
                        <span class="mobile-field-head">
                            <span class="mobile-field-path">(row.name)</span>
                            <span class="mobile-field-kind">(row.kind)</span>
                        </span>
                        <span class="mobile-field-value">(row.value)</span>
                    </summary>
                    <div class="mobile-field-details">
                        <dl class="mobile-kv">
                            <div>
                                <dt>"#"</dt>
                                <dd>(row.number)</dd>
                            </div>
                            <div>
                                <dt>(language.text("基数", "Cardinality"))</dt>
                                <dd>(row.cardinality)</dd>
                            </div>
                            <div>
                                <dt>(language.text("载荷字节", "Payload bytes"))</dt>
                                <dd class="mobile-raw">(row.payload_hex.unwrap_or_default())</dd>
                            </div>
                        </dl>
                        if !row.note.is_empty() {
                            <p class="mobile-detail-label">(language.text("备注", "Note"))</p>
                            <p class="mobile-note">(row.note)</p>
                        }
                    </div>
                </details>
            }
        </div>
    })
}

/// 信息 / 错误提示条。`tone` 取 `err` / `ok` / `info`。
#[component]
pub async fn banner(tone: &str, title: &str, body: String) -> Result<impl View> {
    Ok(view! {
        <div class=(format!("banner banner-{tone}")) role="status">
            <div class="banner-title">(title)</div>
            <div>(body)</div>
        </div>
    })
}
