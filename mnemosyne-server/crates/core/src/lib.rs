//! Domain rules and use cases of Mnemosyne. No I/O lives here.

pub mod app;
pub mod domain;
pub mod error;
pub mod ports;
#[cfg(feature = "testing")]
pub mod testing;

pub use app::{App, AppSettings};
pub use error::AppError;
