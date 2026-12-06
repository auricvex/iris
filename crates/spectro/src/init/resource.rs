//! The `OTel` resource: service identity plus best-effort detectors.

#[cfg(any(feature = "traces", feature = "logs", feature = "metrics"))]
use opentelemetry::KeyValue;
#[cfg(any(feature = "traces", feature = "logs", feature = "metrics"))]
use opentelemetry_sdk::Resource;

#[cfg(any(feature = "traces", feature = "logs", feature = "metrics"))]
use crate::config::Config;

/// Build the `OTel` resource from the resolved configuration.
///
/// The service name is resolved builder > env var > default before this
/// runs, so setting it here cannot silently defeat an env var.
///
/// Detection runs first: `Resource::builder()` already includes the
/// SDK-provided, telemetry, and env detectors
/// (`OTEL_RESOURCE_ATTRIBUTES` / `OTEL_SERVICE_NAME`), and the host, OS,
/// process, container, and Kubernetes detectors are added here. The
/// detectors are best-effort — a detector that finds nothing returns an
/// empty resource, so init never fails because of one — and the explicit
/// attributes below are merged after them, so they win on conflicts.
/// Cloud detectors (AWS/GCP/Azure) are deliberately absent: they are
/// Collector-side (see the design plan, N5).
#[cfg(any(feature = "traces", feature = "logs", feature = "metrics"))]
pub(crate) fn build_resource(config: &Config) -> Resource {
    let mut builder = Resource::builder()
        .with_detector(Box::new(opentelemetry_resource_detectors::OsResourceDetector))
        .with_detector(Box::new(opentelemetry_resource_detectors::HostResourceDetector::default()))
        .with_detector(Box::new(opentelemetry_resource_detectors::ProcessResourceDetector))
        .with_detector(Box::new(opentelemetry_resource_detectors::ContainerResourceDetector))
        .with_detector(Box::new(opentelemetry_resource_detectors::K8sResourceDetector))
        .with_service_name(config.service_name.clone())
        .with_attribute(KeyValue::new("service.version", config.service_version.clone()))
        .with_attribute(KeyValue::new("deployment.environment.name", config.environment.clone()));
    if let Some(namespace) = &config.service_namespace {
        builder = builder.with_attribute(KeyValue::new("service.namespace", namespace.clone()));
    }
    // A service instance id is always set: the configured one, or a
    // freshly generated UUID when none was given.
    let instance_id =
        config.service_instance_id.clone().unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    builder = builder.with_attribute(KeyValue::new("service.instance.id", instance_id));
    for (key, value) in &config.custom_attributes {
        builder = builder.with_attribute(KeyValue::new(key.clone(), value.clone()));
    }
    builder.build()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Read one string resource attribute, if present.
    #[cfg(any(feature = "traces", feature = "logs", feature = "metrics"))]
    fn resource_string(resource: &Resource, key: &str) -> Option<String> {
        match resource.get(&opentelemetry::Key::from(key.to_string()))? {
            opentelemetry::Value::String(value) => Some(value.as_ref().to_string()),
            _ => None,
        }
    }

    #[test]
    #[cfg(any(feature = "traces", feature = "logs", feature = "metrics"))]
    fn resource_carries_identity_and_detected_attributes() {
        let config = Config::builder()
            .service_name("test-svc")
            .service_version("1.2.3")
            .environment("staging")
            .namespace("team-a")
            .attribute("custom.key", "custom-value")
            .build()
            .unwrap();
        let resource = build_resource(&config);
        assert_eq!(resource_string(&resource, "service.name").as_deref(), Some("test-svc"));
        assert_eq!(resource_string(&resource, "service.version").as_deref(), Some("1.2.3"));
        assert_eq!(
            resource_string(&resource, "deployment.environment.name").as_deref(),
            Some("staging")
        );
        assert_eq!(resource_string(&resource, "service.namespace").as_deref(), Some("team-a"));
        assert_eq!(resource_string(&resource, "custom.key").as_deref(), Some("custom-value"));
        // Detected attributes: host, OS, and process are always present
        // on a real machine, and the instance id is generated.
        assert!(resource_string(&resource, "host.name").is_some());
        assert!(resource_string(&resource, "os.type").is_some());
        assert!(
            resource.get(&opentelemetry::Key::new("process.pid")).is_some(),
            "process.pid is an integer attribute, not a string"
        );
        let instance_id = resource_string(&resource, "service.instance.id")
            .expect("service.instance.id is always set");
        assert_eq!(instance_id.len(), 36, "a generated UUID: {instance_id}");
        assert_eq!(instance_id.matches('-').count(), 4);
    }

    #[test]
    #[cfg(any(feature = "traces", feature = "logs", feature = "metrics"))]
    fn resource_instance_id_is_stable_when_configured() {
        let config = Config::builder().instance_id("i-123").build().unwrap();
        let resource = build_resource(&config);
        assert_eq!(resource_string(&resource, "service.instance.id").as_deref(), Some("i-123"));
    }
}
