//! 站点外壳：顶栏、导航与页面骨架。

use std::env;

use topcoat::{
    Result,
    context::Cx,
    router::{Slot, layout, request::uri},
    runtime::{Event, signal},
    view::{View, component, view},
};

use crate::i18n::{Language, language_from_request, language_href};
use crate::seo::{canonical_url, json_ld, localized_url, page_meta};

// 访问监控页（/monitor）刻意不列入导航：仅供手动输入路由查看。
const NAV: [(&str, &str, &str); 4] = [
    ("/", "概览", "Overview"),
    ("/wire", "无 Schema 解析", "Wire Decoder"),
    ("/schema", "Schema 编解码", "Schema Codec"),
    ("/metadata", "状态与 Metadata", "Status & Metadata"),
];

const FOOTER_NOTE_ZH: &str = "无 schema 解析基于线格式启发式推断，结果仅供参考；有 schema 路径由 protox + prost-reflect 动态编译，无需 protoc。";
const FOOTER_NOTE_EN: &str = "Schema-free parsing uses wire-format heuristics; results are for reference. Schema mode uses protox + prost-reflect dynamic compilation without protoc.";
const LOCAL_WIRE_CLIENT_SCRIPT: &str = include_str!("local_wire_client.js");
const RPC_STREAM_CLIENT_SCRIPT: &str = include_str!("rpc_stream_client.js");
const INTERACTION_SCRIPT: &str = r#"
(() => {
    const setStatus = (button, message, success) => {
        const statusId = button.getAttribute('data-copy-status');
        const status = statusId ? document.getElementById(statusId) : null;
        if (!status) return;
        status.textContent = message;
        status.classList.toggle('copy-status-ok', success);
        status.classList.toggle('copy-status-error', !success);
    };

    const fallbackCopy = (value) => {
        const area = document.createElement('textarea');
        area.value = value;
        area.setAttribute('readonly', '');
        area.style.position = 'fixed';
        area.style.opacity = '0';
        document.body.appendChild(area);
        area.select();
        let copied = false;
        try { copied = document.execCommand('copy'); } finally { area.remove(); }
        return copied;
    };

    const copyValue = async (button) => {
        const targetId = button.getAttribute('data-copy-target');
        const target = targetId ? document.getElementById(targetId) : null;
        const value = target ? target.textContent || '' : '';
        const empty = button.getAttribute('data-copy-empty') || 'Nothing to copy';
        if (!value.trim()) {
            setStatus(button, empty, false);
            return;
        }

        try {
            if (navigator.clipboard && window.isSecureContext) {
                await navigator.clipboard.writeText(value);
            } else if (!fallbackCopy(value)) {
                throw new Error('Clipboard unavailable');
            }
            setStatus(button, button.getAttribute('data-copy-success') || 'Copied', true);
        } catch (_) {
            setStatus(button, button.getAttribute('data-copy-failure') || 'Copy failed', false);
        }
    };

    const setExportStatus = (button, message, success) => {
        const statusId = button.getAttribute('data-export-status');
        const status = statusId ? document.getElementById(statusId) : null;
        if (!status) return;
        status.textContent = message;
        status.classList.toggle('copy-status-ok', success);
        status.classList.toggle('copy-status-error', !success);
    };

    const fieldRows = (container) => {
        const tables = [...container.querySelectorAll('.desktop-fields table')];
        return tables.map((table) => {
            const columns = [...table.querySelectorAll('thead th')]
                .map((cell) => (cell.textContent || '').trim());
            const frame = table.closest('[data-export-frame-index]');
            const rows = [...table.querySelectorAll('tbody tr')].map((row) => {
                const values = [...row.querySelectorAll('td')];
                return Object.fromEntries(values.map((cell, index) => [
                    columns[index] || `column_${index + 1}`,
                    (cell.textContent || '').trim(),
                ]));
            });
            return {
                frameIndex: frame ? Number(frame.dataset.exportFrameIndex) : null,
                frameOffset: frame ? Number(frame.dataset.exportFrameOffset) : null,
                columns,
                rows,
            };
        });
    };

    const exportValue = (button) => {
        const targetId = button.getAttribute('data-export-target');
        const target = targetId ? document.getElementById(targetId) : null;
        if (!target) return '';

        if (button.getAttribute('data-export-format') === 'fields-json') {
            const tables = fieldRows(target);
            const rows = tables.flatMap((table) => table.rows.map((row) => ({
                ...(table.frameIndex === null ? {} : {
                    frameIndex: table.frameIndex,
                    frameOffset: table.frameOffset,
                }),
                ...row,
            })));
            if (button.getAttribute('data-export-complete') === 'true') {
                return JSON.stringify(rows, null, 2);
            }
            return JSON.stringify({
                complete: false,
                reason: button.getAttribute('data-export-reason') || '',
                processedRows: rows.length,
                tables,
            }, null, 2);
        }

        return target.textContent || '';
    };

    const downloadValue = (button) => {
        if (button.disabled) return;
        const value = exportValue(button);
        const empty = button.getAttribute('data-export-empty') || 'No result to export';
        if (!value.trim()) {
            setExportStatus(button, empty, false);
            return;
        }

        try {
            const blob = new Blob([value], {
                type: button.getAttribute('data-export-mime') || 'text/plain;charset=utf-8',
            });
            const url = URL.createObjectURL(blob);
            const link = document.createElement('a');
            link.href = url;
            link.download = button.getAttribute('data-export-filename') || 'grpc-toolset-export.txt';
            document.body.appendChild(link);
            link.click();
            link.remove();
            window.setTimeout(() => URL.revokeObjectURL(url), 0);
            setExportStatus(button, button.getAttribute('data-export-success') || 'Downloaded', true);
        } catch (_) {
            setExportStatus(button, button.getAttribute('data-export-failure') || 'Download failed', false);
        }
    };

    const setFileStatus = (input, message, success) => {
        const statusId = input.getAttribute('data-descriptor-status');
        const status = statusId ? document.getElementById(statusId) : null;
        if (!status) return;
        status.textContent = message;
        status.classList.toggle('copy-status-ok', success);
        status.classList.toggle('copy-status-error', !success);
    };

    document.addEventListener('change', async (event) => {
        const target = event.target instanceof Element ? event.target : null;
        const input = target ? target.closest('[data-descriptor-set-file]') : null;
        if (!input) return;

        const file = input.files?.[0];
        const textareaId = input.getAttribute('data-descriptor-target');
        const textarea = textareaId ? document.getElementById(textareaId) : null;
        if (!file || !textarea) return;

        const maxBytes = Number(input.getAttribute('data-descriptor-max-bytes') || 0);
        const clearDraft = () => {
            textarea.value = '';
            textarea.dispatchEvent(new Event('input', { bubbles: true }));
        };
        if (maxBytes > 0 && file.size > maxBytes) {
            clearDraft();
            setFileStatus(input, input.getAttribute('data-descriptor-too-large') || 'File is too large', false);
            return;
        }

        try {
            const dataUrl = await new Promise((resolve, reject) => {
                const reader = new FileReader();
                reader.onload = () => resolve(reader.result);
                reader.onerror = () => reject(new Error('File read failed'));
                reader.readAsDataURL(file);
            });
            const encoded = String(dataUrl || '');
            const separator = encoded.indexOf(',');
            if (separator < 0) throw new Error('Invalid file data URL');
            textarea.value = encoded.slice(separator + 1);
            textarea.dispatchEvent(new Event('input', { bubbles: true }));
            setFileStatus(input, input.getAttribute('data-descriptor-ready') || 'File read locally', true);
        } catch (_) {
            clearDraft();
            setFileStatus(input, input.getAttribute('data-descriptor-failure') || 'File could not be read', false);
        }
    });

    document.addEventListener('click', (event) => {
        const target = event.target instanceof Element ? event.target : null;
        const exportButton = target ? target.closest('[data-export-target]') : null;
        if (exportButton) {
            event.preventDefault();
            downloadValue(exportButton);
            return;
        }
        const button = target ? target.closest('[data-copy-target]') : null;
        if (!button) return;
        event.preventDefault();
        void copyValue(button);
    });

    document.addEventListener('keydown', (event) => {
        if (event.key !== 'Enter' || (!event.metaKey && !event.ctrlKey)) return;
        const target = event.target instanceof Element ? event.target : null;
        if (!target || !target.matches('textarea, input')) return;
        const submitId = target.getAttribute('data-submit-target');
        const submit = submitId ? document.getElementById(submitId) : null;
        if (!submit) return;
        event.preventDefault();
        submit.click();
    });
})();
"#;

/// 根布局：所有页面共享的文档骨架与导航。
#[layout("/")]
async fn root(cx: &Cx, slot: Slot<'_>) -> Result<impl View> {
    let current = uri(cx).path().to_owned();
    let language = language_from_request(cx);
    let menu_open = signal(cx, || false);
    let icp_number = env::var("GRPC_TOOLSET_ICP_NUMBER")
        .ok()
        .filter(|value| !value.trim().is_empty());
    let meta = page_meta(&current);
    // 监控页不进索引：它不在导航和 sitemap 里，也不该被搜索引擎收录。
    let robots = if current == "/monitor" {
        "noindex,nofollow"
    } else {
        "index,follow"
    };
    let canonical = canonical_url(&current, language);
    let chinese_url = localized_url(&current, Language::Chinese);
    let english_url = localized_url(&current, Language::English);
    let json_ld = json_ld(&current, language);

    Ok(view! {
        <!DOCTYPE html>
        <html lang=(language.html_lang())>
            <head>
                <meta charset="utf-8">
                <meta name="viewport" content="width=device-width, initial-scale=1">
                <meta name="color-scheme" content="dark">
                <meta name="theme-color" content="#0a0d13">
                <title>(meta.title(language))</title>
                <meta name="description" content=(meta.description(language))>
                <link rel="icon" href="/favicon.svg" type="image/svg+xml">
                <meta name="robots" content=(robots)>
                <meta property="og:type" content="website">
                <meta property="og:site_name" content="gRPC Toolset">
                <meta property="og:title" content=(meta.title(language))>
                <meta property="og:description" content=(meta.description(language))>
                <meta property="og:locale" content=(language.html_lang())>
                <meta name="twitter:card" content="summary">
                if let Some(canonical) = canonical {
                    <link rel="canonical" href=(canonical)>
                }
                <link rel="alternate" hreflang="zh-CN" href=(chinese_url)>
                <link rel="alternate" hreflang="en" href=(english_url.clone())>
                <link rel="alternate" hreflang="x-default" href=(english_url)>
                <script type="application/ld+json">(topcoat::view::Unescaped::new_unchecked(json_ld))</script>
                <link rel="stylesheet" href="/app.css">
                topcoat::dev::script()
                topcoat::runtime::script()
            </head>
            <body>
                <header class="topbar">
                    <div class="brand">
                        <span class="brand-mark">"gRPC"</span>
                        <span>"Toolset"</span>
                        <span class="brand-sub">(language.text("线格式检查器", "wire inspector"))</span>
                    </div>
                    <button
                        class="nav-menu-toggle"
                        type="button"
                        aria-controls="primary-nav"
                        aria-expanded=(if menu_open.get() { "true" } else { "false" })
                        aria-label=(language.text("打开工具菜单", "Open tools menu"))
                        @click=$(|_e| menu_open.set(!menu_open.get()))
                        @keydown=$(|e: Event| {
                            if e.key == "Escape" {
                                e.prevent_default();
                                menu_open.set(false);
                            }
                        })
                    >
                        <span class="menu-icon" aria-hidden="true">"☰"</span>
                        <span>(language.text("工具", "Tools"))</span>
                    </button>
                    if menu_open.get() {
                        <button
                            class="nav-backdrop"
                            type="button"
                            aria-label=(language.text("关闭工具菜单", "Close tools menu"))
                            @click=$(|_e| menu_open.set(false))
                        ></button>
                    }
                    <nav
                        id="primary-nav"
                        class=(if menu_open.get() { "nav is-open" } else { "nav" })
                        aria-label=(language.text("主要工具", "Primary tools"))
                        @keydown=$(|e: Event| {
                            if e.key == "Escape" {
                                e.prevent_default();
                                e.stop_propagation();
                                menu_open.set(false);
                            }
                        })
                    >
                        for (href, chinese, english) in NAV {
                            nav_link(
                                path: href,
                                label: language.text(chinese, english),
                                current: &current,
                                language: language,
                            )
                        }
                    </nav>
                    <div class="topbar-tail">(language.text("proto3 · 线格式", "proto3 · wire format"))</div>
                    language_switcher(path: &current, language: language)
                </header>

                <main class="shell">(slot)</main>

                site_footer(language: language, icp_number: icp_number)
                <script>(topcoat::view::Unescaped::new_unchecked(INTERACTION_SCRIPT))</script>
                <script>(topcoat::view::Unescaped::new_unchecked(LOCAL_WIRE_CLIENT_SCRIPT))</script>
                <script>(topcoat::view::Unescaped::new_unchecked(RPC_STREAM_CLIENT_SCRIPT))</script>
            </body>
        </html>
    })
}

#[component]
async fn site_footer(language: Language, icp_number: Option<String>) -> Result<impl View> {
    let privacy_href = language_href("/privacy", language);

    Ok(view! {
        <footer class="foot">
            <div class="foot-note">(language.text(FOOTER_NOTE_ZH, FOOTER_NOTE_EN))</div>
            <div class="foot-links">
                <a href=(privacy_href)>(language.text("数据处理说明", "Data processing"))</a>
            </div>
            if let Some(icp_number) = icp_number {
                <div class="foot-icp">
                    <a href="https://beian.miit.gov.cn/" target="_blank" rel="noopener noreferrer">(icp_number)</a>
                </div>
            }
        </footer>
    })
}

#[component]
async fn language_switcher(path: &str, language: Language) -> Result<impl View> {
    let chinese = language_href(path, Language::Chinese);
    let english = language_href(path, Language::English);

    Ok(view! {
        <div class="language-switcher" aria-label=(language.text("语言", "Language"))>
            <a
                href=(chinese)
                class=(if language == Language::Chinese { "is-active" } else { "" })
                hreflang="zh-CN"
            >
                "中文"
            </a>
            <span aria-hidden="true">"/"</span>
            <a
                href=(english)
                class=(if language == Language::English { "is-active" } else { "" })
                hreflang="en"
            >
                "English"
            </a>
        </div>
    })
}

#[component]
async fn nav_link(path: &str, label: &str, current: &str, language: Language) -> Result<impl View> {
    let active = current == path || (path != "/" && current.starts_with(path));
    let href = language_href(path, language);

    Ok(view! {
        <a
            href=(href)
            class=(if active { "navlink is-active" } else { "navlink" })
            if active {
                aria-current="page"
            }
        >
            (label)
        </a>
    })
}
