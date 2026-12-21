#![no_main]
use libfuzzer_sys::fuzz_target;
use quill_core::{Command, Editor};

fuzz_target!(|data: &[u8]| {
    let mut ed = Editor::new(None, None);
    let mut i = 0;
    while i < data.len() {
        let op = data[i];
        i += 1;
        match op % 12 {
            0..=2 => {
                let len = (op as usize % 8) + 1;
                let end = (i + len).min(data.len());
                let s = String::from_utf8_lossy(&data[i..end]);
                ed.insert_text(&s);
                i = end;
            }
            3 => { ed.command(Command::Backspace); }
            4 => { ed.command(Command::DeleteForward); }
            5 => { ed.command(Command::Indent); }
            6 => { ed.command(Command::Outdent); }
            7 => { ed.command(Command::SelectAll); ed.command(Command::AddLineCursors); }
            8 => { ed.command(Command::Undo); }
            9 => { ed.command(Command::Redo); }
            10 => { ed.command(Command::AddNextOccurrence); }
            _ => { ed.ime_set_marked("abc", 0..3); ed.ime_commit("中"); }
        }
    }
});
