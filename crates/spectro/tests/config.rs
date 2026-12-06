//! Integration tests for the public config API: what a downstream user
//! sees. Unit tests inside `src/` cover the internals and the resolved
//! values; these tests exercise the crate exactly as a dependency would.
//!
//! No test in this file calls `init()`: the global subscriber can only be
//! initialized once per process, and that is covered by the init tests.

use spectro::{
    Config, Credentials, Exporter, Format, Level, LogsConfig, MetricsConfig, ParentBased, Protocol,
    Sampling, TracingConfig,
};

#[test]
fn builder_defaults_build() {
    assert!(Config::builder().build().is_ok());
}

#[test]
fn builder_with_service_info_builds() {
    let config = Config::builder()
        .service_name("test-svc")
        .service_version("1.0.0")
        .environment("test")
        .build();
    assert!(config.is_ok());
}

#[test]
fn builder_with_exporter_builds() {
    let config = Config::builder()
        .exporter(
            Exporter::builder()
                .endpoint("https://otel.example.com:4318")
                .bearer_token("my-token")
                .build(),
        )
        .build();
    assert!(config.is_ok());
}

#[test]
fn builder_disable_signals_builds() {
    let config = Config::builder().disable_tracing().disable_logging().disable_metrics().build();
    assert!(config.is_ok());
}

#[test]
fn sub_config_builders_build() {
    let _tracing = TracingConfig::builder().sampling(Sampling::TraceIdRatio(0.1)).build();
    let _metrics =
        MetricsConfig::builder().export_interval(std::time::Duration::from_secs(15)).build();
    let _logs = LogsConfig::builder().build();
    let _exporter = Exporter::builder()
        .endpoint("http://localhost:4318")
        .protocol(Protocol::HttpProtobuf)
        .header("x-api-key", "secret")
        .build();
}

#[test]
fn parent_based_default_is_always_on_root() {
    let parent = ParentBased::default();
    assert_eq!(*parent.root, Sampling::AlwaysOn);
    assert_eq!(*parent.remote_parent_sampled, Sampling::AlwaysOn);
    assert_eq!(*parent.remote_parent_not_sampled, Sampling::AlwaysOff);
    assert_eq!(*parent.local_parent_sampled, Sampling::AlwaysOn);
    assert_eq!(*parent.local_parent_not_sampled, Sampling::AlwaysOff);
}

#[test]
fn protocol_parsing() {
    assert_eq!("grpc".parse::<Protocol>().unwrap(), Protocol::Grpc);
    assert_eq!("http/protobuf".parse::<Protocol>().unwrap(), Protocol::HttpProtobuf);
    assert_eq!("http/json".parse::<Protocol>().unwrap(), Protocol::HttpJson);
    assert!("invalid".parse::<Protocol>().is_err());
}

#[test]
fn level_parsing_and_ordering() {
    assert_eq!("info".parse::<Level>().unwrap(), Level::Info);
    assert_eq!("WARNING".parse::<Level>().unwrap(), Level::Warn);
    assert!("invalid".parse::<Level>().is_err());
    assert!(Level::Trace < Level::Debug);
    assert!(Level::Debug < Level::Info);
    assert!(Level::Info < Level::Warn);
    assert!(Level::Warn < Level::Error);
}

#[test]
fn format_and_credentials_construct() {
    let _ = Format::Json;
    let _ = Credentials::Bearer("token".to_string());
    let _ = Credentials::Basic { username: "user".to_string(), password: "pass".to_string() };
}
