# pgcli changes to Reedline 0.53.0

This copy uses the MIT-licensed crates.io release. pgcli adds an optional
bottom-anchored status line and support for an in-process menu that opens
while typing. Such a menu can show an unselected list alongside a history
hint and only consumes Enter after a candidate has been selected.

The local changes also support these pgcli behaviors.

- `src/engine.rs` and `src/enums.rs` let Tab indent a blank continuation
  line before trying completion. Horizontal navigation in a live menu
  applies only after selection. Enter and reverse search clear obsolete menus.
- `src/painting/painter.rs` reserves configurable space below the cursor
  before opening the popup. The bottom status line and live menu also use
  `src/painting/prompt_lines.rs` and `src/menu/mod.rs`.
- `src/history/` allows a custom substring matcher for file-backed history.
  Reverse search and `src/highlighter/simple_match.rs` share the byte ranges
  it returns. Prefix suggestions and stored SQL keep their original case.
- `src/highlighter/mod.rs` lets a highlighter remove cursor-specific colors
  on the final repaint. SQL bracket matching and menu layout live in
  `crates/terminal`.
