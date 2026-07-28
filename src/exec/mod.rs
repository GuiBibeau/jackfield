//! Executor dispatch. REST and MCP both call [`execute_tool`].

pub mod builtin;
pub mod http;

use crate::catalog::manifest::ExecutorSpec;
use crate::catalog::CatalogTool;
use crate::state::AppState;
use serde_json::Value;
use std::time::Duration;

#[derive(Debug)]
pub enum ExecError {
    Timeout,
    Upstream {
        status: Option<u16>,
        message: String,
        body_snippet: Option<String>,
    },
    Execution(String),
    Internal(String),
}

impl ExecError {
    pub fn execution(msg: impl Into<String>) -> ExecError {
        ExecError::Execution(msg.into())
    }
}

pub async fn execute_tool(
    state: &AppState,
    tool: &CatalogTool,
    args: &Value,
) -> Result<Value, ExecError> {
    let m = &tool.manifest;
    let fut = async {
        match &m.executor {
            ExecutorSpec::Builtin { handler, config } => {
                builtin::invoke(state, handler, config, args).await
            }
            ExecutorSpec::Http { config } => http::run_http_tool(state, config, args).await,
            ExecutorSpec::Wasm { .. } => Err(ExecError::Execution(
                "wasm executor is not implemented yet (v2 roadmap: third-party tools)".into(),
            )),
        }
    };
    match tokio::time::timeout(Duration::from_millis(m.timeout_ms), fut).await {
        Ok(r) => r,
        Err(_) => Err(ExecError::Timeout),
    }
}
