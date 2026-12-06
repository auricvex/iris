#!/usr/bin/env bash
# Conformance smoke test for spectro.
#
# Starts the pinned Collector/Jaeger/Prometheus/Loki stack, runs the
# `conformance` example against it, and asserts the telemetry arrives:
#   1. a trace with a known trace ID appears in Jaeger, with a server span
#      carrying `http.route=/conformance` (the `traceparent` the test
#      injected produced a child server span);
#   2. the example's startup trace appears in Jaeger with
#      `http.route=/startup`;
#   3. the `spectro_conformance_requests_total` counter for this run is
#      queryable in Prometheus with value 1;
#   4. the log marker for this run is queryable in Loki.
#
# Jaeger 2.x serves its query API at /api/v3 (OTLP-shaped JSON), not the
# old /api paths.
#
# Usage: ./conformance/smoke-test.sh (from anywhere; it finds the repo root
# from its own path). Requires docker compose, curl, jq, and cargo.
# Exits non-zero on any failed assertion. The stack is torn down
# (including its volumes, so no stale data leaks into the next run) on exit.
set -euo pipefail

DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$DIR/.." && pwd)"
COMPOSE_FILE="$DIR/docker-compose.yml"
LOG="$(mktemp)"
FAILED=0
LAST_RESPONSE=""

cleanup() {
    docker compose -f "$COMPOSE_FILE" down -v >/dev/null 2>&1 || true
    rm -f "$LOG"
}
trap cleanup EXIT

fail() {
    echo "FAIL: $1"
    FAILED=1
}

# Run a check function until it succeeds or 60s pass.
retry() {
    local description="$1"
    shift
    local deadline=$((SECONDS + 60))
    while true; do
        if "$@" >/dev/null 2>&1; then
            echo "PASS: $description"
            return 0
        fi
        if [ "$SECONDS" -ge "$deadline" ]; then
            fail "$description"
            echo "  last response: $LAST_RESPONSE"
            return 0
        fi
        sleep 2
    done
}

# Wait for an HTTP endpoint to answer with the expected status.
wait_for() {
    local name="$1" url="$2" expected="$3"
    local deadline=$((SECONDS + 60))
    while true; do
        local status
        status="$(curl -s -o /dev/null -w '%{http_code}' "$url" || true)"
        if [ "$status" = "$expected" ]; then
            echo "ready: $name"
            return 0
        fi
        if [ "$SECONDS" -ge "$deadline" ]; then
            fail "$name did not become ready (last status: $status)"
            return 1
        fi
        sleep 2
    done
}

# A Jaeger v3 trace has the spans at .result.resourceSpans[].scopeSpans[].spans[].
check_jaeger_trace() {
    LAST_RESPONSE="$(curl -s "http://127.0.0.1:16686/api/v3/traces/$TRACE_ID")"
    [ "$(echo "$LAST_RESPONSE" | jq -r '[.result.resourceSpans[].scopeSpans[].spans[].attributes[]? | select(.key == "http.route" and .value.stringValue == "/conformance")] | length')" -gt 0 ]
}

check_jaeger_startup() {
    LAST_RESPONSE="$(curl -s "http://127.0.0.1:16686/api/v3/traces/$STARTUP_TRACE_ID")"
    [ "$(echo "$LAST_RESPONSE" | jq -r '[.result.resourceSpans[].scopeSpans[].spans[].attributes[]? | select(.key == "http.route" and .value.stringValue == "/startup")] | length')" -gt 0 ]
}

check_prometheus() {
    LAST_RESPONSE="$(curl -s -G 'http://127.0.0.1:9090/api/v1/query' --data-urlencode "query=spectro_conformance_requests_total{run_id=\"$RUN_ID\"}")"
    [ "$(echo "$LAST_RESPONSE" | jq -r '.data.result | length')" -eq 1 ] || return 1
    [ "$(echo "$LAST_RESPONSE" | jq -r '.data.result[0].value[1]')" = "1" ]
}

check_loki() {
    local start end
    start="$(($(date +%s) - 600))000000000"
    end="$(($(date +%s) + 60))000000000"
    LAST_RESPONSE="$(curl -s -G 'http://127.0.0.1:3100/loki/api/v1/query_range' \
        --data-urlencode 'query={service_name="spectro-conformance"} |= "spectro-conformance-marker"' \
        --data-urlencode "start=$start" --data-urlencode "end=$end" --data-urlencode 'limit=10')"
    [ "$(echo "$LAST_RESPONSE" | jq -r '.data.result | length')" -gt 0 ]
}

command -v docker >/dev/null || { echo "docker is required" >&2; exit 1; }
command -v curl >/dev/null || { echo "curl is required" >&2; exit 1; }
command -v jq >/dev/null || { echo "jq is required" >&2; exit 1; }
docker compose version >/dev/null || { echo "docker compose is required" >&2; exit 1; }

for port in 4317 4318 8889 16686 9090 3100 8080; do
    if ss -ltn "sport = :$port" 2>/dev/null | grep -q ":$port"; then
        echo "port $port is already in use; stop whatever holds it first" >&2
        exit 1
    fi
done

RUN_ID="conformance-$(date +%s)"
TRACE_ID="$(head -c 16 /dev/urandom | od -An -tx1 | tr -d ' \n')"
SPAN_ID="$(head -c 8 /dev/urandom | od -An -tx1 | tr -d ' \n')"
[ "${#TRACE_ID}" -eq 32 ] || { echo "could not generate a trace id" >&2; exit 1; }
[ "${#SPAN_ID}" -eq 16 ] || { echo "could not generate a span id" >&2; exit 1; }
echo "run: $RUN_ID trace: $TRACE_ID"

docker compose -f "$COMPOSE_FILE" up -d
wait_for "collector" "http://127.0.0.1:4318/" "404"
wait_for "jaeger" "http://127.0.0.1:16686/api/v3/services" "200"
wait_for "prometheus" "http://127.0.0.1:9090/-/ready" "200"
wait_for "loki" "http://127.0.0.1:3100/ready" "200"

cargo build --locked --example conformance --manifest-path "$ROOT/Cargo.toml"

OTEL_EXPORTER_OTLP_ENDPOINT="http://127.0.0.1:4318" \
    CONFORMANCE_RUN_ID="$RUN_ID" CONFORMANCE_PORT=8080 CONFORMANCE_RUN_SECONDS=25 \
    "$ROOT/target/debug/examples/conformance" >"$LOG" 2>&1 &
EXAMPLE_PID=$!

deadline=$((SECONDS + 30))
while ! grep -q "^ready " "$LOG" 2>/dev/null; do
    if ! kill -0 "$EXAMPLE_PID" 2>/dev/null; then
        echo "FAIL: example exited before becoming ready"
        cat "$LOG"
        exit 1
    fi
    if [ "$SECONDS" -ge "$deadline" ]; then
        echo "FAIL: example did not become ready"
        cat "$LOG"
        exit 1
    fi
    sleep 1
done
echo "example ready"

curl -s -o /dev/null -w '%{http_code}\n' -H "traceparent: 00-$TRACE_ID-$SPAN_ID-01" \
    "http://127.0.0.1:8080/" | grep -q "^200$" || { echo "FAIL: request with traceparent did not return 200"; cat "$LOG"; exit 1; }
echo "request with traceparent returned 200"

if ! wait "$EXAMPLE_PID"; then
    echo "FAIL: example exited non-zero"
    cat "$LOG"
    exit 1
fi
echo "example finished"
cat "$LOG"

STARTUP_TRACE_ID="$(grep -o 'startup trace_id=[0-9a-f]*' "$LOG" | head -1 | cut -d= -f2)"
[ -n "$STARTUP_TRACE_ID" ] || { echo "FAIL: no startup trace id in example log"; exit 1; }
echo "startup trace: $STARTUP_TRACE_ID"
if grep -q "handled trace_id=$TRACE_ID" "$LOG"; then
    echo "PASS: handled request carried the injected trace id"
else
    fail "handled request did not carry the injected trace id"
fi

# The Collector forwards asynchronously; give it a moment before asserting.
sleep 5
retry "trace $TRACE_ID in Jaeger with http.route=/conformance" check_jaeger_trace
retry "startup trace $STARTUP_TRACE_ID in Jaeger with http.route=/startup" check_jaeger_startup
retry "counter spectro_conformance_requests_total{run_id=\"$RUN_ID\"} == 1 in Prometheus" check_prometheus
retry "log marker in Loki" check_loki

if [ "$FAILED" -ne 0 ]; then
    echo "conformance smoke test FAILED"
    exit 1
fi
echo "conformance smoke test PASSED"
