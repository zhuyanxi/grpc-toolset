//! 站点外壳：顶栏、导航与页面骨架。

use topcoat::{
    Result,
    context::Cx,
    router::{Slot, layout, request::uri},
    view::{View, component, view},
};

use crate::i18n::{Language, language_from_request, language_href};

const NAV: [(&str, &str, &str); 3] = [
    ("/", "概览", "Overview"),
    ("/wire", "无 Schema 解析", "Wire Decoder"),
    ("/schema", "Schema 编解码", "Schema Codec"),
];

const FOOTER_NOTE_ZH: &str = "无 schema 解析基于线格式启发式推断，结果仅供参考；有 schema 路径由 protox + prost-reflect 动态编译，无需 protoc。";
const FOOTER_NOTE_EN: &str = "Schema-free parsing uses wire-format heuristics; results are for reference. Schema mode uses protox + prost-reflect dynamic compilation without protoc.";

#[cfg(feature = "icp")]
const ICP_NUMBER: &str = env!("GRPC_TOOLSET_ICP_NUMBER");

/// 根布局：所有页面共享的文档骨架与导航。
#[layout("/")]
async fn root(cx: &Cx, slot: Slot<'_>) -> Result<impl View> {
    let current = uri(cx).path().to_owned();
    let language = language_from_request(cx);

    Ok(view! {
        <!DOCTYPE html>
        <html lang=(language.html_lang())>
            <head>
                <meta charset="utf-8">
                <meta name="viewport" content="width=device-width, initial-scale=1">
                <meta name="color-scheme" content="dark">
                <title>(language.text("gRPC Toolset · 消息调试与处理", "gRPC Toolset · Message Workbench"))</title>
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
                    <nav class="nav">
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

                site_footer(language: language)
            </body>
        </html>
    })
}

#[cfg(feature = "icp")]
#[component]
async fn site_footer(language: Language) -> Result<impl View> {
    Ok(view! {
        <footer class="foot">
            <div class="foot-note">(language.text(FOOTER_NOTE_ZH, FOOTER_NOTE_EN))</div>
            <div class="foot-icp">
                <a href="https://beian.miit.gov.cn/" target="_blank" rel="noopener noreferrer">(ICP_NUMBER)</a>
            </div>
        </footer>
    })
}

#[cfg(not(feature = "icp"))]
#[component]
async fn site_footer(language: Language) -> Result<impl View> {
    Ok(view! {
        <footer class="foot">
            <div class="foot-note">(language.text(FOOTER_NOTE_ZH, FOOTER_NOTE_EN))</div>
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
