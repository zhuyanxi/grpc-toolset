//! 独立的 gRPC HTTP headers、trailers 与状态码检查页。

use topcoat::{
    Result,
    context::Cx,
    router::page,
    runtime::{Event, shard, signal},
    view::{View, view},
};

use crate::{
    components::{data_notice, metrics},
    i18n::{Language, language_from_request},
    pb::{limits::ResourceBudget, metadata},
};

#[page("/metadata")]
async fn metadata_page(cx: &Cx) -> Result<impl View> {
    let language = language_from_request(cx);
    let language_code = signal(cx, || language.code().to_owned());
    let draft = signal(cx, || String::new());
    let submitted = signal(cx, || String::new());

    Ok(view! {
        <div class="page-head">
            <h1 class="page-title">(language.text("检查 gRPC 状态与 Metadata", "Inspect gRPC status and metadata"))</h1>
            <p class="page-sub">
                (language.text(
                    "粘贴脱敏后的 HTTP headers 与 gRPC trailers，区分 HTTP 状态和 grpc-status。不会发起 RPC。",
                    "Paste redacted HTTP headers and gRPC trailers to distinguish HTTP status from grpc-status. No RPC is sent."
                ))
            </p>
        </div>

        <section class="panel">
            <div class="panel-head">
                <h2 class="panel-title">(language.text("响应 Headers / Trailers", "Response headers / trailers"))</h2>
                <span class="panel-tag">"metadata"</span>
            </div>
            <div class="panel-body">
                data_notice(language: language)
                <div class="field">
                    <label class="label" for="metadata-input">(language.text("粘贴 Metadata", "Paste metadata"))</label>
                    <textarea
                        id="metadata-input"
                        class="textarea tall metadata-input"
                        spellcheck="false"
                        aria-describedby="metadata-input-hint metadata-result-content"
                        data-submit-target="metadata-submit"
                        :value=$(draft.get())
                        @input=$(|e: Event| draft.set(e.target.value))
                    ></textarea>
                    <span id="metadata-input-hint" class="hint">
                        (language.text(
                            "支持 Headers:/Trailers: 分段、HTTP 状态行或 grpcurl 的 Response headers/trailers received 片段；未分段输入按 Trailers 处理。授权、Cookie 和所有 -bin 值会隐藏。",
                            "Accept Headers:/Trailers: sections, HTTP status lines, or grpcurl Response headers/trailers received snippets. Unsectioned input is treated as trailers. Authorization, cookies, and all -bin values are hidden."
                        ))
                    </span>
                </div>
                <button
                    id="metadata-submit"
                    class="btn btn-primary"
                    aria-controls="metadata-result-content"
                    @click=$(|_e| submitted.set(draft.get()))
                >
                    (language.text("检查 Metadata", "Inspect metadata"))
                </button>
            </div>
        </section>

        <section class="panel metadata-result-panel">
            <div class="panel-head">
                <h2 class="panel-title">(language.text("检查结果", "Inspection result"))</h2>
                <span class="panel-tag">"status"</span>
            </div>
            <div id="metadata-result-content" class="panel-body result-region" aria-live="polite" aria-atomic="true">
                metadata_result(
                    language: $(language_code.get()),
                    input: $(submitted.get()),
                )
            </div>
        </section>
    })
}

#[shard]
async fn metadata_result(language: String, input: String) -> Result<impl View> {
    let language = Language::from_code(&language);

    Ok(view! {
        if input.trim().is_empty() {
            <div class="empty">
                (language.text("粘贴响应 Headers / Trailers 后提交检查。", "Paste response headers / trailers and submit for inspection."))
            </div>
        } else {
            let result = metadata::inspect_with_budget(
                &input,
                language,
                &mut ResourceBudget::configured(),
            );
            let http_status = if result.http_statuses.is_empty() {
                language.text("未提供", "Not provided").to_owned()
            } else {
                result.http_statuses.join(", ")
            };
            let status = result.grpc_status.label(language);
            let state_class = if !result.complete {
                "result-state metadata-state-limited"
            } else if result.issues.is_empty() {
                "result-state result-state-ok"
            } else {
                "result-state metadata-state-warning"
            };
            let state = if !result.complete {
                language.text("检查不完整", "Inspection incomplete")
            } else if result.issues.is_empty() {
                language.text("检查完成", "Inspection complete")
            } else {
                language.text("检查完成，存在输入问题", "Inspection complete with input issues")
            };
            let summary = vec![
                (language.text("HTTP status", "HTTP status").to_owned(), http_status),
                (language.text("gRPC status 来源", "gRPC status source").to_owned(), metadata::MetadataSource::Trailers.label(language).to_owned()),
                (language.text("Metadata 字段", "Metadata fields").to_owned(), result.fields.len().to_string()),
                (language.text("解码的二进制字节", "Decoded binary bytes").to_owned(), result.decoded_binary_bytes.to_string()),
                (language.text("输入问题", "Input issues").to_owned(), result.issues.len().to_string()),
            ];

            <div class=(state_class) role="status">(state)</div>
            <div class=(format!("metadata-grpc-status {}", result.grpc_status.class()))>
                <span class="metadata-status-label">(language.text("Trailer grpc-status", "Trailer grpc-status"))</span>
                <strong>(status)</strong>
            </div>
            <p class="hint metadata-status-hint">
                (language.text(
                    "HTTP status 描述传输层响应；grpc-status 来自 trailers，缺失时不会推断为 OK。",
                    "HTTP status describes the transport response; grpc-status comes from trailers, and a missing value is not treated as OK."
                ))
            </p>
            metrics(items: summary)
            if let Some(limit) = result.limit {
                <div class="banner banner-info" role="status">
                    <div class="banner-title">(language.text("处理已受限", "Processing limited"))</div>
                    (limit.message(language))
                </div>
            }
            if !result.issues.is_empty() {
                <div class="banner banner-info metadata-issues" role="status">
                    <div class="banner-title">(language.text("输入问题", "Input issues"))</div>
                    <ul>
                        for issue in result.issues {
                            <li>(format!("{} {}: {}", language.text("第", "Line"), issue.line, issue.description))</li>
                        }
                    </ul>
                </div>
            }
            if result.fields.is_empty() {
                <div class="empty">(language.text("没有可展示的 Metadata 字段。", "No metadata fields to display."))</div>
            } else {
                <div class="table-wrap">
                    <table class="ftable metadata-table">
                        <thead>
                            <tr>
                                <th>(language.text("来源", "Source"))</th>
                                <th>(language.text("字段", "Field"))</th>
                                <th>(language.text("出现", "Occurrence"))</th>
                                <th>(language.text("值", "Value"))</th>
                                <th>(language.text("说明", "Interpretation"))</th>
                            </tr>
                        </thead>
                        <tbody>
                            for field in result.fields {
                                <tr>
                                    <td>(field.source.label(language))</td>
                                    <td class="kind"><code>(field.name)</code></td>
                                    <td class="num">(format!("#{}", field.occurrence))</td>
                                    <td class="metadata-value">(field.value)</td>
                                    <td class="val">(field.note)</td>
                                </tr>
                            }
                        </tbody>
                    </table>
                </div>
            }
        }
    })
}
