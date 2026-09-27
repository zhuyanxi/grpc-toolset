use topcoat::{
    Result,
    router::{Body, response::Response, route},
};

const FAVICON: &[u8] = include_bytes!("../assets/favicon.svg");

#[route(GET "/favicon.svg")]
async fn favicon_svg() -> Result<Response> {
    Ok(Response::builder()
        .header("Content-Type", "image/svg+xml")
        .header("Cache-Control", "public, max-age=86400")
        .body(Body::from(FAVICON))
        .expect("favicon response should be valid"))
}
