//! jackfield — gateway + tool router for AI agents.
//! Jack in once. Reach every tool.

pub mod api;
pub mod billing;
pub mod catalog;
pub mod config;
pub mod db;
pub mod error;
pub mod exec;
pub mod mcp;
pub mod obs;
pub mod portal;
pub mod ratelimit;
pub mod state;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Default outbound User-Agent for all reqwest traffic.
pub const USER_AGENT: &str = "jackfield/0.1 (+https://jackfield.dev)";
