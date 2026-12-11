use serde::Deserialize;
use topcoat::{
    context::Cx,
    router::{
        Body, HeaderMap, RouteFuture, StatusCode, Uri, body_limit,
        request::{headers, uri},
        response::Response,
        to_bytes,
    },
};

use crate::{
    i18n::{Language, language_from_request},
    pb::{codec, limits::ResourceBudget, schema},
    rpc::{self, RpcCallError},
};

pub const ROUTE: &str = "/_grpc_toolset/rpc-stream";
pub const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct StreamRequest {
    target_id: String,
    method_full_name: String,
    descriptor_set_base64: String,
    json: String,
    bearer_token: String,
}

pub fn handle(cx: &Cx, body: Body) -> RouteFuture<'_> {
    Box::pin(async move {
        let language = language_from_request(cx);
        let request_headers = headers(cx);
        if !is_same_origin(request_headers, uri(cx)) {
            return Ok(error_response(
                StatusCode::FORBIDDEN,
                language.text(
                    "只接受同源的 RPC 流式请求。",
                    "Only same-origin RPC stream requests are accepted.",
                ),
                None,
            ));
        }
        if !is_json_content_type(request_headers) {
            return Ok(error_response(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                language.text(
                    "请求必须使用 application/json。",
                    "The request must use application/json.",
                ),
                None,
            ));
        }

        let body_bytes = match to_bytes(body, body_limit(cx)).await {
            Ok(bytes) => bytes,
            Err(_) => {
                return Ok(error_response(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    language.text("请求超过大小上限。", "The request exceeded its size limit."),
                    None,
                ));
            }
        };
        if body_bytes.len() > MAX_BODY_BYTES {
            return Ok(error_response(
                StatusCode::PAYLOAD_TOO_LARGE,
                language.text("请求超过大小上限。", "The request exceeded its size limit."),
                None,
            ));
        }
        let request = match serde_json::from_slice::<StreamRequest>(&body_bytes) {
            Ok(request) => request,
            Err(_) => {
                return Ok(error_response(
                    StatusCode::BAD_REQUEST,
                    language.text("RPC 流式请求无效。", "The RPC stream request is invalid."),
                    None,
                ));
            }
        };

        let mut budget = ResourceBudget::configured();
        let descriptor_bytes = match codec::decode_with_budget(
            &request.descriptor_set_base64,
            codec::Encoding::Base64,
            language,
            &mut budget,
        ) {
            Ok(bytes) => bytes,
            Err(_) => {
                return Ok(error_response(
                    StatusCode::BAD_REQUEST,
                    language.text(
                        "已应用的 Schema 无效或超过资源上限。",
                        "The applied schema is invalid or exceeded a resource limit.",
                    ),
                    None,
                ));
            }
        };
        let parsed_schema = match schema::compile_descriptor_set_with_budget(
            &descriptor_bytes,
            language,
            &mut budget,
        ) {
            Ok(schema) => schema,
            Err(_) => {
                return Ok(error_response(
                    StatusCode::BAD_REQUEST,
                    language.text(
                        "已应用的 Schema 无效或超过资源上限。",
                        "The applied schema is invalid or exceeded a resource limit.",
                    ),
                    None,
                ));
            }
        };

        let stream = match rpc::open_server_stream(
            &request.target_id,
            &request.method_full_name,
            &parsed_schema,
            &request.json,
            &request.bearer_token,
        )
        .await
        {
            Ok(stream) => stream,
            Err(error) => {
                let (status, message, grpc_code) = rpc_error(error, language);
                return Ok(error_response(status, &message, grpc_code));
            }
        };

        Ok(Response::builder()
            .status(StatusCode::OK)
            .header("Content-Type", "text/event-stream; charset=utf-8")
            .header("Cache-Control", "no-cache, no-store, no-transform")
            .header("X-Accel-Buffering", "no")
            .header("X-Content-Type-Options", "nosniff")
            .body(stream.into_sse_body())
            .expect("RPC stream response headers should be valid"))
    })
}

fn is_json_content_type(headers: &HeaderMap) -> bool {
    headers
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("application/json"))
}

fn is_same_origin(headers: &HeaderMap, request_uri: &Uri) -> bool {
    let Some(origin_value) = headers.get("origin").and_then(|value| value.to_str().ok()) else {
        return false;
    };
    let Ok(origin) = origin_value.parse::<Uri>() else {
        return false;
    };
    if !matches!(origin.scheme_str(), Some("http" | "https"))
        || origin
            .path_and_query()
            .is_some_and(|path| path.as_str() != "/")
    {
        return false;
    }
    let Some(origin_authority) = origin.authority().map(|authority| authority.as_str()) else {
        return false;
    };
    let request_authority = headers
        .get("host")
        .and_then(|value| value.to_str().ok())
        .or_else(|| request_uri.authority().map(|authority| authority.as_str()));
    let Some(request_authority) = request_authority else {
        return false;
    };
    let request_scheme = request_uri
        .scheme_str()
        .or_else(|| {
            headers
                .get("x-forwarded-proto")
                .and_then(|value| value.to_str().ok())
        })
        .unwrap_or("http");
    if !origin_authority.eq_ignore_ascii_case(request_authority)
        || !origin
            .scheme_str()
            .is_some_and(|scheme| scheme.eq_ignore_ascii_case(request_scheme))
    {
        return false;
    }
    !headers
        .get("sec-fetch-site")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case("cross-site"))
}

fn rpc_error(error: RpcCallError, language: Language) -> (StatusCode, String, Option<String>) {
    let (status, message, grpc_code) = match error {
        RpcCallError::Disabled => (
            StatusCode::SERVICE_UNAVAILABLE,
            language.text(
                "此部署未启用真实 RPC。",
                "Real RPC is disabled on this deployment.",
            ),
            None,
        ),
        RpcCallError::Configuration => (
            StatusCode::SERVICE_UNAVAILABLE,
            language.text(
                "部署方 RPC allowlist 配置无效。",
                "The deployment RPC allowlist is invalid.",
            ),
            None,
        ),
        RpcCallError::TargetUnavailable => (
            StatusCode::BAD_REQUEST,
            language.text(
                "所选目标不再位于部署方 allowlist 中。",
                "The selected target is no longer in the deployment allowlist.",
            ),
            None,
        ),
        RpcCallError::MethodNotAllowed => (
            StatusCode::FORBIDDEN,
            language.text(
                "部署方未允许调用此方法。",
                "The deployment does not allow this method.",
            ),
            None,
        ),
        RpcCallError::MethodUnavailable => (
            StatusCode::BAD_REQUEST,
            language.text(
                "当前 Schema 中找不到此方法。",
                "The current schema does not contain this method.",
            ),
            None,
        ),
        RpcCallError::NotServerStreaming => (
            StatusCode::BAD_REQUEST,
            language.text(
                "所选方法不是服务端流式 RPC。",
                "The selected method is not server-streaming.",
            ),
            None,
        ),
        RpcCallError::StreamingMethod => (
            StatusCode::BAD_REQUEST,
            language.text(
                "首期仅支持一请求、多响应的服务端流式 RPC。",
                "Only one-request, many-response server streaming is supported.",
            ),
            None,
        ),
        RpcCallError::RequestTooLarge => (
            StatusCode::PAYLOAD_TOO_LARGE,
            language.text("请求超过大小上限。", "The request exceeded its size limit."),
            None,
        ),
        RpcCallError::InvalidRequest => (
            StatusCode::BAD_REQUEST,
            language.text(
                "请求 JSON 无法按输入消息编码。",
                "Request JSON could not be encoded with the input message.",
            ),
            None,
        ),
        RpcCallError::InvalidCredential => (
            StatusCode::BAD_REQUEST,
            language.text(
                "Bearer token 格式无效。",
                "The Bearer token format is invalid.",
            ),
            None,
        ),
        RpcCallError::RateLimited => (
            StatusCode::TOO_MANY_REQUESTS,
            language.text(
                "此测试目标已达到调用频率上限，请稍后再试。",
                "This test target reached its call-rate limit; try again later.",
            ),
            None,
        ),
        RpcCallError::Busy => (
            StatusCode::TOO_MANY_REQUESTS,
            language.text("RPC 并发额度已满。", "The RPC concurrency limit is full."),
            None,
        ),
        RpcCallError::ConnectTimeout | RpcCallError::CallTimeout => (
            StatusCode::GATEWAY_TIMEOUT,
            language.text(
                "连接或打开 RPC 流超时。",
                "Connecting or opening the RPC stream timed out.",
            ),
            None,
        ),
        RpcCallError::ConnectFailed | RpcCallError::TlsFailure => (
            StatusCode::BAD_GATEWAY,
            language.text(
                "无法建立经过 TLS 验证的测试服务连接。",
                "Could not establish a TLS-verified connection to the test service.",
            ),
            None,
        ),
        RpcCallError::RemoteStatus { code } => (
            StatusCode::BAD_GATEWAY,
            language.text(
                "远端服务在流开始前返回非成功 gRPC 状态。",
                "The remote service returned a non-OK gRPC status before the stream started.",
            ),
            Some(code),
        ),
        RpcCallError::ResponseTooLarge => (
            StatusCode::BAD_GATEWAY,
            language.text(
                "远端响应超过大小上限。",
                "The remote response exceeded its size limit.",
            ),
            None,
        ),
        RpcCallError::ResponseDecode | RpcCallError::ResponseFormat => (
            StatusCode::BAD_GATEWAY,
            language.text(
                "远端响应无法按当前 Schema 解码。",
                "The remote response could not be decoded with the current schema.",
            ),
            None,
        ),
    };
    (status, message.to_owned(), grpc_code)
}

fn error_response(status: StatusCode, message: &str, grpc_code: Option<String>) -> Response<Body> {
    let mut payload = serde_json::json!({ "error": message });
    if let Some(code) = grpc_code {
        payload["grpcCode"] = serde_json::Value::String(code);
    }
    Response::builder()
        .status(status)
        .header("Content-Type", "application/json; charset=utf-8")
        .header("Cache-Control", "no-store")
        .header("X-Content-Type-Options", "nosniff")
        .body(Body::from(payload.to_string()))
        .expect("RPC stream error response should be valid")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::field_reassign_with_default)]

    use super::*;

    #[test]
    fn stream_route_requires_same_origin_and_json_content_type() {
        let request_uri = "https://tool.example.test/_grpc_toolset/rpc-stream"
            .parse::<Uri>()
            .expect("request URI should parse");
        let mut request_headers = HeaderMap::new();
        request_headers.insert("host", "tool.example.test".parse().unwrap());
        request_headers.insert("origin", "https://tool.example.test".parse().unwrap());
        request_headers.insert("sec-fetch-site", "same-origin".parse().unwrap());
        request_headers.insert(
            "content-type",
            "application/json; charset=utf-8".parse().unwrap(),
        );

        assert!(is_same_origin(&request_headers, &request_uri));
        assert!(is_json_content_type(&request_headers));

        request_headers.insert("origin", "http://tool.example.test".parse().unwrap());
        assert!(!is_same_origin(&request_headers, &request_uri));
        request_headers.insert("origin", "https://tool.example.test".parse().unwrap());

        request_headers.insert("origin", "https://attacker.example".parse().unwrap());
        assert!(!is_same_origin(&request_headers, &request_uri));
        request_headers.insert("origin", "https://tool.example.test/path".parse().unwrap());
        assert!(!is_same_origin(&request_headers, &request_uri));
        request_headers.insert("origin", "https://tool.example.test".parse().unwrap());
        request_headers.insert("sec-fetch-site", "cross-site".parse().unwrap());
        assert!(!is_same_origin(&request_headers, &request_uri));
        request_headers.remove("origin");
        assert!(!is_same_origin(&request_headers, &request_uri));

        request_headers.insert("content-type", "application/jsonp".parse().unwrap());
        assert!(!is_json_content_type(&request_headers));
    }
}
