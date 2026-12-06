# Conformance

A pinned docker-compose stack that proves spectro works against real
backends, plus the smoke test that asserts it. This is the same stack
the `conformance` CI workflow runs on every pull request.

## Stack

| Service | Image | Role |
| --- | --- | --- |
| Collector | `otel/opentelemetry-collector-contrib:0.166.0` | Receives OTLP on 4317 (gRPC) / 4318 (HTTP), fans out |
| Jaeger | `jaegertracing/jaeger:2.23.0` | Traces, UI on 16686 |
| Prometheus | `prom/prometheus:v3.16.0` | Metrics, scrapes the Collector on 8889, UI on 9090 |
| Loki | `grafana/loki:3.7.11` | Logs, OTLP ingest on 3100 |

All tags are pinned — never `:latest` — so the stack is reproducible.
Jaeger 2.x serves its query API at `/api/v3` (OTLP-shaped JSON), not the
old `/api` paths; the smoke test asserts against v3.
The Collector config is `otel-collector-config.yaml`; Prometheus scrapes
the Collector's prometheus exporter (`prometheus.yml`); Loki runs
single-process on the filesystem (`loki-config.yaml`).

## Run it

```bash
./conformance/smoke-test.sh
```

The script starts the stack, builds and runs the `conformance` example
(`crates/spectro/examples/conformance.rs`) against it, and asserts:

1. a trace with a known trace ID appears in Jaeger, with a server span
   carrying `http.route=/conformance` — the `traceparent` the test
   injected produced a child server span;
2. the example's startup trace appears in Jaeger (looked up by the
   trace ID the example prints) with `http.route=/startup`;
3. the `spectro_conformance_requests_total` counter for this run is
   queryable in Prometheus with value 1;
4. the log marker for this run is queryable in Loki.

The stack is torn down (including its volumes, so no stale data leaks
into the next run) when the script exits. Requires docker compose, curl,
jq, and cargo. Ports 4317, 4318, 8889, 16686, 9090, 3100, and 8080 must
be free.

## Use it by hand

```bash
docker compose -f conformance/docker-compose.yml up -d
OTEL_EXPORTER_OTLP_ENDPOINT=http://127.0.0.1:4318 cargo run -p spectro --example conformance
docker compose -f conformance/docker-compose.yml down -v
```

Then look at the trace in Jaeger at <http://127.0.0.1:16686>,
the metrics in Prometheus at <http://127.0.0.1:9090>, and the logs in
Loki at <http://127.0.0.1:3100>.
