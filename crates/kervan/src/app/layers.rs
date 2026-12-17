//! Global tower layers (`Api::layer`): CORS, compression, request ids, timeouts... They wrap the
//! whole router, so they also run on 404s and custom routes.

use std::convert::Infallible;
use std::sync::Arc;

use axum::extract::Request;
use axum::response::IntoResponse;
use axum::routing::Route;
use tower::{Layer, Service};

/// A stored layer: a function that wraps a router with it. Any tower layer axum accepts fits.
pub(crate) type LayerFn = Arc<dyn Fn(axum::Router) -> axum::Router + Send + Sync>;

pub(crate) fn layer_fn<L>(layer: L) -> LayerFn
where
    L: Layer<Route> + Clone + Send + Sync + 'static,
    L::Service: Service<Request> + Clone + Send + Sync + 'static,
    <L::Service as Service<Request>>::Response: IntoResponse + 'static,
    <L::Service as Service<Request>>::Error: Into<Infallible> + 'static,
    <L::Service as Service<Request>>::Future: Send + 'static,
{
    Arc::new(move |router: axum::Router| router.layer(layer.clone()))
}
