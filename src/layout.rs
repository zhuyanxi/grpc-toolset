//! 站点外壳：顶栏、导航与页面骨架。

use topcoat::{
    Result,
    context::Cx,
    router::{Slot, layout, request::uri},
    view::{View, component, view},
};

const NAV: [(&str, &str); 3] = [
    ("/", "概览"),
    ("/wire", "无 Schema 解析"),
    ("/schema", "Schema 编解码"),
];

const FOOTER_NOTE: &str = "无 schema 解析基于线格式启发式推断，结果仅供参考；有 schema 路径由 protox + prost-reflect 动态编译，无需 protoc。";

/// 根布局：所有页面共享的文档骨架与导航。
#[layout("/")]
async fn root(cx: &Cx, slot: Slot<'_>) -> Result<impl View> {
    let current = uri(cx).path().to_owned();

    Ok(view! {
        <!DOCTYPE html>
        <html lang="zh-CN">
            <head>
                <meta charset="utf-8">
                <meta name="viewport" content="width=device-width, initial-scale=1">
                <meta name="color-scheme" content="dark">
                <title>"gRPC Toolset · 消息调试与处理"</title>
                <link rel="stylesheet" href="/app.css">
                topcoat::dev::script()
                topcoat::runtime::script()
            </head>
            <body>
                <header class="topbar">
                    <div class="brand">
                        <span class="brand-mark">"gRPC"</span>
                        <span>"Toolset"</span>
                        <span class="brand-sub">"wire inspector"</span>
                    </div>
                    <nav class="nav">
                        for (href, label) in NAV {
                            nav_link(href: href, label: label, current: &current)
                        }
                    </nav>
                    <div class="topbar-tail">"proto3 · wire format"</div>
                </header>

                <main class="shell">(slot)</main>

                site_footer()
            </body>
        </html>
    })
}

#[cfg(feature = "icp")]
#[component]
async fn site_footer() -> Result<impl View> {
    Ok(view! {
        <footer class="foot">
            <div class="foot-note">(FOOTER_NOTE)</div>
            <div class="foot-icp">
                <a href="https://beian.miit.gov.cn/" target="_blank" rel="noopener noreferrer">"蜀ICP备2026053023号"</a>
            </div>
        </footer>
    })
}

#[cfg(not(feature = "icp"))]
#[component]
async fn site_footer() -> Result<impl View> {
    Ok(view! {
        <footer class="foot">
            <div class="foot-note">(FOOTER_NOTE)</div>
        </footer>
    })
}

#[component]
async fn nav_link(href: &str, label: &str, current: &str) -> Result<impl View> {
    let active = current == href || (href != "/" && current.starts_with(href));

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
