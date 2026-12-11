#![recursion_limit = "256"]

//! gRPC Toolset —— 基于 Topcoat 的 gRPC 消息调试与处理站点。

mod access_analytics;
mod access_log;
mod components;
mod errors;
mod favicon;
mod i18n;
mod layout;
mod pages;
mod pb;
mod rpc;
mod rpc_stream;
mod seo;
mod style;

use topcoat::{
    asset::{AssetConfig, MANIFEST_VERSION, Manifest, ManifestEntry, RouterBuilderAssetExt},
    context::Cx,
    router::{
        Body, BodyLimit, Method, RouteFn, RouteFuture, Router, RouterBuilderDiscoverExt,
        StatusCode, response::Response,
    },
    runtime::RouterBuilderRuntimeExt,
};

const EMBEDDED_RUNTIME: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/topcoat-runtime.js"));
const EMBEDDED_ASSET_FILE: &str = env!("TOPCOAT_RUNTIME_ASSET_FILE");
const EMBEDDED_ASSET_ROUTE: &str = concat!("/_topcoat/assets/", env!("TOPCOAT_RUNTIME_ASSET_FILE"));
const EMBEDDED_ASSET_HASH: &str = env!("TOPCOAT_RUNTIME_ASSET_HASH");
const LOCAL_WIRE_WASM: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/local-wire.wasm"));
const LOCAL_WIRE_WASM_ROUTE: &str = "/_grpc_toolset/local-wire.wasm";

fn local_wire_wasm_available() -> bool {
    env!("LOCAL_WIRE_WASM_AVAILABLE") == "true"
}

/// 运行时端点会连同页面里的信号一起回传（源码 + 载荷 + JSON），
/// 默认 2 MiB 的上限对大消息偏紧，这里放宽到 32 MiB。
const RUNTIME_BODY_LIMIT: usize = 32 * 1024 * 1024;

fn embedded_runtime(_cx: &Cx, _body: Body) -> RouteFuture<'_> {
    Box::pin(async {
        Ok(Response::builder()
            .header("Content-Type", "text/javascript")
            .header("Cache-Control", "public, max-age=31536000, immutable")
            .body(Body::from(EMBEDDED_RUNTIME))
            .expect("embedded runtime response should be valid"))
    })
}

fn local_wire_wasm(_cx: &Cx, _body: Body) -> RouteFuture<'_> {
    Box::pin(async {
        let response = if local_wire_wasm_available() {
            Response::builder()
                .header("Content-Type", "application/wasm")
                .header("Cache-Control", "public, max-age=0, must-revalidate")
                .body(Body::from(LOCAL_WIRE_WASM))
        } else {
            Response::builder()
                .status(StatusCode::NOT_FOUND)
                .body(Body::from(Vec::<u8>::new()))
        }
        .expect("local wire WASM response should be valid");
        Ok(response)
    })
}

const HEALTH_ROUTE: &str = "/healthz";

/// Lightweight liveness endpoint for container and load-balancer probes.
fn healthz(_cx: &Cx, _body: Body) -> RouteFuture<'_> {
    Box::pin(async {
        Ok(Response::builder()
            .header("Content-Type", "text/plain; charset=utf-8")
            .header("Cache-Control", "no-store")
            .body(Body::from(format!("ok {}\n", env!("CARGO_PKG_VERSION"))))
            .expect("health response should be valid"))
    })
}

fn print_help() {
    println!(
        "gRPC Toolset {}\n\n\
         Usage:\n  grpc-toolset\n  grpc-toolset --version\n  grpc-toolset --help\n\n\
         Runtime configuration:\n  HOST, PORT, GRPC_TOOLSET_PUBLIC_URL, GRPC_TOOLSET_ICP_NUMBER,\n  \
         GRPC_TOOLSET_RPC_TARGETS, GRPC_TOOLSET_LIMIT_*\n\n\
         See README.md or docs/CONFIGURATION.md for details.",
        env!("CARGO_PKG_VERSION")
    );
}

fn handle_cli() -> bool {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        return false;
    }
    if args.len() > 1 {
        eprintln!("grpc-toolset: unexpected extra arguments");
        std::process::exit(2);
    }
    match args[0].as_str() {
        "--version" | "-V" => println!("grpc-toolset {}", env!("CARGO_PKG_VERSION")),
        "--help" | "-h" => print_help(),
        other => {
            eprintln!("grpc-toolset: unknown argument: {other}");
            std::process::exit(2);
        }
    }
    true
}

fn embedded_assets() -> AssetConfig {
    AssetConfig::hosted_at(
        "/_topcoat/assets",
        Manifest {
            version: MANIFEST_VERSION,
            assets: vec![ManifestEntry {
                id: topcoat::runtime::SCRIPT.id(),
                file: EMBEDDED_ASSET_FILE.to_owned(),
                hash: EMBEDDED_ASSET_HASH.to_owned(),
                content_type: "text/javascript".to_owned(),
            }],
        },
    )
}

#[tokio::main]
async fn main() {
    if handle_cli() {
        return;
    }

    // 访问监控：pathless Layer 采集全部请求；后台每 10 秒补一次落盘，
    // 这样低频请求也不会长时间停在内存缓冲里。
    let access_layer = match access_log::AccessLog::open() {
        Ok(log) => {
            access_log::install_global(log.clone());
            let writer = log.clone();
            tokio::spawn(async move {
                let mut ticker = tokio::time::interval(std::time::Duration::from_secs(10));
                loop {
                    ticker.tick().await;
                    let writer = writer.clone();
                    match tokio::task::spawn_blocking(move || writer.flush()).await {
                        Ok(Ok(())) => {}
                        Ok(Err(err)) => eprintln!("access-log: 定时落盘失败：{err}"),
                        Err(err) => eprintln!("access-log: 落盘任务失败：{err}"),
                    }
                }
            });
            Some(access_log::AccessLogLayer::new(log))
        }
        Err(err) => {
            eprintln!("access-log: 监控未启用，无法初始化日志目录：{err}");
            None
        }
    };

    let mut builder = Router::builder()
        .route(RouteFn::new(
            Method::GET,
            EMBEDDED_ASSET_ROUTE,
            embedded_runtime,
        ))
        .route(RouteFn::new(Method::GET, HEALTH_ROUTE, healthz))
        .route(RouteFn::new(
            Method::GET,
            LOCAL_WIRE_WASM_ROUTE,
            local_wire_wasm,
        ))
        .route(RouteFn::new(
            Method::POST,
            rpc_stream::ROUTE,
            rpc_stream::handle,
        ))
        .assets(embedded_assets())
        .runtime()
        .discover()
        .layer(BodyLimit::max(rpc_stream::MAX_BODY_BYTES).at(rpc_stream::ROUTE))
        .layer(BodyLimit::max(RUNTIME_BODY_LIMIT).at("/_topcoat"));

    if let Some(layer) = access_layer {
        builder = builder.layer(layer);
    }

    if let Err(err) = topcoat::start(builder.build()).await {
        eprintln!("grpc-toolset: failed to start server: {err}");
        std::process::exit(1);
    }
}
