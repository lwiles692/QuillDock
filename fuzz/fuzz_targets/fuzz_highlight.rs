#![no_main]
use libfuzzer_sys::fuzz_target;
use quill_core::{segment::LanguageMode, Editor};

fuzz_target!(|data: &[u8]| {
    if data.is_empty() {
        return;
    }
    let mode = LanguageMode::from_u8(data[0] % LanguageMode::COUNT as u8);
    if let Ok(text) = std::str::from_utf8(&data[1..]) {
        let mut ed = Editor::new(None, None);
        ed.set_mode(mode);
        ed.insert_text(text);
        ed.highlighter.parse_sync(ed.buffer.rope());
        let lines = ed.line_count().min(64);
        for i in 0..lines {
            let _ = ed.line_snapshot(i);
        }
    }
});
