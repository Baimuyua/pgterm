//! Shared Rust application and result presentation.
#![forbid(unsafe_code)]

mod app;
mod cli;
mod config;
mod execution;
mod explain;
mod help;
mod options;
pub mod output;
mod session;
mod shell;

pub use app::run;
#[cfg(feature = "embedded")]
pub use session::Interactive;
