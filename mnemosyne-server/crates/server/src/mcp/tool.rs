//! What a tool is: a definition for clients, and a function from arguments to JSON.

use std::collections::BTreeSet;
use std::sync::Arc;

use futures_util::FutureExt;
use futures_util::future::BoxFuture;
use mnemosyne_core::App;
use mnemosyne_core::domain::entities::Repository;
use mnemosyne_core::domain::identity::CallerIdentity;
use mnemosyne_core::domain::org_scope::with_scope;
use mnemosyne_core::error::AppError;
use rmcp::model::{CallToolResult, ContentBlock, JsonObject, MetaObject};
use rmcp::schemars::JsonSchema;
use rmcp::schemars::generate::SchemaSettings;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

/// Marks results that are wrapped in an object, for the clients of FastMCP.
const WRAPPED: &str = "x-fastmcp-wrap-result";

/// One authenticated call.
#[derive(Clone)]
pub struct Call {
    pub app: Arc<App>,
    pub caller: Arc<CallerIdentity>,
}

/// Why a tool has no result.
pub enum Refusal {
    /// An answer the agent can act on, sent as `{"error": {"code", "message"}}`.
    Explained {
        code: &'static str,
        message: String,
    },
    Failed(AppError),
}

impl Refusal {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self::Explained { code, message: message.into() }
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new("not_found", message)
    }
}

impl From<AppError> for Refusal {
    fn from(error: AppError) -> Self {
        let code = match &error {
            AppError::GitHub(_) | AppError::Internal(_) => return Self::Failed(error),
            AppError::SourceNotIndexed(_) => "mode_excludes_content",
            AppError::NotSynced(_) => "repository_not_synced",
            AppError::ContentUnavailable(_) => "content_unavailable",
            AppError::UnknownResource(_) => "not_found",
            _ => "application_error",
        };
        Self::new(code, error.to_string())
    }
}

impl From<anyhow::Error> for Refusal {
    fn from(error: anyhow::Error) -> Self {
        Self::Failed(AppError::Internal(error))
    }
}

pub type Outcome<T = Value> = Result<T, Refusal>;

/// A result as clients see it.
pub trait Output: Into<Value> {
    /// Whether the structured result is `{"result": …}`, because it can be a list.
    const IS_WRAPPED: bool;
    fn schema() -> Value;
}

impl Output for Value {
    const IS_WRAPPED: bool = false;

    fn schema() -> Value {
        json!({ "type": "object", "additionalProperties": true })
    }
}

/// Results of a tool that can also answer with an error object.
impl Output for Vec<Value> {
    const IS_WRAPPED: bool = true;

    fn schema() -> Value {
        wrapped(json!({ "anyOf": [list_of_objects(), Value::schema()] }))
    }
}

/// Results of a tool that never answers with an error object.
pub struct Listing(pub Vec<Value>);

impl From<Listing> for Value {
    fn from(listing: Listing) -> Self {
        listing.0.into()
    }
}

impl Output for Listing {
    const IS_WRAPPED: bool = true;

    fn schema() -> Value {
        wrapped(list_of_objects())
    }
}

fn list_of_objects() -> Value {
    json!({ "type": "array", "items": Value::schema() })
}

fn wrapped(result: Value) -> Value {
    json!({
        "type": "object",
        "properties": { "result": result },
        "required": ["result"],
        WRAPPED: true,
    })
}

type Handler = Box<dyn Fn(Call, JsonObject) -> BoxFuture<'static, CallToolResult> + Send + Sync>;

pub struct Tool {
    pub definition: rmcp::model::Tool,
    /// Refused for read-only credentials.
    pub writes: bool,
    handler: Handler,
}

impl Tool {
    pub fn new<A, T, F>(
        name: &'static str,
        description: &'static str,
        run: impl Fn(Call, A) -> F + Send + Sync + 'static,
    ) -> Self
    where
        A: DeserializeOwned + JsonSchema,
        T: Output,
        F: Future<Output = Outcome<T>> + Send + 'static,
    {
        let definition = rmcp::model::Tool::new(name, description, input_schema::<A>())
            .with_raw_output_schema(Arc::new(object(T::schema())));
        let handler = move |call, arguments| {
            let arguments = match serde_json::from_value::<A>(Value::Object(arguments)) {
                Ok(arguments) => arguments,
                Err(error) => {
                    let refusal = failed(format!("invalid arguments: {error}"));
                    return std::future::ready(refusal).boxed();
                }
            };
            run(call, arguments).map(move |outcome| answer(name, outcome)).boxed()
        };
        Self { definition, writes: false, handler: Box::new(handler) }
    }

    pub fn that_writes(self) -> Self {
        Self { writes: true, ..self }
    }

    /// Run in the organization scope of the caller.
    pub async fn run(
        &self,
        call: Call,
        arguments: JsonObject,
        scope: Option<BTreeSet<String>>,
    ) -> CallToolResult {
        with_scope(scope, (self.handler)(call, arguments)).await
    }
}

fn input_schema<A: JsonSchema>() -> JsonObject {
    let settings = SchemaSettings::draft2020_12().with(|settings| {
        settings.inline_subschemas = true;
        settings.meta_schema = None;
    });
    let mut schema = settings.into_generator().into_root_schema_for::<A>();
    schema.remove("title");
    schema.remove("description");
    object(schema.into())
}

fn object(value: Value) -> JsonObject {
    match value {
        Value::Object(fields) => fields,
        _ => JsonObject::default(),
    }
}

fn answer<T: Output>(tool: &str, outcome: Outcome<T>) -> CallToolResult {
    let value = match outcome {
        Ok(output) => output.into(),
        Err(Refusal::Explained { code, message }) => {
            json!({ "error": { "code": code, "message": message } })
        }
        Err(Refusal::Failed(error)) => {
            tracing::error!(tool, error = format!("{error:#}"), "a tool failed");
            return failed(format!("Error calling tool '{tool}': an internal error occurred"));
        }
    };
    let mut result = CallToolResult::success(vec![ContentBlock::text(value.to_string())]);
    if T::IS_WRAPPED {
        result.meta = Some(MetaObject(object(json!({ "fastmcp": { "wrap_result": true } }))));
        result.structured_content = Some(json!({ "result": value }));
    } else {
        result.structured_content = Some(value);
    }
    result
}

/// A result that tells the agent that the call did not work.
pub fn failed(message: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(message.into())])
}

// -- helpers for tools ----------------------------------------------------------------------

pub fn to_json(content: impl Serialize) -> Outcome {
    Ok(serde_json::to_value(content).map_err(anyhow::Error::from)?)
}

/// A report with the name of its repository.
pub fn about(full_name: &str, report: impl Serialize) -> Outcome {
    let mut named = object(json!({ "full_name": full_name }));
    named.extend(object(to_json(report)?));
    Ok(named.into())
}

impl Call {
    /// A repository that is enabled.
    pub async fn indexed(&self, full_name: &str) -> Outcome<Repository> {
        let found = self.app.ports.repositories.get_by_full_name(full_name).await?;
        found.filter(|repository| repository.enabled).ok_or_else(|| {
            let message = format!("repository '{full_name}' is not indexed");
            Refusal::new("unknown_repository", message)
        })
    }

    /// A repository that is enabled and has been synchronized.
    pub async fn synced(&self, full_name: &str) -> Outcome<Repository> {
        let repository = self.indexed(full_name).await.map_err(|refusal| match refusal {
            Refusal::Explained { code, message } => {
                Refusal::new(code, format!("{message} by Mnemosyne"))
            }
            failed => failed,
        })?;
        if repository.last_synced_at.is_none() {
            let message = format!(
                "repository '{full_name}' has never completed a sync — ask an admin to trigger one"
            );
            return Err(Refusal::new("repository_not_synced", message));
        }
        Ok(repository)
    }

    pub async fn record(&self, operation: &str, target: &str) -> Outcome<()> {
        Ok(self.app.record_audit(Some(&self.caller), operation, Some(target)).await?)
    }
}

/// For use cases that look a repository up by name: the only thing they do not find.
pub fn unknown_repository(error: AppError) -> Refusal {
    if error.is_refusal() {
        Refusal::new("unknown_repository", error.to_string())
    } else {
        Refusal::Failed(error)
    }
}
