//! The pages a user sees while connecting an application.

use axum::http::{StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use mnemosyne_postgres::{OAuthClient, SignIn};

/// No scripts, and no way to show the page inside another one.
const CONTENT_POLICY: &str =
    "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; frame-ancestors 'none'";

const STYLE: &str = "\
    :root { color-scheme: light dark; }
    body { font: 16px/1.5 system-ui, sans-serif; max-width: 34rem; margin: 10vh auto; padding: 0 1rem; }
    dt { font-size: .875rem; opacity: .7; }
    dd { margin: 0 0 1rem; overflow-wrap: anywhere; }
    button { font: inherit; padding: .5rem 1.25rem; margin-right: .5rem; cursor: pointer; }";

pub fn consent(client: &OAuthClient, sign_in: &SignIn, state: &str) -> Response {
    let name = escape(client.name.as_deref().unwrap_or("An application without a name"));
    let body = format!(
        r#"<h1>Connect to Mnemosyne</h1>
<p><strong>{name}</strong> wants to read and write in Mnemosyne on your behalf. Anyone can choose
this name: continue only if you have just started this, and recognize the address below.</p>
<dl>
<dt>Access will be sent to</dt><dd><strong>{redirect_uri}</strong></dd>
<dt>Requested scopes</dt><dd>{scopes}</dd>
</dl>
<form method="post" action="/consent">
<input type="hidden" name="state" value="{state}">
<button name="decision" value="allow">Allow</button>
<button name="decision" value="deny">Cancel</button>
</form>"#,
        redirect_uri = escape(&sign_in.redirect_uri),
        scopes = escape(&sign_in.scopes.join(", ")),
        state = escape(state),
    );
    page(StatusCode::OK, "Connect to Mnemosyne", &body)
}

pub fn problem(status: StatusCode, message: &str) -> Response {
    let body = format!("<h1>Cannot connect</h1>\n<p>{}</p>", escape(message));
    page(status, "Cannot connect", &body)
}

fn page(status: StatusCode, title: &str, body: &str) -> Response {
    let html = format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}</title>
<style>{STYLE}</style>
</head>
<body>
{body}
</body>
</html>
"#
    );
    let headers = [
        (header::CONTENT_SECURITY_POLICY, CONTENT_POLICY),
        (header::X_FRAME_OPTIONS, "DENY"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::CACHE_CONTROL, "no-store"),
    ];
    (status, headers, Html(html)).into_response()
}

fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            _ => escaped.push(character),
        }
    }
    escaped
}
