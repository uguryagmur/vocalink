//! Files on the computer: open, save, save as, formats.

use super::App;
use axum::Router;
use std::sync::Arc;

pub fn routes() -> Router<Arc<App>> {
    Router::new()
}
