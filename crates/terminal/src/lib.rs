//! Native input and display components for the pgterm terminal.
#![forbid(unsafe_code)]

mod completion;
mod editor;
mod highlight;
pub mod history;
mod keys;
mod menu;
mod prompt;
mod sql;
mod status;
mod style;

pub use completion::{Candidate, Catalog, CompletionSource};
pub use editor::{Editor, Input, Settings};
pub use keys::Modes;
pub use prompt::{ConnectionInfo, DEFAULT_PROMPT, Transaction};
pub use sql::{MultilineMode, enter_submits, sql_is_complete};
pub use style::ansi_style;
