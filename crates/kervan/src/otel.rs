//! OpenTelemetry over OTLP/HTTP (feature `otel`): Kervan's spans and metrics go to a collector.
//!
//! ```ignore
//! let _otel = kervan::otel::init("info", "http://localhost:4318", "my-api")?;   // keep it until main returns
//! ```
//!
//! - Spans: one per request (`GET /api/users/{id}`), with the `--explain` steps as its events
//!   (at `debug`: `"info,kervan::step=debug,kervan::sql=debug"`) and one child span per SQL
//!   statement (`kervan::sql`, debug). Statements carry placeholders, never parameter values.
//! - Metrics: the same names as `kervan::metrics`, sent every 60 seconds.
//! - `traceparent` (W3C) continues a trace only from a proxy `AppConfig::client_ip` trusts;
//!   from anyone else a request starts a new trace.

use std::sync::OnceLock;

use opentelemetry::KeyValue;
use opentelemetry::metrics::Histogram;
use opentelemetry::trace::TracerProvider as _;
use opentelemetry_otlp::{MetricExporter, SpanExporter, WithExportConfig};
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::metrics::SdkMeterProvider;
use opentelemetry_sdk::propagation::TraceContextPropagator;
use opentelemetry_sdk::trace::SdkTracerProvider;
use tracing_opentelemetry::OpenTelemetrySpanExt;

use crate::error::Error;

static DURATION: OnceLock<Histogram<f64>> = OnceLock::new();

/// Flushes and stops the exporters when dropped: keep it until `main` returns.
#[must_use = "dropping the guard stops the export"]
pub struct OtelGuard {
    tracer: SdkTracerProvider,
    meter: SdkMeterProvider,
}

impl Drop for OtelGuard {
    fn drop(&mut self) {
        if let Err(error) = self.tracer.shutdown() {
            eprintln!("otel: traces not flushed: {error}");
        }
        if let Err(error) = self.meter.shutdown() {
            eprintln!("otel: metrics not flushed: {error}");
        }
    }
}

/// Installs the log output of `kervan::logging::init(directive)` plus [`layer`] with the same
/// filter, exporting to the collector at `endpoint` (OTLP/HTTP, e.g. `http://localhost:4318`;
/// `/v1/traces` and `/v1/metrics` are added) as service `service_name`.
pub fn init(directive: &str, endpoint: &str, service_name: &'static str) -> Result<OtelGuard, Error> {
    use tracing_subscriber::Layer;
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;

    let (otel, guard) = layer(endpoint, service_name)?;
    let filter = || {
        tracing_subscriber::EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(directive))
    };
    let _ = tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .with_writer(std::io::stderr)
                .with_filter(filter()),
        )
        .with(otel.with_filter(filter()))
        .with(crate::inspector::log_layer())
        .try_init();
    Ok(guard)
}

/// The OpenTelemetry layer alone, for a subscriber you build yourself; also sets the global meter
/// provider and the W3C trace context propagator.
pub fn layer<S>(
    endpoint: &str,
    service_name: &'static str,
) -> Result<(impl tracing_subscriber::Layer<S>, OtelGuard), Error>
where
    S: tracing::Subscriber + for<'span> tracing_subscriber::registry::LookupSpan<'span>,
{
    let endpoint = endpoint.trim_end_matches('/');
    let config = |e: opentelemetry_otlp::ExporterBuildError| Error::Config(format!("otel: {e}"));
    let resource = Resource::builder().with_service_name(service_name).build();
    let spans = SpanExporter::builder()
        .with_http()
        .with_endpoint(format!("{endpoint}/v1/traces"))
        .build()
        .map_err(config)?;
    let tracer = SdkTracerProvider::builder()
        .with_batch_exporter(spans)
        .with_resource(resource.clone())
        .build();
    let metrics = MetricExporter::builder()
        .with_http()
        .with_endpoint(format!("{endpoint}/v1/metrics"))
        .build()
        .map_err(config)?;
    let meter = SdkMeterProvider::builder()
        .with_periodic_exporter(metrics)
        .with_resource(resource)
        .build();
    opentelemetry::global::set_text_map_propagator(TraceContextPropagator::new());
    opentelemetry::global::set_meter_provider(meter.clone());
    let _ = DURATION.set(
        opentelemetry::global::meter("kervan")
            .f64_histogram("kervan_request_seconds")
            .with_unit("s")
            .with_description("HTTP request duration by route template and method.")
            .with_boundaries(crate::metrics::BUCKETS.to_vec())
            .build(),
    );
    let layer = tracing_opentelemetry::layer().with_tracer(tracer.tracer("kervan"));
    Ok((layer, OtelGuard { tracer, meter }))
}

/// Makes `span` a child of the `traceparent` in `headers`, if there is one.
pub(crate) fn continue_trace(span: &tracing::Span, headers: &axum::http::HeaderMap) {
    struct Headers<'a>(&'a axum::http::HeaderMap);
    impl opentelemetry::propagation::Extractor for Headers<'_> {
        fn get(&self, key: &str) -> Option<&str> {
            self.0.get(key).and_then(|v| v.to_str().ok())
        }
        fn keys(&self) -> Vec<&str> {
            self.0.keys().map(|k| k.as_str()).collect()
        }
    }
    let parent = opentelemetry::global::get_text_map_propagator(|p| p.extract(&Headers(headers)));
    let _ = span.set_parent(parent);
}

/// Records a request duration on the OTLP histogram (after `init`).
pub(crate) fn record_request(route: &str, method: &str, status: u16, seconds: f64) {
    if let Some(histogram) = DURATION.get() {
        histogram.record(
            seconds,
            &[
                KeyValue::new("route", route.to_string()),
                KeyValue::new("method", method.to_string()),
                KeyValue::new("status", i64::from(status)),
            ],
        );
    }
}

/// The counters and gauges of `kervan::metrics`, read at each export. Registered by `serve`.
pub(crate) fn observe(db: crate::db::Database, search: Option<crate::search::SearchRuntime>) {
    let meter = opentelemetry::global::meter("kervan");
    let read = move || crate::metrics::snapshot(&db, search.as_ref());
    let read = std::sync::Arc::new(read);
    let requests = std::sync::Arc::clone(&read);
    let _ = meter
        .u64_observable_counter("kervan_requests_total")
        .with_description("HTTP requests by route template, method and status.")
        .with_callback(move |o| {
            for (route, method, status, count) in requests().requests {
                o.observe(
                    count,
                    &[
                        KeyValue::new("route", route),
                        KeyValue::new("method", method),
                        KeyValue::new("status", i64::from(status)),
                    ],
                );
            }
        })
        .build();
    type Pick = fn(&crate::metrics::Snapshot) -> u64;
    let gauges: [(&'static str, Pick); 8] = [
        ("kervan_db_pool_connections", |s| s.pool_size),
        ("kervan_db_pool_idle", |s| s.pool_idle),
        ("kervan_cache_hits_total", |s| s.cache_hits),
        ("kervan_cache_misses_total", |s| s.cache_misses),
        ("kervan_cache_errors_total", |s| s.cache_errors),
        ("kervan_search_queue_depth", |s| s.search_queue),
        ("kervan_events_running", |s| s.events_running),
        ("kervan_events_failed_total", |s| s.events_failed),
    ];
    for (name, pick) in gauges {
        let read = std::sync::Arc::clone(&read);
        let _ = meter
            .u64_observable_gauge(name)
            .with_callback(move |o| o.observe(pick(&read()), &[]))
            .build();
    }
}
