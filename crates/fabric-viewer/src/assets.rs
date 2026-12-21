//! Catalog imagery referenced by engine detail responses.

use axum::http::header;
use axum::response::IntoResponse;

/// Serve the catalog photo used by the ARIA switch inspector.
pub async fn aria_switch_photo() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "image/webp")],
        include_bytes!("../assets/hardware/aria-switch-800g.webp").as_slice(),
    )
}
