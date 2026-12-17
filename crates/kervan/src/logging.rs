//! Optional logging shortcut. Kervan logs through `tracing`; install any subscriber you like, or:
//!
//! ```ignore
//! kervan::logging::init("info");          // or "kervan=debug" to see every handler step
//! ```
//!
//! | Level | Content |
//! |---|---|
//! | error | internal errors (with detail), failed events |
//! | warn | build warnings, dropped invalid headers |
//! | info | route list at startup |
//! | debug | every handler step (`kervan::step`) |
//! | trace | generated SQL (`kervan::sql`) |

/// Installs a formatting subscriber writing to stderr, with an `EnvFilter` directive (`RUST_LOG` wins if set),
/// and the inspector's log layer (`kervan::inspector::log_layer`, which does nothing without
/// `Api::inspector`). Calling it twice is harmless.
pub fn init(directive: &str) {
    use tracing_subscriber::Layer;
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;

    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(directive));
    let _ = tracing_subscriber::registry()
        // stderr: stdout is the protocol stream of `kervan mcp serve`.
        .with(
            tracing_subscriber::fmt::layer()
                .with_writer(std::io::stderr)
                .with_filter(filter),
        )
        .with(crate::inspector::log_layer())
        .try_init();
}
