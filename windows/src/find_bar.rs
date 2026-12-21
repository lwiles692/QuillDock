//! Lightweight floating Find/Replace bar state and Win32 control host.

use quill_core::SearchOptions;

#[derive(Debug, Default)]
pub struct FindBarState {
    pub open: bool,
    pub show_replace: bool,
    pub query: String,
    pub replacement: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub use_regex: bool,
    pub count: usize,
    pub active_index: i32,
    pub invalid_regex: bool,
}

impl FindBarState {
    pub fn options(&self) -> SearchOptions {
        SearchOptions {
            case_sensitive: self.case_sensitive,
            regex: self.use_regex,
            whole_word: self.whole_word,
        }
    }

    pub fn summary(&self) -> String {
        if self.query.is_empty() {
            String::new()
        } else if self.invalid_regex {
            "无效正则".to_string()
        } else if self.count == 0 {
            "0/0".to_string()
        } else {
            format!("{}/{}", self.active_index + 1, self.count)
        }
    }
}
