use std::sync::OnceLock;
use std::time::Instant;

use axum::body::Body;
use axum::extract::MatchedPath;
use axum::http::header::CONTENT_TYPE;
use axum::http::{Request, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use prometheus::{
    Encoder, HistogramOpts, HistogramVec, IntCounterVec, IntGauge, IntGaugeVec, Opts, Registry,
    TextEncoder,
};
use tracing::warn;

static METRICS: OnceLock<Metrics> = OnceLock::new();

// Keep labels bounded. File paths and object ids belong in logs, not labels.
struct Metrics {
    registry: Registry,
    http_requests: IntCounterVec,
    http_duration_seconds: HistogramVec,
    http_requests_in_flight: IntGaugeVec,
    _build_info: IntGaugeVec,
    rayon_threads: IntGauge,
}

impl Metrics {
    fn new() -> Self {
        let registry = Registry::new_custom(Some("computwin".to_string()), None)
            .expect("create CompuTwin metrics registry");

        let http_requests = IntCounterVec::new(
            Opts::new("http_requests_total", "HTTP requests handled by CompuTwin."),
            &["method", "route", "status"],
        )
        .expect("create http_requests_total metric");
        register(&registry, &http_requests);

        let http_duration_seconds = HistogramVec::new(
            HistogramOpts::new(
                "http_request_duration_seconds",
                "HTTP request latency in seconds.",
            )
            .buckets(vec![
                0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0,
            ]),
            &["method", "route", "status"],
        )
        .expect("create http_request_duration_seconds metric");
        register(&registry, &http_duration_seconds);

        let http_requests_in_flight = IntGaugeVec::new(
            Opts::new(
                "http_requests_in_flight",
                "HTTP requests currently being handled by CompuTwin.",
            ),
            &["method", "route"],
        )
        .expect("create http_requests_in_flight metric");
        register(&registry, &http_requests_in_flight);

        let build_info = IntGaugeVec::new(
            Opts::new("build_info", "CompuTwin build metadata."),
            &["version"],
        )
        .expect("create build_info metric");
        register(&registry, &build_info);
        build_info
            .with_label_values(&[env!("CARGO_PKG_VERSION")])
            .set(1);

        let rayon_threads = IntGauge::with_opts(Opts::new(
            "viewer_rayon_threads",
            "Worker threads in the global rayon pool the viewer computes on.",
        ))
        .expect("create viewer_rayon_threads metric");
        register(&registry, &rayon_threads);

        Self {
            rayon_threads,
            registry,
            http_requests,
            http_duration_seconds,
            http_requests_in_flight,
            _build_info: build_info,
        }
    }
}

fn register<T>(registry: &Registry, collector: &T)
where
    T: prometheus::core::Collector + Clone + 'static,
{
    registry
        .register(Box::new(collector.clone()))
        .expect("register CompuTwin metric");
}

fn metrics() -> &'static Metrics {
    METRICS.get_or_init(Metrics::new)
}

pub async fn track_http_requests(req: Request<Body>, next: Next) -> Response {
    let method = label_value(req.method().as_str());
    let route = route_label(&req);
    let timer = Instant::now();

    metrics()
        .http_requests_in_flight
        .with_label_values(&[&method, &route])
        .inc();

    let response = next.run(req).await;
    let status = response.status().as_u16().to_string();
    let elapsed = timer.elapsed().as_secs_f64();

    let metrics = metrics();
    metrics
        .http_requests_in_flight
        .with_label_values(&[&method, &route])
        .dec();
    metrics
        .http_requests
        .with_label_values(&[&method, &route, &status])
        .inc();
    metrics
        .http_duration_seconds
        .with_label_values(&[&method, &route, &status])
        .observe(elapsed);

    response
}

pub async fn render_metrics() -> Response {
    let encoder = TextEncoder::new();
    let mut body = Vec::new();
    let metrics = metrics();
    metrics
        .rayon_threads
        .set(i64::try_from(rayon::current_num_threads()).unwrap_or(i64::MAX));
    if let Err(error) = encoder.encode(&metrics.registry.gather(), &mut body) {
        warn!("failed to encode prometheus metrics: {error}");
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }

    ([(CONTENT_TYPE, encoder.format_type())], body).into_response()
}

pub fn label_value(value: &str) -> String {
    let mut label = String::with_capacity(value.len().min(64));
    for ch in value.trim().chars().take(64) {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.' | ':') {
            label.push(ch.to_ascii_lowercase());
        } else {
            label.push('-');
        }
    }

    if label.is_empty() {
        "unknown".to_string()
    } else {
        label
    }
}

fn route_label(req: &Request<Body>) -> String {
    req.extensions()
        .get::<MatchedPath>()
        .map(|path| path.as_str().to_string())
        .unwrap_or_else(|| normalize_path(req.uri().path()))
}

fn normalize_path(path: &str) -> String {
    let path = path.trim();
    if path.is_empty() || path == "/" {
        return "/".to_string();
    }

    let segments = path
        .split('/')
        .filter(|segment| !segment.is_empty())
        .map(normalize_path_segment)
        .collect::<Vec<_>>();

    if segments.is_empty() {
        "/".to_string()
    } else {
        format!("/{}", segments.join("/"))
    }
}

fn normalize_path_segment(segment: &str) -> String {
    if looks_like_id(segment) {
        return ":id".to_string();
    }

    label_value(segment)
}

fn looks_like_id(segment: &str) -> bool {
    let len = segment.len();
    if len >= 24 {
        return true;
    }
    if len >= 8
        && segment
            .chars()
            .all(|ch| ch.is_ascii_hexdigit() || ch == '-')
    {
        return true;
    }
    len >= 4 && segment.chars().all(|ch| ch.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_normalized_and_bounded() {
        assert_eq!(label_value(" Cable Cut Observed "), "cable-cut-observed");
        assert_eq!(label_value(""), "unknown");
        assert_eq!(label_value(&"a".repeat(80)), "a".repeat(64));
    }

    #[test]
    fn route_fallback_replaces_ids() {
        assert_eq!(
            normalize_path("/api/logical/link/550e8400-e29b-41d4-a716-446655440000"),
            "/api/logical/link/:id"
        );
        assert_eq!(
            normalize_path("/api/packed/cables/hall/1234"),
            "/api/packed/cables/hall/:id"
        );
    }
}
