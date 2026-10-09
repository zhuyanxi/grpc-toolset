use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    env, io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

use bytes::Buf;
use http::{Uri, uri::PathAndQuery};
use hyper_util::rt::TokioIo;
use prost::Message as _;
use prost_reflect::{DynamicMessage, MessageDescriptor, MethodDescriptor};
use serde::Deserialize;
use tokio::{net::TcpStream, sync::Semaphore, time::timeout};
use tonic::{
    Request, Status,
    client::Grpc,
    codec::{Codec, DecodeBuf, Decoder, EncodeBuf, Encoder},
    transport::{ClientTlsConfig, Endpoint},
};

const TARGETS_ENV: &str = "GRPC_TOOLSET_RPC_TARGETS";
const MAX_CONFIG_BYTES: usize = 16 * 1024;
const MAX_TARGETS: usize = 8;
const MAX_METHODS_PER_TARGET: usize = 64;
const MAX_RPC_JSON_BYTES: usize = 64 * 1024;
const MAX_RPC_REQUEST_BYTES: usize = 64 * 1024;
const MAX_RPC_RESPONSE_BYTES: usize = 1024 * 1024;
const MAX_RPC_RESPONSE_JSON_BYTES: usize = 2 * 1024 * 1024;
const MAX_BEARER_TOKEN_BYTES: usize = 4096;
const RPC_CALLS_PER_MINUTE: usize = 5;
const RPC_RATE_WINDOW: Duration = Duration::from_secs(60);
const RPC_CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const RPC_CALL_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_CONCURRENT_RPC_CALLS: usize = 4;
const RESPONSE_TOO_LARGE_MARKER: &str = "grpc-toolset:response-too-large";
const RESPONSE_DECODE_MARKER: &str = "grpc-toolset:response-decode-failed";

#[derive(Debug, Clone)]
pub struct RpcTarget {
    pub id: String,
    pub label: String,
    pub address: SocketAddrV4,
    pub tls_server_name: String,
    allowed_methods: BTreeSet<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RpcConfigError {
    TooLarge,
    Invalid,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RawTarget {
    id: String,
    label: String,
    connect_ip: String,
    port: u16,
    tls_server_name: String,
    allowed_methods: Vec<String>,
}

pub fn load_targets() -> Result<Vec<RpcTarget>, RpcConfigError> {
    let Some(value) = env::var_os(TARGETS_ENV) else {
        return Ok(Vec::new());
    };
    let config = value.into_string().map_err(|_| RpcConfigError::Invalid)?;
    if config.trim().is_empty() {
        return Ok(Vec::new());
    }
    parse_targets(&config)
}

fn parse_targets(config: &str) -> Result<Vec<RpcTarget>, RpcConfigError> {
    if config.len() > MAX_CONFIG_BYTES {
        return Err(RpcConfigError::TooLarge);
    }
    let raw_targets =
        serde_json::from_str::<Vec<RawTarget>>(config).map_err(|_| RpcConfigError::Invalid)?;
    if raw_targets.is_empty() || raw_targets.len() > MAX_TARGETS {
        return Err(RpcConfigError::Invalid);
    }

    let mut ids = BTreeSet::new();
    let mut targets = Vec::with_capacity(raw_targets.len());
    for raw in raw_targets {
        let method_count = raw.allowed_methods.len();
        if !valid_target_id(&raw.id)
            || raw.label.trim().is_empty()
            || raw.label.len() > 64
            || raw.label.chars().any(char::is_control)
            || raw.port == 0
            || !valid_tls_name(&raw.tls_server_name)
            || !ids.insert(raw.id.clone())
            || method_count == 0
            || method_count > MAX_METHODS_PER_TARGET
        {
            return Err(RpcConfigError::Invalid);
        }

        let connect_ip = raw
            .connect_ip
            .parse::<Ipv4Addr>()
            .map_err(|_| RpcConfigError::Invalid)?;
        if connect_ip.to_string() != raw.connect_ip || !is_public_ipv4(connect_ip) {
            return Err(RpcConfigError::Invalid);
        }

        let allowed_methods = raw.allowed_methods.into_iter().collect::<BTreeSet<_>>();
        if allowed_methods.len() != method_count
            || allowed_methods
                .iter()
                .any(|method| !valid_method_full_name(method))
        {
            return Err(RpcConfigError::Invalid);
        }

        targets.push(RpcTarget {
            id: raw.id,
            label: raw.label.trim().to_owned(),
            address: SocketAddrV4::new(connect_ip, raw.port),
            tls_server_name: raw.tls_server_name,
            allowed_methods,
        });
    }
    Ok(targets)
}

pub fn is_method_allowed(target: &RpcTarget, method_full_name: &str) -> bool {
    target.allowed_methods.contains(method_full_name)
}

pub fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    let [first, second, third, _] = ip.octets();
    !(first == 0
        || first == 10
        || first == 127
        || first >= 224
        || (first == 100 && (64..=127).contains(&second))
        || (first == 169 && second == 254)
        || (first == 172 && (16..=31).contains(&second))
        || (first == 192 && second == 0)
        || (first == 192 && second == 88 && third == 99)
        || (first == 192 && second == 168)
        || (first == 198 && (second == 18 || second == 19))
        || (first == 198 && second == 51 && third == 100)
        || (first == 203 && second == 0 && third == 113))
}

fn valid_target_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 32
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

fn valid_tls_name(value: &str) -> bool {
    if value.is_empty() || value.len() > 253 || value.parse::<Ipv4Addr>().is_ok() {
        return false;
    }
    let labels = value.split('.').collect::<Vec<_>>();
    labels.len() >= 2
        && labels.iter().all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label.as_bytes()[0].is_ascii_alphanumeric()
                && label.as_bytes()[label.len() - 1].is_ascii_alphanumeric()
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

fn valid_method_full_name(value: &str) -> bool {
    let Some((service, method)) = value.split_once('/') else {
        return false;
    };
    !method.contains('/') && valid_proto_name(service) && valid_proto_identifier(method)
}

fn valid_proto_name(value: &str) -> bool {
    !value.is_empty() && value.split('.').all(valid_proto_identifier)
}

fn valid_proto_identifier(value: &str) -> bool {
    let mut bytes = value.bytes();
    bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

#[derive(Default)]
struct CallRateLimiter {
    calls: Mutex<HashMap<String, VecDeque<Instant>>>,
}

impl CallRateLimiter {
    fn reserve_at(&self, target_id: &str, now: Instant) -> Result<(), ()> {
        let mut targets = self.calls.lock().unwrap_or_else(|error| error.into_inner());
        let calls = targets.entry(target_id.to_owned()).or_default();
        while calls
            .front()
            .and_then(|call| now.checked_duration_since(*call))
            .is_some_and(|elapsed| elapsed >= RPC_RATE_WINDOW)
        {
            calls.pop_front();
        }
        if calls.len() >= RPC_CALLS_PER_MINUTE {
            return Err(());
        }
        calls.push_back(now);
        Ok(())
    }
}

static CALL_RATE_LIMITER: OnceLock<CallRateLimiter> = OnceLock::new();

fn reserve_call_slot(target_id: &str) -> Result<(), ()> {
    CALL_RATE_LIMITER
        .get_or_init(CallRateLimiter::default)
        .reserve_at(target_id, Instant::now())
}

#[derive(Debug)]
pub struct RpcCallOutput {
    pub response_json: String,
    pub grpc_code: String,
    pub request_bytes: usize,
    pub response_bytes: usize,
}

#[derive(Debug)]
pub enum RpcCallError {
    Disabled,
    Configuration,
    TargetUnavailable,
    MethodNotAllowed,
    MethodUnavailable,
    StreamingMethod,
    RequestTooLarge,
    InvalidRequest,
    InvalidCredential,
    RateLimited,
    Busy,
    ConnectTimeout,
    ConnectFailed,
    TlsFailure,
    CallTimeout,
    ResponseTooLarge,
    ResponseDecode,
    ResponseFormat,
    RemoteStatus { code: String },
}

static RPC_CONCURRENCY_LIMIT: OnceLock<Semaphore> = OnceLock::new();

pub async fn call_unary(
    target_id: &str,
    method_full_name: &str,
    schema: &crate::pb::schema::Schema,
    json: &str,
    bearer_token: &str,
) -> Result<RpcCallOutput, RpcCallError> {
    if json.len() > MAX_RPC_JSON_BYTES {
        return Err(RpcCallError::RequestTooLarge);
    }
    if !valid_bearer_token(bearer_token) {
        return Err(RpcCallError::InvalidCredential);
    }

    let targets = load_targets().map_err(|_| RpcCallError::Configuration)?;
    if targets.is_empty() {
        return Err(RpcCallError::Disabled);
    }
    let target = targets
        .into_iter()
        .find(|target| target.id == target_id)
        .ok_or(RpcCallError::TargetUnavailable)?;
    if !is_method_allowed(&target, method_full_name) {
        return Err(RpcCallError::MethodNotAllowed);
    }

    let method = find_method(schema, method_full_name).ok_or(RpcCallError::MethodUnavailable)?;
    if method.is_client_streaming() || method.is_server_streaming() {
        return Err(RpcCallError::StreamingMethod);
    }

    let request_message = parse_request_message(method.input(), json)?;
    let request_bytes = request_message.encoded_len();
    if request_bytes > MAX_RPC_REQUEST_BYTES {
        return Err(RpcCallError::RequestTooLarge);
    }

    let tls_config = ClientTlsConfig::new()
        .domain_name(target.tls_server_name.clone())
        .with_webpki_roots();
    call_prepared_unary(
        &target,
        method_full_name,
        method,
        request_message,
        bearer_token,
        tls_config,
    )
    .await
}

async fn call_prepared_unary(
    target: &RpcTarget,
    method_full_name: &str,
    method: MethodDescriptor,
    request_message: DynamicMessage,
    bearer_token: &str,
    tls_config: ClientTlsConfig,
) -> Result<RpcCallOutput, RpcCallError> {
    if !is_method_allowed(target, method_full_name) {
        return Err(RpcCallError::MethodNotAllowed);
    }
    if !valid_bearer_token(bearer_token) {
        return Err(RpcCallError::InvalidCredential);
    }
    let request_bytes = request_message.encoded_len();
    if request_bytes > MAX_RPC_REQUEST_BYTES {
        return Err(RpcCallError::RequestTooLarge);
    }

    let _permit = RPC_CONCURRENCY_LIMIT
        .get_or_init(|| Semaphore::new(MAX_CONCURRENT_RPC_CALLS))
        .try_acquire()
        .map_err(|_| RpcCallError::Busy)?;
    reserve_call_slot(&target.id).map_err(|_| RpcCallError::RateLimited)?;

    let endpoint_uri = format!(
        "https://{}:{}",
        target.tls_server_name,
        target.address.port()
    );
    let endpoint = Endpoint::from_shared(endpoint_uri)
        .map_err(|_| RpcCallError::Configuration)?
        .connect_timeout(RPC_CONNECT_TIMEOUT)
        .timeout(RPC_CALL_TIMEOUT)
        .tls_config(tls_config)
        .map_err(|_| RpcCallError::TlsFailure)?;

    let socket = timeout(
        RPC_CONNECT_TIMEOUT,
        TcpStream::connect(SocketAddr::V4(target.address)),
    )
    .await
    .map_err(|_| RpcCallError::ConnectTimeout)?
    .map_err(|_| RpcCallError::ConnectFailed)?;

    let mut socket = Some(socket);
    let connector = tower::service_fn(move |_uri: Uri| {
        let socket = socket.take();
        async move {
            socket
                .map(TokioIo::new)
                .ok_or_else(|| io::Error::other("one-shot RPC connector was reused"))
        }
    });
    let channel = timeout(
        RPC_CONNECT_TIMEOUT,
        endpoint.connect_with_connector(connector),
    )
    .await
    .map_err(|_| RpcCallError::TlsFailure)?
    .map_err(|_| RpcCallError::TlsFailure)?;

    let path = PathAndQuery::try_from(format!("/{method_full_name}"))
        .map_err(|_| RpcCallError::MethodUnavailable)?;
    let mut request = Request::new(request_message);
    if !bearer_token.is_empty() {
        let value = tonic::metadata::MetadataValue::try_from(format!("Bearer {bearer_token}"))
            .map_err(|_| RpcCallError::InvalidCredential)?;
        request.metadata_mut().insert("authorization", value);
    }

    let mut grpc = Grpc::new(channel)
        .max_encoding_message_size(MAX_RPC_REQUEST_BYTES)
        .max_decoding_message_size(MAX_RPC_RESPONSE_BYTES);
    grpc.ready()
        .await
        .map_err(|_| RpcCallError::ConnectFailed)?;
    let response = timeout(
        RPC_CALL_TIMEOUT,
        grpc.unary(
            request,
            path,
            DynamicCodec {
                response: method.output(),
            },
        ),
    )
    .await
    .map_err(|_| RpcCallError::CallTimeout)?
    .map_err(map_status)?;
    let response_message = response.into_inner();
    let response_bytes = response_message.encoded_len();
    if response_bytes > MAX_RPC_RESPONSE_BYTES {
        return Err(RpcCallError::ResponseTooLarge);
    }
    let response_json = serde_json::to_string_pretty(&response_message)
        .map_err(|_| RpcCallError::ResponseFormat)?;
    if response_json.len() > MAX_RPC_RESPONSE_JSON_BYTES {
        return Err(RpcCallError::ResponseTooLarge);
    }

    Ok(RpcCallOutput {
        response_json,
        grpc_code: "OK".to_owned(),
        request_bytes,
        response_bytes,
    })
}

fn find_method(
    schema: &crate::pb::schema::Schema,
    method_full_name: &str,
) -> Option<MethodDescriptor> {
    schema.services().into_iter().find_map(|service| {
        let service_name = service.full_name().to_owned();
        service
            .methods()
            .find(|method| format!("{service_name}/{}", method.name()) == method_full_name)
    })
}

fn parse_request_message(
    descriptor: MessageDescriptor,
    json: &str,
) -> Result<DynamicMessage, RpcCallError> {
    let mut deserializer = serde_json::Deserializer::from_str(json);
    let message = DynamicMessage::deserialize(descriptor, &mut deserializer)
        .map_err(|_| RpcCallError::InvalidRequest)?;
    deserializer
        .end()
        .map_err(|_| RpcCallError::InvalidRequest)?;
    Ok(message)
}

fn valid_bearer_token(token: &str) -> bool {
    if token.is_empty() {
        return true;
    }
    if token.len() > MAX_BEARER_TOKEN_BYTES {
        return false;
    }
    let token_body = token.trim_end_matches('=');
    !token_body.is_empty()
        && token_body.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'+' | b'/')
        })
        && token[token_body.len()..].bytes().all(|byte| byte == b'=')
}

fn map_status(status: Status) -> RpcCallError {
    match status.message() {
        RESPONSE_TOO_LARGE_MARKER => RpcCallError::ResponseTooLarge,
        RESPONSE_DECODE_MARKER => RpcCallError::ResponseDecode,
        _ => RpcCallError::RemoteStatus {
            code: format!("{:?}", status.code()),
        },
    }
}

#[derive(Clone)]
struct DynamicCodec {
    response: MessageDescriptor,
}

impl Codec for DynamicCodec {
    type Encode = DynamicMessage;
    type Decode = DynamicMessage;
    type Encoder = DynamicEncoder;
    type Decoder = DynamicDecoder;

    fn encoder(&mut self) -> Self::Encoder {
        DynamicEncoder
    }

    fn decoder(&mut self) -> Self::Decoder {
        DynamicDecoder(self.response.clone())
    }
}

struct DynamicEncoder;

impl Encoder for DynamicEncoder {
    type Item = DynamicMessage;
    type Error = Status;

    fn encode(
        &mut self,
        item: Self::Item,
        destination: &mut EncodeBuf<'_>,
    ) -> Result<(), Self::Error> {
        if item.encoded_len() > MAX_RPC_REQUEST_BYTES {
            return Err(Status::resource_exhausted(
                "RPC request exceeded its size limit",
            ));
        }
        item.encode(destination)
            .map_err(|_| Status::internal("RPC request encoding failed"))
    }
}

struct DynamicDecoder(MessageDescriptor);

impl Decoder for DynamicDecoder {
    type Item = DynamicMessage;
    type Error = Status;

    fn decode(&mut self, source: &mut DecodeBuf<'_>) -> Result<Option<Self::Item>, Self::Error> {
        if source.remaining() > MAX_RPC_RESPONSE_BYTES {
            return Err(Status::resource_exhausted(RESPONSE_TOO_LARGE_MARKER));
        }
        DynamicMessage::decode(self.0.clone(), source)
            .map(Some)
            .map_err(|_| Status::data_loss(RESPONSE_DECODE_MARKER))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        convert::Infallible,
        future::Future,
        pin::Pin,
        sync::Arc,
        task::{Context, Poll},
    };
    use tokio::net::TcpListener;
    use tokio_stream::wrappers::TcpListenerStream;
    use tonic::{
        server::{Grpc as ServerGrpc, NamedService, UnaryService},
        transport::{Certificate, Identity, Server, ServerTlsConfig},
    };

    const SYNTHETIC_SCHEMA: &str = r#"syntax = "proto3";
package fixture;
message EchoRequest { string value = 1; }
message EchoReply { string value = 1; }
service Echo {
  rpc Call(EchoRequest) returns (EchoReply);
  rpc Reject(EchoRequest) returns (EchoReply);
}
"#;
    const SYNTHETIC_REMOTE_MARKER: &str = "synthetic-secret-marker";

    type SyntheticServiceFuture =
        Pin<Box<dyn Future<Output = Result<http::Response<tonic::body::Body>, Infallible>> + Send>>;

    #[derive(Clone)]
    struct SyntheticService {
        methods: HashMap<String, MethodDescriptor>,
        observed_authorization: Arc<Mutex<Option<String>>>,
    }

    impl NamedService for SyntheticService {
        const NAME: &'static str = "fixture.Echo";
    }

    impl tower::Service<http::Request<tonic::body::Body>> for SyntheticService {
        type Response = http::Response<tonic::body::Body>;
        type Error = Infallible;
        type Future = SyntheticServiceFuture;

        fn poll_ready(&mut self, _context: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }

        fn call(&mut self, request: http::Request<tonic::body::Body>) -> Self::Future {
            let method_name = request.uri().path().trim_start_matches('/').to_owned();
            let method = self
                .methods
                .get(&method_name)
                .expect("synthetic service received an unknown method")
                .clone();
            let handler = SyntheticUnary {
                response: method.output(),
                reject: method.name() == "Reject",
                observed_authorization: Arc::clone(&self.observed_authorization),
            };
            let mut grpc = ServerGrpc::new(DynamicCodec {
                response: method.output(),
            })
            .max_decoding_message_size(MAX_RPC_REQUEST_BYTES)
            .max_encoding_message_size(MAX_RPC_RESPONSE_BYTES);

            Box::pin(async move { Ok(grpc.unary(handler, request).await) })
        }
    }

    struct SyntheticUnary {
        response: MessageDescriptor,
        reject: bool,
        observed_authorization: Arc<Mutex<Option<String>>>,
    }

    impl UnaryService<DynamicMessage> for SyntheticUnary {
        type Response = DynamicMessage;
        type Future =
            Pin<Box<dyn Future<Output = Result<tonic::Response<DynamicMessage>, Status>> + Send>>;

        fn call(&mut self, request: Request<DynamicMessage>) -> Self::Future {
            let response_descriptor = self.response.clone();
            let reject = self.reject;
            let observed_authorization = Arc::clone(&self.observed_authorization);
            Box::pin(async move {
                let authorization = request
                    .metadata()
                    .get("authorization")
                    .and_then(|value| value.to_str().ok())
                    .map(str::to_owned);
                *observed_authorization
                    .lock()
                    .unwrap_or_else(|error| error.into_inner()) = authorization;

                if reject {
                    return Err(Status::permission_denied(SYNTHETIC_REMOTE_MARKER));
                }

                let response = parse_request_message(response_descriptor, r#"{"value":"echo"}"#)
                    .map_err(|_| Status::internal("synthetic response was invalid"))?;
                Ok(tonic::Response::new(response))
            })
        }
    }

    fn synthetic_schema() -> crate::pb::schema::Schema {
        crate::pb::schema::compile(
            SYNTHETIC_SCHEMA,
            "synthetic.proto",
            crate::i18n::Language::from_code("en"),
        )
        .expect("synthetic schema should compile")
    }

    fn synthetic_target(
        id: &str,
        address: SocketAddrV4,
        tls_server_name: &str,
        allowed_methods: &[&str],
    ) -> RpcTarget {
        RpcTarget {
            id: id.to_owned(),
            label: "Synthetic test service".to_owned(),
            address,
            tls_server_name: tls_server_name.to_owned(),
            allowed_methods: allowed_methods
                .iter()
                .map(|method| (*method).to_owned())
                .collect(),
        }
    }

    fn test_tls_config(server_name: &str, root_certificate_pem: &str) -> ClientTlsConfig {
        ClientTlsConfig::new()
            .domain_name(server_name.to_owned())
            .with_webpki_roots()
            .ca_certificate(Certificate::from_pem(root_certificate_pem.as_bytes()))
    }

    fn valid_target_json(ip: &str) -> String {
        format!(
            r#"[{{"id":"staging","label":"Staging","connectIp":"{ip}","port":443,"tlsServerName":"grpc.example.test","allowedMethods":["fixture.Echo/Call"]}}]"#
        )
    }

    #[test]
    fn allowlist_accepts_public_numeric_ipv4_and_exact_unary_method_name() {
        let targets = parse_targets(&valid_target_json("93.184.216.34"))
            .expect("static public IPv4 target should parse");
        assert_eq!(targets[0].address.to_string(), "93.184.216.34:443");
        assert!(is_method_allowed(&targets[0], "fixture.Echo/Call"));
        assert!(!is_method_allowed(&targets[0], "fixture.Echo/Delete"));
    }

    #[test]
    fn allowlist_rejects_non_public_or_non_numeric_addresses() {
        for ip in [
            "0.0.0.0",
            "10.0.0.1",
            "100.64.0.1",
            "127.0.0.1",
            "169.254.169.254",
            "172.16.0.1",
            "192.168.1.1",
            "198.18.0.1",
            "203.0.113.1",
            "224.0.0.1",
            "localhost",
        ] {
            assert!(
                parse_targets(&valid_target_json(ip)).is_err(),
                "accepted {ip}"
            );
        }
    }

    #[test]
    fn allowlist_rejects_invalid_tls_names_methods_and_duplicate_ids() {
        for (from, to) in [
            ("grpc.example.test", "*.example.test"),
            ("grpc.example.test", "127.0.0.1"),
            ("grpc.example.test", "localhost"),
            ("fixture.Echo/Call", "fixture.Echo.Call"),
            ("fixture.Echo/Call", "fixture.Echo/Call/Again"),
        ] {
            let json = valid_target_json("93.184.216.34").replace(from, to);
            assert!(parse_targets(&json).is_err(), "accepted {to}");
        }

        let duplicate_id = format!(
            "{}{}",
            valid_target_json("93.184.216.34").trim_end_matches(']'),
            &valid_target_json("93.184.216.34")[1..]
        );
        assert!(parse_targets(&duplicate_id).is_err());
    }

    #[test]
    fn invalid_or_oversized_allowlists_fail_closed() {
        assert!(parse_targets("not json").is_err());
        assert!(parse_targets("[]").is_err());
        assert!(matches!(
            parse_targets(&" ".repeat(MAX_CONFIG_BYTES + 1)),
            Err(RpcConfigError::TooLarge)
        ));
    }

    #[test]
    fn bearer_tokens_are_bounded_and_metadata_safe() {
        assert!(valid_bearer_token(""));
        assert!(valid_bearer_token("synthetic.token_123-+/=="));
        assert!(!valid_bearer_token("token\r\nextra"));
        assert!(!valid_bearer_token("token with spaces"));
        assert!(!valid_bearer_token(&"a".repeat(MAX_BEARER_TOKEN_BYTES + 1)));
    }

    #[test]
    fn call_rate_limiter_is_bounded_per_target() {
        let limiter = CallRateLimiter::default();
        let start = Instant::now();
        for call in 0..RPC_CALLS_PER_MINUTE {
            assert!(
                limiter
                    .reserve_at("staging", start + Duration::from_secs(call as u64))
                    .is_ok()
            );
        }
        assert!(
            limiter
                .reserve_at("staging", start + Duration::from_secs(6))
                .is_err()
        );
        assert!(
            limiter
                .reserve_at("other", start + Duration::from_secs(6))
                .is_ok()
        );
        assert!(
            limiter
                .reserve_at("staging", start + RPC_RATE_WINDOW)
                .is_ok()
        );
    }

    #[tokio::test]
    async fn unary_transport_verifies_tls_encodes_dynamic_messages_and_redacts_remote_text() {
        let schema = synthetic_schema();
        let call_method = find_method(&schema, "fixture.Echo/Call")
            .expect("synthetic unary method should be reflected");
        let reject_method = find_method(&schema, "fixture.Echo/Reject")
            .expect("synthetic reject method should be reflected");
        let methods = HashMap::from([
            ("fixture.Echo/Call".to_owned(), call_method.clone()),
            ("fixture.Echo/Reject".to_owned(), reject_method.clone()),
        ]);
        let observed_authorization = Arc::new(Mutex::new(None));

        let certificate = rcgen::generate_simple_self_signed(vec!["grpc.example.test".to_owned()])
            .expect("synthetic certificate should be generated");
        let certificate_pem = certificate.cert.pem();
        let private_key_pem = certificate.signing_key.serialize_pem();
        let identity = Identity::from_pem(certificate_pem.as_bytes(), private_key_pem.as_bytes());
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("synthetic listener should bind");
        let address = listener
            .local_addr()
            .expect("synthetic listener should have an address");
        let service = SyntheticService {
            methods,
            observed_authorization: Arc::clone(&observed_authorization),
        };
        let server = Server::builder()
            .tls_config(ServerTlsConfig::new().identity(identity))
            .expect("synthetic TLS config should be valid")
            .add_service(service);
        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
        let server_task = tokio::spawn(async move {
            server
                .serve_with_incoming_shutdown(TcpListenerStream::new(listener), async move {
                    let _ = shutdown_rx.await;
                })
                .await
        });

        let address = match address {
            SocketAddr::V4(address) => address,
            SocketAddr::V6(_) => panic!("synthetic listener should use IPv4"),
        };
        let target = synthetic_target(
            "synthetic-success",
            address,
            "grpc.example.test",
            &["fixture.Echo/Call"],
        );
        let request = parse_request_message(call_method.input(), r#"{"value":"hello"}"#)
            .expect("synthetic JSON request should parse");
        let result = call_prepared_unary(
            &target,
            "fixture.Echo/Call",
            call_method.clone(),
            request,
            "synthetic-token",
            test_tls_config("grpc.example.test", &certificate_pem),
        )
        .await
        .expect("trusted TLS unary call should succeed");
        assert_eq!(result.grpc_code, "OK");
        assert!(result.response_json.contains("\"value\": \"echo\""));
        assert_eq!(
            *observed_authorization
                .lock()
                .unwrap_or_else(|error| error.into_inner()),
            Some("Bearer synthetic-token".to_owned())
        );

        let reject_target = synthetic_target(
            "synthetic-reject",
            address,
            "grpc.example.test",
            &["fixture.Echo/Reject"],
        );
        let reject_request = parse_request_message(reject_method.input(), r#"{"value":"no"}"#)
            .expect("synthetic JSON request should parse");
        let reject_result = call_prepared_unary(
            &reject_target,
            "fixture.Echo/Reject",
            reject_method.clone(),
            reject_request,
            "",
            test_tls_config("grpc.example.test", &certificate_pem),
        )
        .await;
        assert!(matches!(
            &reject_result,
            Err(RpcCallError::RemoteStatus { code }) if code == "PermissionDenied"
        ));
        assert!(!format!("{reject_result:?}").contains(SYNTHETIC_REMOTE_MARKER));

        let untrusted_target = synthetic_target(
            "synthetic-untrusted",
            address,
            "grpc.example.test",
            &["fixture.Echo/Call"],
        );
        let untrusted_request = parse_request_message(call_method.input(), r#"{"value":"no"}"#)
            .expect("synthetic JSON request should parse");
        assert!(matches!(
            call_prepared_unary(
                &untrusted_target,
                "fixture.Echo/Call",
                call_method.clone(),
                untrusted_request,
                "",
                ClientTlsConfig::new()
                    .domain_name("grpc.example.test")
                    .with_webpki_roots(),
            )
            .await,
            Err(RpcCallError::TlsFailure)
        ));

        let mismatched_name_target = synthetic_target(
            "synthetic-name-mismatch",
            address,
            "wrong.example.test",
            &["fixture.Echo/Call"],
        );
        let mismatched_request = parse_request_message(call_method.input(), r#"{"value":"no"}"#)
            .expect("synthetic JSON request should parse");
        assert!(matches!(
            call_prepared_unary(
                &mismatched_name_target,
                "fixture.Echo/Call",
                call_method,
                mismatched_request,
                "",
                test_tls_config("wrong.example.test", &certificate_pem),
            )
            .await,
            Err(RpcCallError::TlsFailure)
        ));

        let _ = shutdown_tx.send(());
        server_task
            .await
            .expect("synthetic server task should join")
            .expect("synthetic server should stop cleanly");
    }
}
