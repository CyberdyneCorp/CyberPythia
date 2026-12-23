//! The Mnemosyne server: adapters for external services, and the interfaces.

pub mod auth;
pub mod body;
pub mod cipher;
pub mod composition;
pub mod config;
pub mod github;
pub mod healthcheck;
pub mod http;
pub mod mcp;
pub mod notifier;
pub mod object_storage;
pub mod openai;
pub mod rest;
pub mod server;
pub mod url_guard;
pub mod web;
pub mod worker;
