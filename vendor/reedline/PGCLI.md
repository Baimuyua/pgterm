# pgcli changes to Reedline 0.53.0

This copy uses the MIT-licensed crates.io release. pgcli adds an optional
bottom-anchored status line and support for an in-process menu that opens
while typing. Such a menu can show an unselected list alongside a history
hint and only consumes Enter after a candidate has been selected.

The local changes are in `src/engine.rs`, `src/menu/mod.rs`,
`src/painting/painter.rs` and `src/painting/prompt_lines.rs`. The existing
line editor remains responsible for input, history and terminal restoration.
