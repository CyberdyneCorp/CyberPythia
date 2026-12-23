//! Reading columns into domain types.

use std::fmt::Display;
use std::str::FromStr;

use anyhow::Context;
use mnemosyne_core::ports::PortResult;
use sqlx::postgres::PgRow;
use sqlx::types::Json;
use sqlx::{Decode, Postgres, Row, Type};

pub(crate) trait RowExt {
    fn col<'r, T: Decode<'r, Postgres> + Type<Postgres>>(&'r self, name: &str) -> PortResult<T>;

    /// An `integer` column.
    fn int(&self, name: &str) -> PortResult<i64> {
        Ok(self.col::<i32>(name)?.into())
    }

    /// A text column holding one of a fixed set of values.
    fn parsed<T>(&self, name: &str) -> PortResult<T>
    where
        T: FromStr,
        T::Err: Display,
    {
        let text: &str = self.col(name)?;
        text.parse().map_err(|error| anyhow::anyhow!("column {name}: {error}"))
    }

    /// A `jsonb` list of strings. The Python release stored some missing lists as JSON `null`.
    fn optional_list(&self, name: &str) -> PortResult<Option<Vec<String>>> {
        let list: Option<Json<Option<Vec<String>>>> = self.col(name)?;
        Ok(list.and_then(|Json(list)| list))
    }

    fn list(&self, name: &str) -> PortResult<Vec<String>> {
        Ok(self.optional_list(name)?.unwrap_or_default())
    }
}

impl RowExt for PgRow {
    fn col<'r, T: Decode<'r, Postgres> + Type<Postgres>>(&'r self, name: &str) -> PortResult<T> {
        self.try_get(name).with_context(|| format!("reading column {name}"))
    }
}

/// Convert every row.
pub(crate) fn all<T>(rows: &[PgRow], read: fn(&PgRow) -> PortResult<T>) -> PortResult<Vec<T>> {
    rows.iter().map(read).collect()
}

/// Convert the row, if any.
pub(crate) fn one<T>(
    row: Option<PgRow>,
    read: fn(&PgRow) -> PortResult<T>,
) -> PortResult<Option<T>> {
    row.as_ref().map(read).transpose()
}
