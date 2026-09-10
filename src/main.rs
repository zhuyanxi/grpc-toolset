//! gRPC Toolset —— 基于 Topcoat 的 gRPC 消息调试与处理站点。

mod components;
mod layout;
mod pages;
mod pb;
mod style;

use topcoat::{
    asset::{AssetBundle, RouterBuilderAssetExt},
    router::{BodyLimit, Router, RouterBuilderDiscoverExt},
    runtime::RouterBuilderRuntimeExt,
};

/// 运行时端点会连同页面里的信号一起回传（源码 + 载荷 + JSON），
/// 默认 2 MiB 的上限对大消息偏紧，这里放宽到 32 MiB。
const RUNTIME_BODY_LIMIT: usize = 32 * 1024 * 1024;

#[tokio::main]
async fn main() {
    // 运行时脚本（signals / shards）与静态资源都由 asset bundle 提供，
    // 因此需要先 `topcoat asset bundle`（`topcoat dev` 会自动做）。
    let assets = match AssetBundle::load() {
        Ok(bundle) => bundle,
        Err(err) => {
            eprintln!(
                "无法加载资源包：{err}\n\
                 请先用 `topcoat dev` 启动（会自动打包资源），或执行 `topcoat asset bundle` 后再运行。"
            );
            std::process::exit(1);
        }
    };

    topcoat::start(
        Router::builder()
            .assets(assets)
            .runtime()
            .discover()
            .layer(BodyLimit::max(RUNTIME_BODY_LIMIT).at("/_topcoat"))
            .build(),
    )
    .await
    .unwrap();
}
