//! Hand-rolled metrics registry rendered as Prometheus text, plus the
//! invocation audit writer.

use crate::db::{now_rfc3339, Db};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

pub const LATENCY_BUCKETS_MS: [f64; 11] = [
    5.0, 10.0, 25.0, 50.0, 100.0, 250.0, 500.0, 1000.0, 2500.0, 5000.0, 10000.0,
];

#[derive(Default)]
struct Histogram {
    bucket_counts: [u64; 11],
    count: u64,
    sum: f64,
}

#[derive(Default)]
pub struct Metrics {
    invocations: Mutex<BTreeMap<(String, String), u64>>,
    latency: Mutex<Histogram>,
    credits_charged_micro_total: AtomicU64,
    payments: Mutex<BTreeMap<(String, String), u64>>,
    http_requests: Mutex<BTreeMap<(String, u16), u64>>,
}

impl Metrics {
    pub fn new() -> Metrics {
        Metrics::default()
    }

    pub fn record_invocation(&self, tool: &str, status: &str, latency_ms: f64, credits_micro: u64) {
        if let Ok(mut m) = self.invocations.lock() {
            *m.entry((tool.to_string(), status.to_string())).or_insert(0) += 1;
        }
        if let Ok(mut h) = self.latency.lock() {
            for (i, b) in LATENCY_BUCKETS_MS.iter().enumerate() {
                if latency_ms <= *b {
                    h.bucket_counts[i] += 1;
                }
            }
            h.count += 1;
            h.sum += latency_ms;
        }
        self.credits_charged_micro_total
            .fetch_add(credits_micro, Ordering::Relaxed);
    }

    pub fn record_payment(&self, network: &str, outcome: &str) {
        if let Ok(mut m) = self.payments.lock() {
            *m.entry((network.to_string(), outcome.to_string()))
                .or_insert(0) += 1;
        }
    }

    pub fn record_http(&self, route: &str, code: u16) {
        if let Ok(mut m) = self.http_requests.lock() {
            *m.entry((route.to_string(), code)).or_insert(0) += 1;
        }
    }

    pub fn render(&self, uptime_s: u64) -> String {
        let mut out = String::with_capacity(4096);
        out.push_str("# HELP invocations_total Tool invocations by tool and status.\n");
        out.push_str("# TYPE invocations_total counter\n");
        if let Ok(m) = self.invocations.lock() {
            for ((tool, status), v) in m.iter() {
                out.push_str(&format!(
                    "invocations_total{{tool=\"{}\",status=\"{}\"}} {}\n",
                    escape_label(tool),
                    escape_label(status),
                    v
                ));
            }
        }
        out.push_str("# HELP invoke_latency_ms Invoke latency in milliseconds.\n");
        out.push_str("# TYPE invoke_latency_ms histogram\n");
        if let Ok(h) = self.latency.lock() {
            for (i, b) in LATENCY_BUCKETS_MS.iter().enumerate() {
                out.push_str(&format!(
                    "invoke_latency_ms_bucket{{le=\"{}\"}} {}\n",
                    b, h.bucket_counts[i]
                ));
            }
            out.push_str(&format!(
                "invoke_latency_ms_bucket{{le=\"+Inf\"}} {}\n",
                h.count
            ));
            out.push_str(&format!("invoke_latency_ms_sum {}\n", h.sum));
            out.push_str(&format!("invoke_latency_ms_count {}\n", h.count));
        }
        out.push_str("# HELP credits_charged_micro_total Total microcredits charged.\n");
        out.push_str("# TYPE credits_charged_micro_total counter\n");
        out.push_str(&format!(
            "credits_charged_micro_total {}\n",
            self.credits_charged_micro_total.load(Ordering::Relaxed)
        ));
        out.push_str("# HELP payments_total x402 payments by network and outcome.\n");
        out.push_str("# TYPE payments_total counter\n");
        if let Ok(m) = self.payments.lock() {
            for ((network, outcome), v) in m.iter() {
                out.push_str(&format!(
                    "payments_total{{network=\"{}\",outcome=\"{}\"}} {}\n",
                    escape_label(network),
                    escape_label(outcome),
                    v
                ));
            }
        }
        out.push_str("# HELP http_requests_total HTTP requests by route and status code.\n");
        out.push_str("# TYPE http_requests_total counter\n");
        if let Ok(m) = self.http_requests.lock() {
            for ((route, code), v) in m.iter() {
                out.push_str(&format!(
                    "http_requests_total{{route=\"{}\",code=\"{}\"}} {}\n",
                    escape_label(route),
                    code,
                    v
                ));
            }
        }
        out.push_str("# HELP jackfield_uptime_seconds Process uptime in seconds.\n");
        out.push_str("# TYPE jackfield_uptime_seconds gauge\n");
        out.push_str(&format!("jackfield_uptime_seconds {}\n", uptime_s));
        out
    }
}

fn escape_label(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n")
}

/// One invocation audit row.
pub struct AuditRow<'a> {
    pub key_id: Option<&'a str>,
    pub tool: &'a str,
    pub status: &'a str,
    pub http_status: u16,
    pub credits_micro: i64,
    pub latency_ms: u64,
    pub error_code: Option<&'a str>,
    pub source: &'a str,
    pub args_bytes: usize,
    pub result_bytes: usize,
    pub request_id: &'a str,
}

pub fn write_audit(db: &Db, row: &AuditRow<'_>) {
    let id = uuid::Uuid::now_v7().to_string();
    let ts = now_rfc3339();
    let res = db.with(|conn| {
        conn.execute(
            "INSERT INTO invocations (id, ts, key_id, tool, status, http_status, credits_micro, latency_ms, error_code, source, args_bytes, result_bytes, request_id)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
            rusqlite::params![
                id,
                ts,
                row.key_id,
                row.tool,
                row.status,
                row.http_status,
                row.credits_micro,
                row.latency_ms as i64,
                row.error_code,
                row.source,
                row.args_bytes as i64,
                row.result_bytes as i64,
                row.request_id,
            ],
        )
    });
    if let Err(e) = res {
        tracing::warn!(error = %e, "failed to write invocation audit row");
    }
}

pub fn write_payment(db: &Db, network: &str, outcome: &str, amount_atomic: &str, tx: Option<&str>, resource: &str) {
    let id = uuid::Uuid::now_v7().to_string();
    let ts = now_rfc3339();
    let res = db.with(|conn| {
        conn.execute(
            "INSERT INTO payments (id, ts, network, outcome, amount_atomic, tx, resource) VALUES (?1,?2,?3,?4,?5,?6,?7)",
            rusqlite::params![id, ts, network, outcome, amount_atomic, tx, resource],
        )
    });
    if let Err(e) = res {
        tracing::warn!(error = %e, "failed to write payment row");
    }
}
