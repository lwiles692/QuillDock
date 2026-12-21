#![no_main]
use libfuzzer_sys::fuzz_target;
use quill_core::{Editor, SearchOptions};

fuzz_target!(|data: &[u8]| {
    if data.len() < 2 {
        return;
    }
    let flags = data[0];
    if let Ok(text) = std::str::from_utf8(&data[1..]) {
        let (q, body) = match text.split_once('\0') {
            Some(pair) => pair,
            None => (text, text),
        };
        let mut ed = Editor::new(None, None);
        ed.insert_text(body);
        let opts = SearchOptions {
            case_sensitive: flags & 1 != 0,
            regex: flags & 2 != 0,
            whole_word: flags & 4 != 0,
        };
        let _ = ed.find(q, opts);
        let _ = ed.find_step(true);
        let _ = ed.replace_all("x");
    }
});
