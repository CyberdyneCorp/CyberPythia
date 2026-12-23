//! The OpenAPI document, collected from the handlers.

use utoipa::openapi::path::{Operation, PathItem};
use utoipa::openapi::schema::{ArrayBuilder, Schema};
use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme};
use utoipa::openapi::{
    Components, ContentBuilder, InfoBuilder, OpenApi, Ref, RefOr, ResponseBuilder,
};
use utoipa::{PartialSchema, ToSchema};

use super::error::{ErrorDetail, ErrorResponse};

pub const BEARER: &str = "HTTPBearer";

/// Every operation of a document.
pub fn operations(document: &mut OpenApi) -> impl Iterator<Item = &mut Operation> {
    document.paths.paths.values_mut().flat_map(methods).map(|(_, operation)| operation)
}

fn methods(path: &mut PathItem) -> impl Iterator<Item = (&'static str, &mut Operation)> {
    [
        ("get", &mut path.get),
        ("post", &mut path.post),
        ("patch", &mut path.patch),
        ("delete", &mut path.delete),
    ]
    .into_iter()
    .filter_map(|(method, operation)| Some((method, operation.as_mut()?)))
}

/// Add what all operations share.
pub fn complete(mut document: OpenApi) -> OpenApi {
    document.info = InfoBuilder::new()
        .title("Mnemosyne")
        .description(Some("GitHub context & memory layer for AI agents and humans."))
        .version(env!("CARGO_PKG_VERSION"))
        .build();
    let error = ResponseBuilder::new()
        .description("Error")
        .content(
            "application/json",
            ContentBuilder::new().schema(Some(Ref::from_schema_name("ErrorResponse"))).build(),
        )
        .build();
    for (path, item) in &mut document.paths.paths {
        for (method, operation) in methods(item) {
            let name = operation.operation_id.take().unwrap_or_default();
            operation.operation_id = Some(operation_id(&name, path, method));
            operation.responses.responses.insert("default".to_owned(), error.clone().into());
        }
    }
    let components = document.components.get_or_insert_default();
    components.add_security_scheme(
        BEARER,
        SecurityScheme::Http(HttpBuilder::new().scheme(HttpAuthScheme::Bearer).build()),
    );
    name_page_items(components);
    components.schemas.insert(ErrorResponse::name().into_owned(), ErrorResponse::schema());
    components.schemas.insert(ErrorDetail::name().into_owned(), ErrorDetail::schema());
    document
}

/// Refer to the items of pages by name. `utoipa` repeats their whole schema.
fn name_page_items(components: &mut Components) {
    for (name, schema) in &mut components.schemas {
        let Some(item) = name.strip_prefix("Page_") else { continue };
        if let RefOr::T(Schema::Object(page)) = schema {
            let items = ArrayBuilder::new().items(Ref::from_schema_name(item)).build();
            page.properties.insert("items".to_owned(), items.into());
        }
    }
}

/// Operation ids as the Python release generated them, because clients may be built on them.
fn operation_id(name: &str, path: &str, method: &str) -> String {
    let path = path.replace(|c: char| !c.is_ascii_alphanumeric() && c != '_', "_");
    format!("{name}{path}_{method}")
}
