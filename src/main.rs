#![recursion_limit = "256"]

//! gRPC Toolset —— 基于 Topcoat 的 gRPC 消息调试与处理站点。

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
    topcoat::start(
        Router::builder()
            .route(RouteFn::new(
                Method::GET,
                EMBEDDED_ASSET_ROUTE,
                embedded_runtime,
            ))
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
            .layer(BodyLimit::max(RUNTIME_BODY_LIMIT).at("/_topcoat"))
            .build(),
    )
    .await
    .unwrap();
}
