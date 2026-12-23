//! The MCP server: tools for agents over streamable HTTP, at `/mcp`.
//!
//! Every request is answered on its own, without a session.

mod access;
mod arguments;
mod oauth;
mod tool;
mod tools;

use std::sync::{Arc, LazyLock};

use axum::Router;
use axum::http::request::Parts;
use axum::middleware;
use mnemosyne_core::App;
use mnemosyne_core::ports::Authenticator;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, Implementation, ListToolsResult,
    PaginatedRequestParams, ServerCapabilities, ServerConfig,
};
use rmcp::service::{MaybeSendFuture, RequestContext};
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData, RoleServer, ServerHandler};

use self::access::{Access, Gate};
pub use self::oauth::OAuth;
use self::tool::{Call, Tool, failed};
use crate::body;
use crate::config::Settings;
use crate::rest::RateLimiter;

const INSTRUCTIONS: &str = "GitHub context & memory layer. Tools answer questions about indexed \
    repositories: documentation, OpenSpec changes, issues, pull requests, engineering metrics, \
    and task-specific context packs. Repositories are addressed by full name (owner/name). All \
    tools require a CyberdyneAuth bearer token with the 'mnemosyne' entitlement, or a Mnemosyne \
    API key.";

/// The longest argument has 8000 characters.
const MAX_BODY_BYTES: usize = 256 * 1024;

static TOOLS: LazyLock<Vec<Tool>> = LazyLock::new(tools::all);

/// The MCP server as an HTTP service. With `oauth`, clients can sign in, and all requests need a
/// token. Without it, only calls do.
///
/// Serve it with connect info, which rate limiting needs without a trusted proxy.
pub fn router(
    app: Arc<App>,
    authenticator: Arc<dyn Authenticator>,
    oauth: Option<&OAuth>,
    settings: &Settings,
) -> Router {
    let authenticator = match oauth {
        Some(oauth) => oauth.authenticator(authenticator),
        None => authenticator,
    };
    let limiter = Arc::new(RateLimiter::new(settings.rest.rate_limits.clone()));
    let access = Arc::new(Access::new(app.clone(), authenticator, limiter.clone(), &settings.auth));
    let server = Server { access: access.clone(), app };
    let service = StreamableHttpService::new(
        move || Ok(server.clone()),
        Arc::new(NeverSessionManager::default()),
        transport(settings),
    );
    let router = Router::new()
        .route_service("/mcp", service)
        .layer(middleware::from_fn_with_state(MAX_BODY_BYTES, body::buffered));
    let Some(oauth) = oauth else { return router };
    let gate = Gate { access, resource_metadata_url: oauth.resource_metadata_url() };
    router
        .layer(middleware::from_fn_with_state(gate, access::require_token))
        .merge(oauth.router(limiter))
}

fn transport(settings: &Settings) -> StreamableHttpServerConfig {
    let config = StreamableHttpServerConfig::default();
    let mut origins = settings.mcp.allowed_origins.clone();
    if settings.environment.is_local() {
        // Such as the MCP Inspector.
        origins.extend(["http://localhost:*", "http://127.0.0.1:*"].map(str::to_owned));
    }
    let hosts = [config.allowed_hosts.as_slice(), &settings.mcp.allowed_hosts].concat();
    config
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_allowed_hosts(hosts)
        .with_allowed_origins(origins)
        .enforce_origin_validation()
}

#[derive(Clone)]
struct Server {
    app: Arc<App>,
    access: Arc<Access>,
}

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("Mnemosyne", env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }

    fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<ListToolsResult, ErrorData>> + MaybeSendFuture + '_ {
        let tools = TOOLS.iter().map(|tool| tool.definition.clone()).collect();
        std::future::ready(Ok(ListToolsResult::with_all_items(tools)))
    }

    /// The only way to run a tool, so none can be called without authentication.
    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let name = request.name.as_ref();
        let Some(tool) = TOOLS.iter().find(|tool| tool.definition.name == name) else {
            return Ok(failed(format!("Unknown tool: '{name}'")).into());
        };
        let http_request = context.extensions.get::<Parts>();
        let caller = match self.access.admit(http_request, tool.writes).await {
            Ok(caller) => caller,
            Err(refusal) => return Ok(failed(refusal).into()),
        };
        let scope = self.access.scope(&caller);
        let call = Call { app: self.app.clone(), caller: Arc::new(caller) };
        Ok(tool.run(call, request.arguments.unwrap_or_default(), scope).await.into())
    }

    fn get_tool(&self, name: &str) -> Option<rmcp::model::Tool> {
        TOOLS.iter().find(|tool| tool.definition.name == name).map(|tool| tool.definition.clone())
    }
}
