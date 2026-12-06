//! OTLP protocol for exporting telemetry data.

use std::str::FromStr;

/// OTLP protocol for exporting telemetry data.
///
/// Non-exhaustive: new protocols may be added in a minor release, so
/// match on it with a wildcard arm.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Protocol {
    /// HTTP/protobuf protocol (default, better firewall compatibility).
    #[default]
    HttpProtobuf,
    /// gRPC protocol (more efficient for high-volume telemetry).
    Grpc,
    /// HTTP/JSON protocol (for proxies and collectors that need JSON).
    HttpJson,
}

impl Protocol {
    /// Returns the string representation used in configuration and logs.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::HttpProtobuf => "http/protobuf",
            Self::Grpc => "grpc",
            Self::HttpJson => "http/json",
        }
    }
}

impl FromStr for Protocol {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "http" | "http/protobuf" => Ok(Self::HttpProtobuf),
            "grpc" => Ok(Self::Grpc),
            "http/json" => Ok(Self::HttpJson),
            other => Err(format!("unknown OTLP protocol: {other}")),
        }
    }
}

impl std::fmt::Display for Protocol {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_parsing() {
        assert_eq!("grpc".parse::<Protocol>().unwrap(), Protocol::Grpc);
        assert_eq!("http".parse::<Protocol>().unwrap(), Protocol::HttpProtobuf);
        assert_eq!("http/protobuf".parse::<Protocol>().unwrap(), Protocol::HttpProtobuf);
        assert_eq!("HTTP/JSON".parse::<Protocol>().unwrap(), Protocol::HttpJson);
        assert!("invalid".parse::<Protocol>().is_err());
    }
}
