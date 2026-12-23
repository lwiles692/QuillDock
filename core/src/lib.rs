pub mod buffer;
pub mod command;
pub mod draft;
pub mod editor;
pub mod highlight;
pub mod hotkey;
pub mod ime;
pub mod json_tool;
pub mod search;
pub mod segment;
pub mod selection;
pub mod sql_tool;
pub mod theme;
pub mod transaction;
pub mod update;
pub mod viewport;

pub use buffer::{LineEnding, TextBuffer};
pub use command::Command;
pub use editor::{
    Editor, JsonActionResult, SearchStats, SqlActionResult, DIRTY_FONT, DIRTY_NONE, DIRTY_SEARCH,
    DIRTY_SELECTION, DIRTY_STATUS, DIRTY_STYLE, DIRTY_TEXT,
};
pub use highlight::{AsyncReadyCallback, HighlightSnapshot, Highlighter};
pub use hotkey::{HotkeySpec, MOD_ALT, MOD_CTRL, MOD_META, MOD_SHIFT};
pub use ime::ImeState;
pub use json_tool::{process_json, JsonError, JsonErrorKind, JsonOp, JsonOutcome};
pub use sql_tool::{process_sql, SqlOp, SqlOutcome};
pub use search::{SearchOptions, SearchState};
pub use segment::{Block, BlockKind, ByteSpan, LanguageMode};
pub use selection::{Selection, SelectionSet};
pub use theme::{
    FontClass, StyleId, ThemePalette, RUN_FLAG_BOLD, RUN_FLAG_ERROR_SQUIGGLE,
    RUN_FLAG_INLINE_CODE_BG,
};
pub use viewport::{CaretOverlay, LineSnapshot, StyleRun, Utf16Range};
