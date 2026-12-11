use std::env;

use serde_json::{Map, Value};
use topcoat::router::StatusCode;
use topcoat::{
    Result,
    router::{Body, response::Response, route},
};

use crate::i18n::Language;

const PUBLIC_URL_ENV: &str = "GRPC_TOOLSET_PUBLIC_URL";

pub struct PageMeta {
    pub title_zh: &'static str,
    pub title_en: &'static str,
    pub description_zh: &'static str,
    pub description_en: &'static str,
}

impl PageMeta {
    pub const fn title(&self, language: Language) -> &'static str {
        language.text(self.title_zh, self.title_en)
    }

    pub const fn description(&self, language: Language) -> &'static str {
        language.text(self.description_zh, self.description_en)
    }
}

pub fn page_meta(path: &str) -> PageMeta {
    match path {
        "/wire" => PageMeta {
            title_zh: "无 Schema protobuf 解码器 | gRPC Toolset",
            title_en: "Schema-free protobuf decoder | gRPC Toolset",
            description_zh: "服务端或浏览器本地解析无 Schema 的 protobuf 消息，也可按原始线格式字段和帧比较载荷。",
            description_en: "Inspect schema-free protobuf locally in your browser or on the server, and compare payloads by frame, field path, occurrence and raw wire bytes.",
        },
        "/schema" => PageMeta {
            title_zh: "Protobuf Schema 编解码器 | gRPC Toolset",
            title_en: "Protobuf schema codec | gRPC Toolset",
            description_zh: "在线编解码 protobuf 与 JSON，或比较两版 .proto 的字段号、wire 类型、JSON 名和枚举变化风险。",
            description_en: "Encode/decode protobuf and JSON, or compare field numbers, wire kinds, JSON names and enum risks between .proto versions.",
        },
        "/metadata" => PageMeta {
            title_zh: "gRPC 状态与 Metadata 检查器 | gRPC Toolset",
            title_en: "gRPC status and metadata inspector | gRPC Toolset",
            description_zh: "粘贴响应 Headers 与 Trailers，区分 HTTP 状态和 grpc-status，解码 grpc-message，并默认隐藏敏感 Metadata。",
            description_en: "Inspect pasted response headers and trailers, distinguish HTTP status from grpc-status, decode grpc-message, and redact sensitive metadata by default.",
        },
        "/privacy" => PageMeta {
            title_zh: "数据处理说明 | gRPC Toolset",
            title_en: "Data processing guide | gRPC Toolset",
            description_zh: "了解 gRPC Toolset 如何处理载荷、.proto 源码和 JSON，以及公开部署的日志边界与自托管方式。",
            description_en: "Learn how gRPC Toolset handles payloads, .proto source, and JSON, plus logging boundaries and self-hosting guidance.",
        },
        _ => PageMeta {
            title_zh: "gRPC / protobuf 消息调试工具 | gRPC Toolset",
            title_en: "gRPC / protobuf message debugger | gRPC Toolset",
            description_zh: "面向开发者的 gRPC 和 protobuf 在线调试工具，支持无 Schema 线格式分析与基于 .proto 的动态编解码。",
            description_en: "A developer tool for debugging gRPC and protobuf messages with schema-free wire inspection and dynamic .proto serialization.",
        },
    }
}

pub fn public_origin() -> Option<String> {
    env::var(PUBLIC_URL_ENV)
        .ok()
        .map(|value| value.trim_end_matches('/').to_owned())
        .filter(|value| !value.is_empty())
}

pub fn localized_url(path: &str, language: Language) -> String {
    let relative = format!("{path}?lang={}", language.code());
    public_origin().map_or(relative.clone(), |origin| format!("{origin}{relative}"))
}

pub fn canonical_url(path: &str, language: Language) -> Option<String> {
    public_origin().map(|origin| format!("{origin}{path}?lang={}", language.code()))
}

pub fn json_ld(path: &str, language: Language) -> String {
    let meta = page_meta(path);
    let mut data = Map::from_iter([
        (
            "@context".to_owned(),
            Value::String("https://schema.org".to_owned()),
        ),
        (
            "@type".to_owned(),
            Value::String("WebApplication".to_owned()),
        ),
        ("name".to_owned(), Value::String("gRPC Toolset".to_owned())),
        (
            "applicationCategory".to_owned(),
            Value::String("DeveloperApplication".to_owned()),
        ),
        (
            "operatingSystem".to_owned(),
            Value::String("Web".to_owned()),
        ),
        ("isAccessibleForFree".to_owned(), Value::Bool(true)),
        (
            "inLanguage".to_owned(),
            Value::String(language.html_lang().to_owned()),
        ),
        (
            "description".to_owned(),
            Value::String(meta.description(language).to_owned()),
        ),
    ]);

    if let Some(url) = canonical_url(path, language) {
        data.insert("url".to_owned(), Value::String(url));
    }

    serde_json::to_string(&Value::Object(data)).expect("static SEO JSON-LD should serialize")
}

fn response(content_type: &'static str, body: String) -> Response {
    response_with_status(StatusCode::OK, content_type, body)
}

fn response_with_status(status: StatusCode, content_type: &'static str, body: String) -> Response {
    Response::builder()
        .status(status)
        .header("Content-Type", content_type)
        .header("Cache-Control", "public, max-age=3600")
        .body(Body::from(body))
        .expect("SEO response should be valid")
}

#[route(GET "/robots.txt")]
async fn robots_txt() -> Result<Response> {
    let sitemap = public_origin()
        .map(|origin| format!("\nSitemap: {origin}/sitemap.xml"))
        .unwrap_or_default();
    let body = format!("User-agent: *\nAllow: /\nDisallow: /_topcoat/{sitemap}\n");
    Ok(response("text/plain; charset=utf-8", body))
}

#[route(GET "/sitemap.xml")]
async fn sitemap_xml() -> Result<Response> {
    let Some(origin) = public_origin() else {
        return Ok(response_with_status(
            StatusCode::SERVICE_UNAVAILABLE,
            "text/plain; charset=utf-8",
            format!("Set {PUBLIC_URL_ENV} before serving sitemap.xml.\n"),
        ));
    };
    let pages = ["/", "/wire", "/schema", "/privacy"];
    let body = sitemap_document(&pages, &origin);
    Ok(response("application/xml; charset=utf-8", body))
}

#[route(GET "/llms.txt")]
async fn llms_txt() -> Result<Response> {
    let body = llms_document();
    Ok(response("text/plain; charset=utf-8", body))
}

fn sitemap_document(pages: &[&str], origin: &str) -> String {
    let mut body = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\" xmlns:xhtml=\"http://www.w3.org/1999/xhtml\">\n",
    );

    for path in pages {
        let zh = xml_escape(&format!("{origin}{path}?lang={}", Language::Chinese.code()));
        let en = xml_escape(&format!("{origin}{path}?lang={}", Language::English.code()));
        body.push_str(&format!(
            "  <url>\n    <loc>{zh}</loc>\n    <xhtml:link rel=\"alternate\" hreflang=\"zh-CN\" href=\"{zh}\" />\n    <xhtml:link rel=\"alternate\" hreflang=\"en\" href=\"{en}\" />\n  </url>\n"
        ));
    }

    body.push_str("</urlset>\n");
    body
}

fn llms_document() -> String {
    let origin = public_origin();
    let link = |path: &str, language: Language| match origin.as_deref() {
        Some(origin) => format!("{origin}{path}?lang={}", language.code()),
        None => format!("{path}?lang={}", language.code()),
    };

    format!(
        "# gRPC Toolset\n\n> A server-rendered developer tool for inspecting gRPC and protobuf messages.\n\n## Purpose\n\nUse this site to inspect protobuf wire data without a schema, inspect pasted gRPC-Web Binary/Text response bodies, or compile up to four `.proto` files / import a binary FileDescriptorSet in memory and convert between protobuf bytes and JSON.\n\n## Pages\n\n- [Overview]({overview}) - protobuf wire types, gRPC framing, and tool capabilities.\n- [Schema-free decoder]({wire}) - heuristic wire-format inspection for hex or base64 payloads.\n- [Schema codec]({schema}) - schema-aware protobuf and JSON serialization.\n\n## Languages\n\n- English: {overview_en}\n- Chinese: {overview_zh}\n\n## Important limitations\n\n- Schema-free results are heuristic candidate interpretations, not authoritative type inference.\n- gRPC-Web inspection accepts pasted Binary/Text bodies, displays trailer names and value lengths only, and never calls a service.\n- Compressed gRPC frames are decompressed only when gzip is explicitly selected; other encodings are not supported.\n- FileDescriptorSet inputs must include their dependencies; schemas are not fetched from remote registries.\n- Schema compilation runs in memory and does not require `protoc`.\n\n## Technical facts\n\n- The application is server-rendered with Rust and Topcoat.\n- The runtime endpoint body limit is 32 MiB.\n",
        overview = link("/", Language::English),
        wire = link("/wire", Language::English),
        schema = link("/schema", Language::English),
        overview_en = link("/", Language::English),
        overview_zh = link("/", Language::Chinese),
    )
}

fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\'', "&apos;")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::field_reassign_with_default)]

    use super::*;

    #[test]
    fn sitemap_lists_bilingual_pages() {
        let sitemap = sitemap_document(&["/", "/wire"], "https://example.com");

        assert!(sitemap.contains("?lang=zh"));
        assert!(sitemap.contains("?lang=en"));
        assert!(sitemap.contains("hreflang=\"zh-CN\""));
        assert!(sitemap.contains("hreflang=\"en\""));
    }

    #[test]
    fn json_ld_describes_the_current_page() {
        let json = json_ld("/wire", Language::English);

        assert!(json.contains("WebApplication"));
        assert!(json.contains("Inspect schema-free protobuf"));
        assert!(json.contains("\"inLanguage\":\"en\""));
    }

    #[test]
    fn privacy_page_is_localized_and_listed() {
        let meta = page_meta("/privacy");
        assert_eq!(meta.title(Language::Chinese), "数据处理说明 | gRPC Toolset");
        assert_eq!(
            meta.title(Language::English),
            "Data processing guide | gRPC Toolset"
        );

        let sitemap = sitemap_document(&["/privacy"], "https://example.com");
        assert!(sitemap.contains("https://example.com/privacy?lang=zh"));
        assert!(sitemap.contains("https://example.com/privacy?lang=en"));
    }
}
