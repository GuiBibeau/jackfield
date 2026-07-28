//! Config from env (JF_* prefix) plus the two boot-generated secrets.

use rand::Rng;
use std::path::PathBuf;

pub const DEFAULT_DATABASE_URL: &str = "postgres://jackfield:jackfield@127.0.0.1:5433/jackfield";

#[derive(Debug, Clone)]
pub struct Config {
    pub port: u16,
    pub database_url: String,
    pub dev_mode: bool,
    pub admin_token: String,
    /// true when the admin token was generated at boot (so we print it).
    pub admin_token_generated: bool,
    pub facilitator_url: Option<String>,
    pub payto: String,
    pub network: String,
    pub rpc_url: String,
    pub allow_private: bool,
    pub log_format: String,
    /// Dev facilitator bearer: payloads with `payload.devToken == dev_pay_token`
    /// verify successfully in dev mode. Printed at boot.
    pub dev_pay_token: String,
    pub catalog_dir: PathBuf,
}

fn env_var(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.is_empty())
}

fn bool_env(key: &str, default: bool) -> bool {
    match env_var(key) {
        Some(v) => matches!(v.as_str(), "1" | "true" | "yes" | "on"),
        None => default,
    }
}

pub fn random_token(len: usize) -> String {
    const CHARS: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let mut rng = rand::thread_rng();
    (0..len)
        .map(|_| CHARS[rng.gen_range(0..CHARS.len())] as char)
        .collect()
}

impl Config {
    pub fn from_env() -> Config {
        let port = env_var("JF_PORT")
            .and_then(|v| v.parse::<u16>().ok())
            .unwrap_or(8402);
        let (admin_token, admin_token_generated) = match env_var("JF_ADMIN_TOKEN") {
            Some(t) => (t, false),
            None => (format!("jf_admin_{}", random_token(32)), true),
        };
        Config {
            port,
            database_url: env_var("JF_DATABASE_URL")
                .unwrap_or_else(|| DEFAULT_DATABASE_URL.to_string()),
            dev_mode: bool_env("JF_DEV_MODE", true),
            admin_token,
            admin_token_generated,
            facilitator_url: env_var("JF_FACILITATOR_URL"),
            payto: env_var("JF_PAYTO")
                .unwrap_or_else(|| "11111111111111111111111111111111".to_string()),
            network: env_var("JF_NETWORK").unwrap_or_else(|| "solana".to_string()),
            rpc_url: env_var("JF_RPC_URL")
                .unwrap_or_else(|| "https://api.mainnet-beta.solana.com".to_string()),
            allow_private: bool_env("JF_ALLOW_PRIVATE", false),
            log_format: env_var("JF_LOG_FORMAT").unwrap_or_else(|| "pretty".to_string()),
            dev_pay_token: format!("jf_pay_{}", random_token(24)),
            catalog_dir: PathBuf::from(
                env_var("JF_CATALOG_DIR").unwrap_or_else(|| "./catalog".to_string()),
            ),
        }
    }

    /// A throwaway config for tests.
    pub fn for_tests(database_url: String) -> Config {
        Config {
            port: 0,
            database_url,
            dev_mode: true,
            admin_token: "test-admin-token".into(),
            admin_token_generated: false,
            facilitator_url: None,
            payto: "11111111111111111111111111111111".into(),
            network: "solana".into(),
            rpc_url: "https://api.mainnet-beta.solana.com".into(),
            allow_private: false,
            log_format: "pretty".into(),
            dev_pay_token: "test-dev-pay-token".into(),
            catalog_dir: PathBuf::from("./catalog"),
        }
    }
}
