//! Request parts whose rejections use the API's error format, and values with limits.
//!
//! The limits are part of the types, which also describe them in the OpenAPI document.

use std::ops::Deref;
use std::str::FromStr;

use axum::body::Bytes;
use axum::extract::{FromRequest, FromRequestParts, Request};
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use serde::de::{DeserializeOwned, Error};
use serde::{Deserialize, Deserializer, Serialize};
use utoipa::openapi::schema::{KnownFormat, ObjectBuilder, SchemaFormat, Type};
use utoipa::openapi::{RefOr, Schema};
use utoipa::{PartialSchema, ToSchema};

use super::error::ApiError;

pub struct Path<T>(pub T);

impl<T: DeserializeOwned + Send, S: Send + Sync> FromRequestParts<S> for Path<T> {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        let path = axum::extract::Path::from_request_parts(parts, state).await;
        path.map(|path| Self(path.0)).map_err(|error| ApiError::invalid_request(error.body_text()))
    }
}

pub struct Query<T>(pub T);

impl<T: DeserializeOwned, S: Send + Sync> FromRequestParts<S> for Query<T> {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        let query = axum::extract::Query::from_request_parts(parts, state).await;
        query
            .map(|query| Self(query.0))
            .map_err(|error| ApiError::invalid_request(error.body_text()))
    }
}

/// A JSON body. Requests need no `Content-Type`.
pub struct Json<T>(pub T);

impl<T: DeserializeOwned, S: Send + Sync> FromRequest<S> for Json<T> {
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, ApiError> {
        let body = Bytes::from_request(request, state)
            .await
            .map_err(|error| ApiError::new(error.status(), "unreadable_body", error.body_text()))?;
        let json = axum::Json::from_bytes(&body);
        json.map(|json| Self(json.0)).map_err(|error| ApiError::invalid_request(error.body_text()))
    }
}

impl<T: Serialize> IntoResponse for Json<T> {
    fn into_response(self) -> Response {
        axum::Json(self.0).into_response()
    }
}

/// Text of `MIN` to `MAX` characters.
#[derive(Debug, Clone)]
pub struct Text<const MIN: usize, const MAX: usize = { usize::MAX }>(String);

impl<const MIN: usize, const MAX: usize> Deref for Text<MIN, MAX> {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

impl<'de, const MIN: usize, const MAX: usize> Deserialize<'de> for Text<MIN, MAX> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        check_length(text.chars().count(), MIN, MAX, "characters")?;
        Ok(Self(text))
    }
}

impl<const MIN: usize, const MAX: usize> ToSchema for Text<MIN, MAX> {}

impl<const MIN: usize, const MAX: usize> PartialSchema for Text<MIN, MAX> {
    fn schema() -> RefOr<Schema> {
        let text = ObjectBuilder::new().schema_type(Type::String);
        text.min_length((MIN > 0).then_some(MIN))
            .max_length((MAX < usize::MAX).then_some(MAX))
            .into()
    }
}

/// Marks an [`Integer`] that has no default.
pub const REQUIRED: i64 = i64::MIN;

/// An integer from `MIN` to `MAX`.
#[derive(Debug, Clone, Copy)]
pub struct Integer<const MIN: i64, const MAX: i64, const DEFAULT: i64 = REQUIRED>(i64);

impl<const MIN: i64, const MAX: i64, const DEFAULT: i64> Integer<MIN, MAX, DEFAULT> {
    pub fn get(self) -> i64 {
        self.0
    }

    /// The value as a size. Negative values become 0.
    pub fn size(self) -> usize {
        usize::try_from(self.0).unwrap_or(0)
    }
}

impl<const MIN: i64, const MAX: i64, const DEFAULT: i64> Default for Integer<MIN, MAX, DEFAULT> {
    fn default() -> Self {
        const { assert!(MIN <= DEFAULT && DEFAULT <= MAX, "the default is outside the limits") };
        Self(DEFAULT)
    }
}

impl<'de, const MIN: i64, const MAX: i64, const DEFAULT: i64> Deserialize<'de>
    for Integer<MIN, MAX, DEFAULT>
{
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = i64::deserialize(deserializer)?;
        if value < MIN {
            return Err(D::Error::custom(format!("must be at least {MIN}")));
        }
        if value > MAX {
            return Err(D::Error::custom(format!("must be at most {MAX}")));
        }
        Ok(Self(value))
    }
}

impl<const MIN: i64, const MAX: i64, const DEFAULT: i64> ToSchema for Integer<MIN, MAX, DEFAULT> {}

impl<const MIN: i64, const MAX: i64, const DEFAULT: i64> PartialSchema
    for Integer<MIN, MAX, DEFAULT>
{
    fn schema() -> RefOr<Schema> {
        ObjectBuilder::new()
            .schema_type(Type::Integer)
            .minimum(Some(MIN))
            .maximum((MAX < i64::MAX).then_some(MAX))
            .default((DEFAULT != REQUIRED).then(|| DEFAULT.into()))
            .into()
    }
}

/// A list of `MIN` to `MAX` items. The schema of its fields must repeat the limits, because
/// `utoipa` has no schema for some item types outside its macros.
#[derive(Debug, Clone)]
pub struct List<T, const MIN: usize, const MAX: usize = { usize::MAX }>(Vec<T>);

impl<T, const MIN: usize, const MAX: usize> List<T, MIN, MAX> {
    pub fn into_inner(self) -> Vec<T> {
        self.0
    }
}

impl<T, const MIN: usize, const MAX: usize> Deref for List<T, MIN, MAX> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        &self.0
    }
}

impl<'de, T, const MIN: usize, const MAX: usize> Deserialize<'de> for List<T, MIN, MAX>
where
    T: Deserialize<'de>,
{
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let items = Vec::deserialize(deserializer)?;
        check_length(items.len(), MIN, MAX, "items")?;
        Ok(Self(items))
    }
}

fn check_length<E: Error>(length: usize, min: usize, max: usize, unit: &str) -> Result<(), E> {
    if length < min {
        return Err(E::custom(format!("must have at least {min} {unit}")));
    }
    if length > max {
        return Err(E::custom(format!("must have at most {max} {unit}")));
    }
    Ok(())
}

/// Read a value from its text form.
pub fn from_text<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: FromStr<Err: std::fmt::Display>,
{
    String::deserialize(deserializer)?.parse().map_err(D::Error::custom)
}

/// Schema of a point in time.
pub fn date_time() -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .format(Some(SchemaFormat::KnownFormat(KnownFormat::DateTime)))
        .into()
}
