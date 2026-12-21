#![no_main]
use libfuzzer_sys::fuzz_target;
use quill_core::json_tool::{process_json, JsonOp};

fuzz_target!(|data: &[u8]| {
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = process_json(text, JsonOp::Pretty, false);
        let _ = process_json(text, JsonOp::Compact, true);
        let _ = process_json(text, JsonOp::Validate, false);
    }
});
