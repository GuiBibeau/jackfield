//! Embedded portal: include_dir!("portal") served at /, correct MIME types.
//! "/" -> index.html, "dir/" -> dir/index.html, unknown -> 404.html when present.

use axum::extract::Request;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use include_dir::{include_dir, Dir};

static PORTAL: Dir<'_> = include_dir!("$CARGO_MANIFEST_DIR/portal");

fn file_response(status: StatusCode, path: &str, contents: &'static [u8]) -> Response {
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    (
        status,
        [(header::CONTENT_TYPE, mime.as_ref().to_string())],
        contents,
    )
        .into_response()
}

fn not_found() -> Response {
    if let Some(f) = PORTAL.get_file("404.html") {
        return file_response(StatusCode::NOT_FOUND, "404.html", f.contents());
    }
    (
        StatusCode::NOT_FOUND,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8".to_string())],
        "404 — no jack at this address.\n",
    )
        .into_response()
}

pub async fn serve(req: Request) -> Response {
    if req.method() != axum::http::Method::GET && req.method() != axum::http::Method::HEAD {
        return (
            StatusCode::METHOD_NOT_ALLOWED,
            [(header::CONTENT_TYPE, "text/plain; charset=utf-8".to_string())],
            "method not allowed\n",
        )
            .into_response();
    }
    let raw_path = req.uri().path();
    let path = raw_path.trim_start_matches('/');

    // "/" -> index.html; "dir/" -> dir/index.html
    let candidates: Vec<String> = if path.is_empty() {
        vec!["index.html".to_string()]
    } else if raw_path.ends_with('/') {
        vec![format!("{}index.html", path)]
    } else {
        vec![path.to_string(), format!("{}/index.html", path)]
    };

    for candidate in &candidates {
        if let Some(f) = PORTAL.get_file(candidate) {
            return file_response(StatusCode::OK, candidate, f.contents());
        }
    }
    not_found()
}
