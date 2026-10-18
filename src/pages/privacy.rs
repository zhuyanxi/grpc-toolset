//! 数据处理与隐私说明页。

use topcoat::{
    Result,
    context::Cx,
    router::page,
    view::{View, view},
};

use crate::i18n::language_from_request;

#[page("/privacy")]
async fn privacy_page(cx: &Cx) -> Result<impl View> {
    let language = language_from_request(cx);

    Ok(view! {
        <div class="page-head">
            <h1 class="page-title">(language.text("数据处理说明", "Data processing guide"))</h1>
            <p class="page-sub">
                (language.text(
                    "这份说明解释 gRPC Toolset 如何处理你提交的载荷、.proto 源码和 JSON，以及部署者必须遵守的日志边界。",
                    "This guide explains how gRPC Toolset handles submitted payloads, .proto source, and JSON, and the logging boundaries required of operators."
                ))
            </p>
        </div>

        <div class="stack">
            <section class="panel">
                <div class="panel-head">
                    <h2 class="panel-title">(language.text("应用行为", "Application behavior"))</h2>
                    <span class="panel-tag">"processing"</span>
                </div>
                <div class="panel-body">
                    <ul class="privacy-list">
                        <li>(language.text("服务端模式下，点击解析、检查 Metadata、应用 Schema、反序列化、序列化或比较版本后，相关输入才会通过 Topcoat runtime 发送到服务端；wire 页本地模式的粘贴载荷和用户显式选择的 PCAP/PCAPNG 只在浏览器 Worker 中处理，不发送文件或解析结果，也不写入 URL、日志或持久化存储。抓包仅支持明文 h2c prior-knowledge；TLS 不解密、压缩 gRPC 消息不解析。页面和 WASM 代码仍需联网加载，本地模式不支持离线使用。", "In server mode, inputs are sent through the Topcoat runtime only after Decode, Inspect metadata, Apply schema, Deserialize, Serialize, or Compare versions is submitted. Wire local mode processes pasted payloads and explicitly selected PCAP/PCAPNG files only in a browser worker; it sends no file or parsed result and writes none to URLs, logs, or persistent storage. Capture import supports cleartext h2c prior-knowledge only; TLS is not decrypted and compressed gRPC messages are not decoded. The page and WASM code still load over the network; local mode is not offline."))</li>
                        <li>(language.text("Schema 页的 unary 和服务端流式 RPC 只有在部署方配置有效 allowlist 后才可用，并且需要用户逐次点击发送/开始。请求会经本站转发到固定目标；流式响应逐条返回，取消或离开页面会关闭上游流。token、请求和响应不会进入 URL、应用历史或持久化存储。", "Schema unary and server-streaming RPC are available only with a valid deployment allowlist and require an explicit Send/Start action each time. Requests pass through this server to a fixed target; stream responses arrive incrementally, and canceling or leaving the page closes the upstream stream. Tokens, requests, and responses are not put in URLs, application history, or persistent storage."))</li>
                        <li>(language.text("当前应用没有账号、历史记录、团队空间或服务端文件存储功能；应用代码不会把载荷、Schema、JSON 或解析结果写入持久化存储。", "The application has no accounts, history, team workspace, or server-side file storage. The application code does not write payloads, schemas, JSON, or decoded results to persistent storage."))</li>
                        <li>(language.text("请求正文会在处理期间存在于服务端运行时内存中；这不等于部署环境不会产生日志或备份，因此请同时阅读下面的部署日志边界。", "Request bodies exist in server runtime memory while being processed. That does not guarantee that a deployment has no logs or backups, so also review the deployment logging boundary below."))</li>
                    </ul>
                </div>
            </section>

            <section id="deployment-logging" class="panel">
                <div class="panel-head">
                    <h2 class="panel-title">(language.text("部署日志边界", "Deployment logging boundary"))</h2>
                    <span class="panel-tag">"logging"</span>
                </div>
                <div class="panel-body">
                    <p>(language.text("应用本身不应记录消息正文。部署者仍需分别检查 Rust 进程、反向代理、CDN/WAF、错误上报、trace 和分析服务，关闭请求体、表单信号和调试输出采集。", "The application must not log message contents. Operators must still inspect the Rust process, reverse proxy, CDN/WAF, error reporting, tracing, and analytics services, and disable request-body, form-signal, and debug-output capture."))</p>
                    <p>(language.text("禁止记录或采集：原始请求正文、.proto 源码、JSON 正文、RPC authorization metadata、流式消息和远端 trailer/status 文本、解码字段值、hexdump、hex/base64 输出、复制内容，以及包含用户输入的 query 参数。", "Do not log or capture: raw request bodies, .proto source, JSON contents, RPC authorization metadata, stream messages, remote trailer/status text, decoded field values, hexdumps, hex/base64 output, clipboard contents, or query parameters containing user input."))</p>
                    <p>(language.text("运维指标只应使用状态码、耗时、请求大小分桶、受控错误类别等低基数元数据；保留期限和访问权限由部署者在日志策略中明确。", "Operational metrics should use only low-cardinality metadata such as status, duration, request-size buckets, and controlled error categories; operators must define retention and access permissions in their logging policy."))</p>
                    <p><a href="#deployment-logging">(language.text("查看本页的部署检查范围", "Review the deployment scope on this page"))</a></p>
                </div>
            </section>

            <section class="panel">
                <div class="panel-head">
                    <h2 class="panel-title">(language.text("提交者责任", "Your responsibility"))</h2>
                    <span class="panel-tag">"redact"</span>
                </div>
                <div class="panel-body">
                    <ul class="privacy-list">
                        <li>(language.text("不要提交 API key、访问令牌、密码、私钥、Cookie、PII、客户数据或未脱敏的生产流量。", "Do not submit API keys, access tokens, passwords, private keys, cookies, PII, customer data, or unsanitized production traffic."))</li>
                        <li>(language.text("提交前请替换身份标识、域名、邮箱、令牌和业务字段；确认载荷与 Schema 已符合你所在组织的处理政策。", "Before submitting, replace identifiers, domains, email addresses, tokens, and business fields; confirm that the payload and schema comply with your organization's handling policy."))</li>
                        <li>(language.text("如果数据不能发送到第三方服务，请在本地运行或自行部署，而不是依赖公开站点的隐私假设。", "If data must not be sent to a third-party service, run the tool locally or deploy it yourself instead of relying on assumptions about a public instance."))</li>
                    </ul>
                </div>
            </section>

            <section class="panel">
                <div class="panel-head">
                    <h2 class="panel-title">(language.text("本地运行与自托管", "Local run and self-hosting"))</h2>
                    <span class="panel-tag">"self-host"</span>
                </div>
                <div class="panel-body">
                    <p>(language.text("本地运行不会改变工具的服务端渲染模型，但可以让数据留在你控制的环境中。生产部署应使用 HTTPS、反向代理和不记录请求正文的日志配置。", "Local execution does not change the server-rendered model, but it keeps data inside an environment you control. Production deployments should use HTTPS, a reverse proxy, and logging configured not to record request bodies."))</p>
                    <pre class="dump">(language.text("cargo run\n\n# 监听所有网卡并指定端口\nHOST=0.0.0.0 PORT=8080 cargo run", "cargo run\n\n# Listen on all interfaces with an explicit port\nHOST=0.0.0.0 PORT=8080 cargo run"))</pre>
                    <p class="hint">(language.text("部署公网域名时还应设置 GRPC_TOOLSET_PUBLIC_URL；完整运行和容器说明见 README。", "For a public deployment, also set GRPC_TOOLSET_PUBLIC_URL; see the README for complete runtime and container guidance."))</p>
                </div>
            </section>
        </div>
    })
}
