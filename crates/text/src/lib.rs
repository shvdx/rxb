mod clipboard;
mod find;
mod select;
mod syntax;
mod text;

pub use clipboard::{base64, copy};
pub use find::{matches, matches_in};
pub use select::{DRAG_SCROLL, Drag, Pane, Released, Selection, Spot, Step};
pub use syntax::{COMMENT, Painter, Syntax};
pub use text::{
    RETURN_MARK, breaks, clip, code_cols, line_cols, printable, symbol_cols, text_cols, word_wrap,
};
