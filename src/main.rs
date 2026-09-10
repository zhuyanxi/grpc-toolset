//! gRPC Toolset —— 基于 Topcoat 的 gRPC 消息调试与处理站点。

mod components;
mod layout;
mod pages;
mod pb;
mod style;

use topcoat::{
    asset::{AssetBundle, RouterBuilderAssetExt},
    router::{Router, RouterBuilderDiscoverExt},
    runtime::RouterBuilderRuntimeExt,
};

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
            .build(),
    )
    .await
    .unwrap();
}
