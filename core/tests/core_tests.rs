use proptest::prelude::*;
use quill_core::draft;
use quill_core::hotkey::{HotkeySpec, MOD_CTRL, MOD_SHIFT};
use quill_core::json_tool::{process_json, JsonErrorKind, JsonOp, JsonOutcome};
use quill_core::sql_tool::{process_sql, SqlOp, SqlOutcome};
use quill_core::segment::{segment_document, BlockKind, LanguageMode};
use quill_core::{
    Command, Editor, FontClass, JsonActionResult, SearchOptions, SqlActionResult, StyleId,
};

#[test]
fn grapheme_movement_and_deletion() {
    let mut ed = Editor::new(None, None);
    let sample = "a👩🏿‍💻b🇨🇳ce\u{0301}";
    ed.insert_text(sample);

    // Move left across combining é -> c -> 🇨🇳 -> b -> 👩🏿‍💻 -> a
    ed.command(Command::MoveLeft);
    assert_eq!(ed.selections.primary_sel().head, sample.len() - "e\u{0301}".len());
    ed.command(Command::Backspace);
    assert_eq!(ed.export_all(false), "a👩🏿‍💻b🇨🇳e\u{0301}");

    // Delete full ZWJ emoji via multi-cursor backspace
    let mut ed2 = Editor::new(None, None);
    ed2.insert_text("1👩🏿‍💻\n2🇨🇳\n3e\u{0301}");
    ed2.command(Command::SelectAll);
    ed2.command(Command::AddLineCursors);
    ed2.command(Command::Backspace);
    assert_eq!(ed2.export_all(false), "1\n2\n3");
    ed2.command(Command::Undo);
    assert_eq!(ed2.export_all(false), "1👩🏿‍💻\n2🇨🇳\n3e\u{0301}");
}

#[test]
fn multi_cursor_typing_shift_tab_paste_and_undo() {
    let mut ed = Editor::new(None, None);
    ed.insert_text("  one\n  two\n  three");
    ed.command(Command::SelectAll);
    ed.command(Command::AddLineCursors);
    assert_eq!(ed.selections.ranges.len(), 3);

    ed.insert_text("!");
    assert_eq!(ed.export_all(false), "  one!\n  two!\n  three!");

    // Shift+Tab must keep all 3 cursors!
    ed.command(Command::Outdent);
    assert_eq!(ed.export_all(false), "one!\ntwo!\nthree!");
    assert_eq!(ed.selections.ranges.len(), 3);

    // Undo restores indentation AND all 3 cursors.
    ed.command(Command::Undo);
    assert_eq!(ed.export_all(false), "  one!\n  two!\n  three!");
    assert_eq!(ed.selections.ranges.len(), 3);

    // Multi-cursor paste with matching line count distributes one line per cursor.
    ed.paste("A\nB\nC");
    assert_eq!(ed.export_all(false), "  one!A\n  two!B\n  three!C");
}

#[test]
fn multi_cursor_ime_preserves_cursors_and_broadcasts_commit() {
    let mut ed = Editor::new(None, None);
    ed.insert_text("alpha\nbeta\ngamma");
    ed.command(Command::SelectAll);
    ed.command(Command::AddLineCursors);
    assert_eq!(ed.selections.ranges.len(), 3);

    // Start composing Chinese pinyin.
    ed.ime_set_marked("nihao", 5..5);
    assert!(ed.ime.is_composing());
    assert_eq!(ed.selections.ranges.len(), 3);
    // Underlying buffer is untouched during composition.
    assert_eq!(ed.export_all(false), "alpha\nbeta\ngamma");

    // Line snapshot exposes mirrored composition on every cursor!
    for line in 0..3 {
        let snap = ed.line_snapshot(line);
        assert_eq!(snap.carets.len(), 1);
        assert_eq!(snap.carets[0].composition_text.as_deref(), Some("nihao"));
    }

    // Cancel preserves all 3 cursors!
    ed.command(Command::CollapseCursors);
    assert!(!ed.ime.is_composing());
    assert_eq!(ed.selections.ranges.len(), 3);

    // Compose again and commit -> atomic single undo step across all 3 lines.
    ed.ime_set_marked("zhongwen", 8..8);
    ed.ime_commit("中文");
    assert_eq!(ed.export_all(false), "alpha中文\nbeta中文\ngamma中文");
    ed.command(Command::Undo);
    assert_eq!(ed.export_all(false), "alpha\nbeta\ngamma");
    assert_eq!(ed.selections.ranges.len(), 3);
}

#[test]
fn add_next_occurrence_and_replace() {
    let mut ed = Editor::new(None, None);
    ed.insert_text("foo bar foo baz foo");
    ed.command(Command::MoveDocStart);
    ed.command(Command::AddNextOccurrence); // selects first "foo"
    ed.command(Command::AddNextOccurrence); // adds second "foo"
    assert_eq!(ed.selections.ranges.len(), 2);
    ed.insert_text("qux");
    assert_eq!(ed.export_all(false), "qux bar qux baz foo");
    ed.command(Command::Undo);
    assert_eq!(ed.export_all(false), "foo bar foo baz foo");
}

#[test]
fn two_stage_mixed_highlight_fenced_and_unfenced() {
    let text = "请检查下面这段代码。\n\n\
                const x = /foo'bar/;\n\n\
                行内代码 `let a = 1` 保持等宽。\n\n\
                ```rust\n\
                fn greet<'a>(name: &'a str) -> &'a str { name }\n\
                ```\n\n\
                ```python\n\
                def add(a, b): # 注释\n\
                    return a + b\n\
                ```\n";
    let blocks = segment_document(text, LanguageMode::Auto);
    assert!(blocks.iter().any(|b| matches!(b.kind, BlockKind::UnfencedCode(LanguageMode::Web))));
    assert!(blocks.iter().any(|b| matches!(b.kind, BlockKind::FencedCode(LanguageMode::Rust))));
    assert!(blocks.iter().any(|b| matches!(b.kind, BlockKind::FencedCode(LanguageMode::Python))));

    let mut ed = Editor::new(None, None);
    ed.insert_text(text);
    ed.highlighter.parse_sync(ed.buffer.rope());

    // Prose line 0 uses default prose font (no mono span covering it).
    let line0 = ed.line_snapshot(0);
    assert!(!line0.is_mono_line);
    assert!(line0.runs.iter().all(|r| r.font_class == FontClass::Prose));

    // Inline code line 4 has Mono run for `let a = 1`.
    let line4 = ed.line_snapshot(4);
    assert!(line4
        .runs
        .iter()
        .any(|r| r.font_class == FontClass::Mono && r.style_id == StyleId::InlineCode));

    // Rust lifetime line 7: `str` / `name` after `'a` must NOT be miscolored as a string!
    let line7 = ed.line_snapshot(7);
    assert!(line7.is_mono_line);
    assert!(line7.runs.iter().all(|r| r.style_id != StyleId::String));
    assert!(line7.runs.iter().any(|r| r.style_id == StyleId::Keyword));

    // Python line 11: comment is Comment style, not String.
    let line11 = ed.line_snapshot(11);
    assert!(line11.runs.iter().any(|r| r.style_id == StyleId::Comment));
}

#[test]
fn sql_tokenizer_highlights_keywords_strings_comments_numbers() {
    let mut ed = Editor::new(None, None);
    ed.set_mode(LanguageMode::Sql);
    ed.insert_text("SELECT id FROM users WHERE name = 'Alice' AND age >= 18 -- filter\n");
    ed.highlighter.parse_sync(ed.buffer.rope());
    let snap = ed.line_snapshot(0);
    assert!(snap.is_mono_line);
    assert!(snap.runs.iter().all(|r| r.font_class == FontClass::Mono));
    assert!(snap.runs.iter().any(|r| r.style_id == StyleId::Keyword));
    assert!(snap.runs.iter().any(|r| r.style_id == StyleId::String));
    assert!(snap.runs.iter().any(|r| r.style_id == StyleId::Number));
    assert!(snap.runs.iter().any(|r| r.style_id == StyleId::Comment));
}

#[test]
fn sql_format_compact_and_auto_dispatch() {
    let raw = "select u.id, coalesce(u.name, 'guest') as name from users u left join orders o on u.id = o.user_id where u.active = 1 and u.age between 18 and 65 and u.note = 'select from where' group by u.id order by u.id desc limit 10;";
    let expected = "\
SELECT u.id,
  COALESCE(u.name, 'guest') AS name
FROM users u
LEFT JOIN orders o
ON u.id = o.user_id
WHERE u.active = 1
  AND u.age BETWEEN 18 AND 65
  AND u.note = 'select from where'
GROUP BY u.id
ORDER BY u.id DESC
LIMIT 10;";
    assert_eq!(process_sql(raw, SqlOp::Pretty), SqlOutcome::Formatted(expected.to_string()));
    assert_eq!(process_sql(expected, SqlOp::Pretty), SqlOutcome::AlreadyFormatted);

    // Compact keeps string literals verbatim and terminates line comments with newline.
    let commented = "select   id\n  from users   -- keep comment\n   where  id = 1 ;";
    assert_eq!(
        process_sql(commented, SqlOp::Compact),
        SqlOutcome::Formatted("select id from users -- keep comment\nwhere id = 1;".to_string())
    );

    // Subquery indentation + multiple statements.
    let sub = "select id from (select id from a where x = 1) t; select 2;";
    let sub_pretty = "\
SELECT id
FROM (
  SELECT id
  FROM a
  WHERE x = 1
) t;

SELECT 2;";
    assert_eq!(process_sql(sub, SqlOp::Pretty), SqlOutcome::Formatted(sub_pretty.to_string()));

    // Auto detection + selection-only + single-step undo.
    let mut ed = Editor::new(None, None);
    ed.insert_text("select id, name from users where id = 1");
    assert!(ed.should_format_as_sql());
    let (_, res) = ed.run_sql(SqlOp::Pretty);
    assert!(matches!(res, SqlActionResult::Applied { is_selection: false, pretty: true }));
    assert_eq!(ed.export_all(false), "SELECT id,\n  name\nFROM users\nWHERE id = 1");
    ed.command(Command::Undo);
    assert_eq!(ed.export_all(false), "select id, name from users where id = 1");

    // JSON in Auto mode must NOT dispatch to SQL.
    let mut ed_json = Editor::new(None, None);
    ed_json.insert_text(r#"{"select":"from users where 1=1"}"#);
    assert!(!ed_json.should_format_as_sql());

    // Audit B3: identifiers matching SQL words stay lowercase; functions uppercase only before `(`.
    let b3 = "select key, count, count(id), t.from, x as order from t";
    assert_eq!(
        process_sql(b3, SqlOp::Pretty),
        SqlOutcome::Formatted(
            "SELECT key,\n  count,\n  COUNT(id),\n  t.from,\n  x AS order\nFROM t".to_string()
        )
    );
}

#[test]
fn overlapping_multi_cursor_word_delete_b1() {
    use quill_core::{Selection, SelectionSet};
    let mut ed = Editor::new(None, None);
    ed.insert_text("abc def ghi jkl");
    ed.selections = SelectionSet::from_ranges(
        vec![
            Selection::caret(4),
            Selection::caret(5),
            Selection::caret(6),
            Selection::caret(14),
        ],
        3,
    );
    ed.command(Command::DeleteWordBackward);
    assert_eq!(ed.export_all(false), "f ghi l");
    // Ensure caret positions are exact after merging overlapping deletes (no shifted delta!).
    assert_eq!(ed.selections.ranges[0].head, 0);
    assert_eq!(ed.selections.ranges[1].head, 6);
}

#[test]
fn ime_commit_single_char_coalesces_undo_b2() {
    let mut ed = Editor::new(None, None);
    ed.ime_commit("a");
    ed.ime_commit("b");
    ed.ime_commit("c");
    assert_eq!(ed.export_all(false), "abc");
    ed.command(Command::Undo);
    assert_eq!(ed.export_all(false), "");

    // Actual preedit commit remains atomic.
    ed.ime_set_marked("zhong", 5..5);
    ed.ime_commit("中");
    ed.ime_set_marked("wen", 3..3);
    ed.ime_commit("文");
    assert_eq!(ed.export_all(false), "中文");
    ed.command(Command::Undo);
    assert_eq!(ed.export_all(false), "中");

    // R12: direct single non-ASCII characters (multi-byte UTF-8) coalesce under Typing.
    let mut ed2 = Editor::new(None, None);
    ed2.ime_commit("é");
    ed2.ime_commit("😀");
    assert_eq!(ed2.export_all(false), "é😀");
    ed2.command(Command::Undo);
    assert_eq!(ed2.export_all(false), "");
}

#[test]
fn buffer_utf16_line_mapping_r6() {
    use quill_core::buffer::TextBuffer;
    let buf = TextBuffer::from_text("hi\n中文\n😀ok");
    // Line 0: "hi" -> start 0, len 2 (+ '\n' at 2)
    assert_eq!(buf.line_utf16_range(0), Some((0, 2)));
    // Line 1: "中文" -> start 3, len 2 (+ '\n' at 5)
    assert_eq!(buf.line_utf16_range(1), Some((3, 2)));
    // Line 2: "😀ok" -> start 6, len 4 (surrogate pair + 2 ASCII)
    assert_eq!(buf.line_utf16_range(2), Some((6, 4)));
    assert_eq!(buf.line_utf16_range(3), None);

    assert_eq!(buf.utf16_to_line(0), 0);
    assert_eq!(buf.utf16_to_line(2), 0);
    assert_eq!(buf.utf16_to_line(3), 1);
    assert_eq!(buf.utf16_to_line(5), 1);
    assert_eq!(buf.utf16_to_line(6), 2);
    assert_eq!(buf.utf16_to_line(7), 2); // middle of surrogate pair clamps cleanly
    assert_eq!(buf.utf16_to_line(999), 2);
}

#[test]
fn async_highlight_worker_rehighlights_after_edits_b4() {
    use quill_core::theme::StyleId;
    use std::time::{Duration, Instant};

    let mut ed = Editor::new(None, None);
    ed.set_mode(LanguageMode::Rust);
    let mut src = String::from("fn first() {}\n");
    for i in 0..3000 {
        src.push_str(&format!("let v{i} = {i} + 1;\n"));
    }
    src.push_str("const TAIL: &str = \"init\";");
    ed.insert_text(&src);

    let poll_until_done = |ed: &mut Editor| {
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            let _ = ed.poll_async();
            std::thread::sleep(Duration::from_millis(10));
            if ed.line_snapshot(0).runs.iter().any(|r| r.style_id != StyleId::Text) {
                break;
            }
        }
    };
    poll_until_done(&mut ed);

    // Edit line 0 to a comment and last line to a new const declaration.
    let line0_end = ed.buffer.line_end_byte(0);
    ed.selections = quill_core::SelectionSet::from_range(0, line0_end);
    ed.insert_text("// changed");

    let last_line = ed.line_count() - 1;
    let last_start = ed.buffer.line_start_byte(last_line);
    let last_end = ed.buffer.line_end_byte(last_line);
    let replacement = "const LAST: &str = \"ok\";";
    ed.selections = quill_core::SelectionSet::from_range(last_start, last_end);
    ed.insert_text(replacement);

    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let _ = ed.poll_async();
        let snap0 = ed.line_snapshot(0);
        let snap_last = ed.line_snapshot(last_line);
        let line0_comment = snap0
            .runs
            .iter()
            .any(|r| r.style_id == StyleId::Comment && r.start_utf16 == 0 && r.len_utf16 == 10);
        let kw_pos = 0u32;
        let kw_len = "const".len() as u32;
        let str_pos = replacement.find("\"ok\"").unwrap() as u32;
        let str_len = "\"ok\"".len() as u32;
        let has_kw = snap_last
            .runs
            .iter()
            .any(|r| r.style_id == StyleId::Keyword && r.start_utf16 == kw_pos && r.len_utf16 == kw_len);
        let has_str = snap_last
            .runs
            .iter()
            .any(|r| r.style_id == StyleId::String && r.start_utf16 == str_pos && r.len_utf16 == str_len);
        if line0_comment && has_kw && has_str {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "worker highlight did not update in time: snap0={:?}, snap_last={:?}",
            snap0.runs,
            snap_last.runs
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn all_language_modes_produce_syntax_highlights() {
    use quill_core::theme::StyleId;
    use quill_core::LanguageMode;

    let cases: &[(LanguageMode, &str)] = &[
        (LanguageMode::Web, "const last = 9; // js"),
        (LanguageMode::Web, "const el = <div className=\"a\">hi</div>;"),
        (LanguageMode::Python, "def greet(name):\n    return \"hi\""),
        (LanguageMode::Go, "package main\nfunc main() { return }"),
        (LanguageMode::Rust, "fn main() { let x = 42; }"),
        (LanguageMode::Swift, "func greet() -> String { return \"hi\" }"),
        (LanguageMode::Cpp, "#include <stdio.h>\nint main() { return 0; // ok\n}"),
        (LanguageMode::Java, "public class A { int x = 1; }"),
        (LanguageMode::Shell, "echo \"hello\" # comment"),
        (LanguageMode::Sql, "SELECT id FROM users WHERE active = 1;"),
        (LanguageMode::Json, "{\"a\": 123, \"b\": true}"),
        (LanguageMode::Yaml, "name: quill\nenabled: true"),
        (LanguageMode::Html, "<div class=\"card\">hi</div>"),
        (LanguageMode::Css, ".card { color: red; }"),
    ];

    for (mode, sample) in cases {
        let mut ed = Editor::new(None, None);
        ed.set_mode(*mode);
        ed.insert_text(sample);
        ed.highlighter.parse_sync(ed.buffer.rope());
        let has_styled = (0..ed.line_count()).any(|i| {
            ed.line_snapshot(i)
                .runs
                .iter()
                .any(|r| r.style_id != StyleId::Text)
        });
        assert!(has_styled, "expected syntax highlights for {mode:?}: {sample:?}");

        if *mode == LanguageMode::Web && sample.starts_with("const last = 9") {
            let runs = ed.line_snapshot(0).runs;
            assert!(
                runs.iter().any(|r| r.style_id == StyleId::Keyword && r.start_utf16 == 0 && r.len_utf16 == 5),
                "expected `const` keyword highlight, got {runs:?}"
            );
            assert!(
                runs.iter().any(|r| r.style_id == StyleId::Number && r.start_utf16 == 13 && r.len_utf16 == 1),
                "expected `9` number highlight, got {runs:?}"
            );
        }
    }
}

#[test]
fn draft_save_failure_keeps_dirty_b8() {
    // Point draft_path to an existing directory so atomic rename/write fails.
    let dir = std::env::temp_dir().join(format!("quilldock_b8_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut ed = Editor::new(Some(dir.clone()), None);
    ed.insert_text("unsaved");
    assert!(!ed.tick_draft(0));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn json_lossless_and_errors() {
    let input = r#"{"id":9007199254740993,"id":"😀\u0041"}"#;
    let pretty = "{\n  \"id\": 9007199254740993,\n  \"id\": \"😀\\u0041\"\n}";
    assert_eq!(
        process_json(input, JsonOp::Pretty, false),
        JsonOutcome::Formatted(pretty.to_string())
    );
    assert_eq!(
        process_json(pretty, JsonOp::Compact, false),
        JsonOutcome::Formatted(input.to_string())
    );
    assert_eq!(process_json(input, JsonOp::Validate, false), JsonOutcome::Valid);

    let broken = "{\n  \"a\": 1,\n}";
    match process_json(broken, JsonOp::Pretty, false) {
        JsonOutcome::Error(e) => {
            assert_eq!(e.kind, JsonErrorKind::TrailingComma);
            assert_eq!(e.line, 3);
            assert_eq!(e.column, 1);
        }
        other => panic!("expected error, got {other:?}"),
    }

    let mut ed = Editor::new(None, None);
    ed.insert_text(broken);
    let (_, res) = ed.run_json(JsonOp::Pretty);
    assert!(matches!(res, JsonActionResult::Error { .. }));
    assert!(ed.json_error_range.is_some());
    ed.jump_to_json_error();
    assert_eq!(ed.selections.primary_sel().head, broken.len() - 1);
}

#[test]
fn search_and_replace_with_undo() {
    let mut ed = Editor::new(None, None);
    ed.insert_text("Hello world, hello Rust, HELLO!");
    let (_, stats) = ed.find(
        "hello",
        SearchOptions {
            case_sensitive: false,
            regex: false,
            whole_word: true,
        },
    );
    assert_eq!(stats.count, 3);
    let (_, stats) = ed.replace_all("hi");
    assert_eq!(stats.count, 0);
    assert_eq!(ed.export_all(false), "hi world, hi Rust, hi!");
    ed.command(Command::Undo);
    assert_eq!(ed.export_all(false), "Hello world, hello Rust, HELLO!");
}

#[test]
fn crash_draft_recovery_and_clean_exit_wipe() {
    let dir = std::env::temp_dir().join(format!("quilldock_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let draft_path = dir.join("session.draft");

    // Simulate editing + debounced save + crash (drop without clean_exit).
    {
        let mut ed = Editor::new(Some(draft_path.clone()), None);
        ed.set_mode(LanguageMode::Rust);
        ed.insert_text("fn main() { println!(\"未保存\"); }");
        assert!(ed.tick_draft(0));
        assert!(draft_path.exists());
    }

    // Reopen simulates crash recovery.
    {
        let mut ed = Editor::new(Some(draft_path.clone()), None);
        assert!(ed.restored_from_crash);
        assert_eq!(ed.mode(), LanguageMode::Rust);
        assert_eq!(ed.export_all(false), "fn main() { println!(\"未保存\"); }");
        // Explicit quit securely removes draft.
        ed.clean_exit();
        assert!(!draft_path.exists());
    }

    // Next launch is empty.
    let ed = Editor::new(Some(draft_path.clone()), None);
    assert!(!ed.restored_from_crash);
    assert!(ed.is_empty());
    assert!(draft::load_if_valid(&draft_path).is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn hotkey_validation_and_roundtrip() {
    let spec = HotkeySpec::new(MOD_CTRL | MOD_SHIFT, b'K' as u32);
    assert!(spec.is_valid());
    let stored = spec.to_storage_string();
    assert_eq!(HotkeySpec::from_storage_string(&stored), Some(spec));
    assert_eq!(spec.format(true), "⌃⇧K");
    assert_eq!(spec.format(false), "Ctrl + Shift + K");
    // Unmodified letter is invalid.
    assert!(!HotkeySpec::new(0, b'A' as u32).is_valid());
}

#[test]
fn update_semver_parsing_and_ordering() {
    use quill_core::update::{is_newer_version, SemVer};

    assert_eq!(
        SemVer::parse("v2.0.0"),
        Some(SemVer {
            major: 2,
            minor: 0,
            patch: 0,
            prerelease: None,
        })
    );
    assert_eq!(
        SemVer::parse("2.1"),
        Some(SemVer {
            major: 2,
            minor: 1,
            patch: 0,
            prerelease: None,
        })
    );
    assert_eq!(
        SemVer::parse("V2.3.4-rc.1+build.9"),
        Some(SemVer {
            major: 2,
            minor: 3,
            patch: 4,
            prerelease: Some("rc.1".to_string()),
        })
    );
    assert!(SemVer::parse("").is_none());
    assert!(SemVer::parse("abc").is_none());
    assert!(SemVer::parse("1.2.3.4").is_none());
    assert!(SemVer::parse("1.2.3-").is_none());
    assert!(SemVer::parse("1.2.3-rc..1").is_none());

    assert!(is_newer_version("v2.0.0", "2.0.1"));
    assert!(is_newer_version("2.2.0", "2.10.0"));
    assert!(is_newer_version("2.1.0-rc.1", "2.1.0"));
    assert!(is_newer_version("2.1.0-rc.2", "2.1.0-rc.10"));
    assert!(is_newer_version("2.1.0-1", "2.1.0-alpha"));
    assert!(!is_newer_version("2.1.0", "2.1.0"));
    assert!(!is_newer_version("2.1.0", "2.1.0-rc.1"));
    assert!(!is_newer_version("2.1.0", "v2.0.9"));
    assert!(!is_newer_version("2.0.0", "invalid"));
}

#[test]
fn update_url_and_filename_validation() {
    use quill_core::update::{
        is_trusted_download_url, is_trusted_release_page_url, sanitize_asset_filename,
        should_auto_check, CHECK_INTERVAL_SECS,
    };

    assert!(is_trusted_download_url(
        "https://github.com/lwiles692/QuillDock/releases/download/v2.1.0/QuillDock-2.1.0-macOS-arm64.dmg"
    ));
    assert!(is_trusted_download_url(
        "https://api.github.com/repos/lwiles692/QuillDock/releases/latest"
    ));
    assert!(is_trusted_download_url(
        "https://objects.githubusercontent.com/github-production-release-asset-123/file.dmg"
    ));
    assert!(is_trusted_download_url(
        "https://release-assets.githubusercontent.com/some/path"
    ));

    assert!(!is_trusted_download_url("http://github.com/lwiles692/QuillDock"));
    assert!(!is_trusted_download_url("https://user:pass@github.com/file.dmg"));
    assert!(!is_trusted_download_url("https://github.com:443/file.dmg"));
    assert!(!is_trusted_download_url("https://github.com.evil.com/file.dmg"));
    assert!(!is_trusted_download_url("https://evilgithubusercontent.com/file.dmg"));
    assert!(!is_trusted_download_url("https://.githubusercontent.com/file.dmg"));
    assert!(!is_trusted_download_url("https://github.com/file\n.dmg"));

    assert!(is_trusted_release_page_url(
        "https://github.com/lwiles692/QuillDock"
    ));
    assert!(is_trusted_release_page_url(
        "https://github.com/lwiles692/QuillDock/releases/tag/v2.1.0"
    ));
    assert!(!is_trusted_release_page_url(
        "https://github.com/lwiles692/QuillDockEvil/releases"
    ));
    assert!(!is_trusted_release_page_url(
        "https://example.com/lwiles692/QuillDock/releases"
    ));

    assert_eq!(
        sanitize_asset_filename("QuillDock-2.1.0-macOS-arm64.dmg"),
        Some("QuillDock-2.1.0-macOS-arm64.dmg".to_string())
    );
    assert_eq!(
        sanitize_asset_filename("QuillDock-2.1.0-windows-x64-setup.exe"),
        Some("QuillDock-2.1.0-windows-x64-setup.exe".to_string())
    );
    assert!(sanitize_asset_filename("../QuillDock.dmg").is_none());
    assert!(sanitize_asset_filename("dir/QuillDock.exe").is_none());
    assert!(sanitize_asset_filename("dir\\QuillDock.exe").is_none());
    assert!(sanitize_asset_filename("QuillDock.sh").is_none());
    assert!(sanitize_asset_filename("CON.exe").is_none());
    assert!(sanitize_asset_filename("nul.dmg").is_none());
    assert!(sanitize_asset_filename("COM1.exe").is_none());
    assert!(sanitize_asset_filename("lpt9.exe").is_none());
    assert!(sanitize_asset_filename("foo:bar.exe").is_none());
    assert!(sanitize_asset_filename("").is_none());

    assert!(should_auto_check(0, 100));
    assert!(!should_auto_check(1_000, 1_000 + CHECK_INTERVAL_SECS - 1));
    assert!(should_auto_check(1_000, 1_000 + CHECK_INTERVAL_SECS));
    assert!(!should_auto_check(2_000, 1_000));
}

#[test]
fn update_parse_github_release_and_asset_matching() {
    use quill_core::update::{
        parse_github_release, summarize_release_notes, UpdateTarget, RELEASES_PAGE_URL,
    };

    let payload = r#"{
        "tag_name": "v2.1.0",
        "name": "\u8f7b\u5199 v2.1.0 \ud83d\ude80",
        "draft": false,
        "prerelease": false,
        "html_url": "https://github.com/lwiles692/QuillDock/releases/tag/v2.1.0",
        "body": "  \u65b0\u589e\u68c0\u67e5\u66f4\u65b0\r\n\u4fee\u590d\u82e5\u5e72\u95ee\u9898  ",
        "assets": [
            {
                "name": "QuillDock-2.1.0-macOS-arm64.dmg",
                "size": 1234567,
                "browser_download_url": "https://github.com/lwiles692/QuillDock/releases/download/v2.1.0/QuillDock-2.1.0-macOS-arm64.dmg"
            },
            {
                "name": "QuillDock-2.1.0-macOS-universal.dmg",
                "size": 2234567,
                "browser_download_url": "https://github.com/lwiles692/QuillDock/releases/download/v2.1.0/QuillDock-2.1.0-macOS-universal.dmg"
            },
            {
                "name": "QuillDock-2.1.0-windows-x64-setup.exe",
                "size": 3234567,
                "browser_download_url": "https://github.com/lwiles692/QuillDock/releases/download/v2.1.0/QuillDock-2.1.0-windows-x64-setup.exe"
            },
            {
                "name": "QuillDock-x64.exe",
                "size": 3000000,
                "browser_download_url": "https://github.com/lwiles692/QuillDock/releases/download/v2.1.0/QuillDock-x64.exe"
            },
            {
                "name": "QuillDock-arm64.exe",
                "size": 3100000,
                "browser_download_url": "https://github.com/lwiles692/QuillDock/releases/download/v2.1.0/QuillDock-arm64.exe"
            },
            {
                "name": "SHA256SUMS.txt",
                "size": 512,
                "browser_download_url": "https://github.com/lwiles692/QuillDock/releases/download/v2.1.0/SHA256SUMS.txt"
            },
            {
                "name": "evil.dmg",
                "size": 100,
                "browser_download_url": "https://evil.example.com/evil.dmg"
            }
        ]
    }"#;

    let mac_arm = parse_github_release(payload, UpdateTarget::MacArm64).unwrap();
    assert_eq!(mac_arm.version, "2.1.0");
    assert_eq!(mac_arm.release_name, "轻写 v2.1.0 🚀");
    assert_eq!(mac_arm.notes, "新增检查更新\n修复若干问题");
    assert_eq!(
        mac_arm.asset_name.as_deref(),
        Some("QuillDock-2.1.0-macOS-arm64.dmg")
    );
    assert_eq!(mac_arm.asset_size, 1_234_567);
    assert!(mac_arm.is_installer);
    assert!(mac_arm.checksums_url.is_some());

    let mac_x64 = parse_github_release(payload, UpdateTarget::MacX64).unwrap();
    assert_eq!(
        mac_x64.asset_name.as_deref(),
        Some("QuillDock-2.1.0-macOS-universal.dmg")
    );
    assert!(mac_x64.is_installer);

    let win_x64 = parse_github_release(payload, UpdateTarget::WindowsX64).unwrap();
    assert_eq!(
        win_x64.asset_name.as_deref(),
        Some("QuillDock-2.1.0-windows-x64-setup.exe")
    );
    assert!(win_x64.is_installer);

    let win_arm = parse_github_release(payload, UpdateTarget::WindowsArm64).unwrap();
    assert_eq!(win_arm.asset_name.as_deref(), Some("QuillDock-arm64.exe"));
    assert!(!win_arm.is_installer);

    assert_eq!(summarize_release_notes("abcdef", 4), "abc…");
    assert_eq!(summarize_release_notes("abc\r\ndef", 10), "abc\ndef");

    // Draft and prerelease must be rejected.
    let draft = r#"{"tag_name":"v2.1.0","draft":true,"prerelease":false}"#;
    assert!(parse_github_release(draft, UpdateTarget::MacArm64).is_err());
    let pre = r#"{"tag_name":"v2.1.0-rc.1","draft":false,"prerelease":true}"#;
    assert!(parse_github_release(pre, UpdateTarget::MacArm64).is_err());

    // Untrusted html_url falls back to official releases page and untrusted asset is skipped.
    let untrusted = r#"{
        "tag_name": "v2.2.0",
        "html_url": "https://evil.example.com/release",
        "assets": [{
            "name": "QuillDock-2.2.0-macOS-arm64.dmg",
            "browser_download_url": "https://evil.example.com/QuillDock.dmg",
            "size": 100
        }]
    }"#;
    let info = parse_github_release(untrusted, UpdateTarget::MacArm64).unwrap();
    assert_eq!(info.html_url, RELEASES_PAGE_URL);
    assert!(info.asset_url.is_none());
}

#[test]
fn update_sha256_vectors_and_sums_verification() {
    use quill_core::update::{parse_sha256sums, sha256_bytes, verify_file_sha256};

    assert_eq!(
        sha256_bytes(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_bytes(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        sha256_bytes(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );

    let abc_hash = "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD";
    let sums = format!(
        "# comment\r\nmalformed-line-without-whitespace\r\n{abc_hash}  QuillDock-2.1.0-macOS-arm64.dmg\r\n{abc_hash} *./QuillDock-2.1.0-windows-x64-setup.exe\r\n"
    );
    assert_eq!(
        parse_sha256sums(&sums, "QuillDock-2.1.0-macOS-arm64.dmg").as_deref(),
        Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
    );
    assert_eq!(
        parse_sha256sums(&sums, "QuillDock-2.1.0-windows-x64-setup.exe").as_deref(),
        Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
    );
    assert!(parse_sha256sums(&sums, "missing.dmg").is_none());

    let dir = std::env::temp_dir().join(format!("quill_sha256_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("sample.bin");
    std::fs::write(&file, b"abc").unwrap();

    assert_eq!(verify_file_sha256(&file, abc_hash), Ok(true));
    assert_eq!(
        verify_file_sha256(
            &file,
            "0000000000000000000000000000000000000000000000000000000000000000"
        ),
        Ok(false)
    );
    assert!(verify_file_sha256(&file, "not-a-hash").is_err());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn incremental_highlight_matches_fresh_parse_and_line_versions_track_edits() {
    let mut ed = Editor::new(None, None);
    let doc = "## 标题\n请检查 `inline_code`：\n\n```ts\nexport function calc(a: number, b: number): number {\n  const total = a + b;\n  return total * 2;\n}\n```\n\n```rust\npub fn check(x: Option<u32>) -> bool {\n    x.is_some()\n}\n```\n";
    ed.paste(doc);
    ed.highlighter.parse_sync(ed.buffer.rope());
    let v_line1_before = ed.line_version(1);
    let v_line5_before = ed.line_version(5);
    let v_line12_before = ed.line_version(12);

    // Edit inside TS block (line 5) -> line 1 and Rust line 12 keep exact same content/style version!
    let ts_pos = doc.find("a + b").unwrap() + 4;
    ed.selections = quill_core::SelectionSet::single(ts_pos);
    ed.insert_text(" + 10");
    assert_eq!(ed.line_version(1), v_line1_before);
    assert_ne!(ed.line_version(5), v_line5_before);
    assert_eq!(ed.line_version(12), v_line12_before);

    // Compare incremental snapshot against a completely fresh editor parse of the resulting text.
    let current = ed.export_all(false);
    let mut fresh = Editor::new(None, None);
    fresh.paste(&current);
    fresh.highlighter.parse_sync(fresh.buffer.rope());
    assert_eq!(ed.highlighter.snapshot.blocks, fresh.highlighter.snapshot.blocks);
    assert_eq!(ed.highlighter.snapshot.spans, fresh.highlighter.snapshot.spans);
}

proptest! {
    #[test]
    fn random_edits_undo_redo_are_exact(
        ops in prop::collection::vec(proptest::string::string_regex("[a-z0-9中😀\n]{1,6}").unwrap(), 1..25)
    ) {
        let mut ed = Editor::new(None, None);
        let mut history = vec![String::new()];
        for chunk in ops {
            ed.insert_text_with_kind(&chunk, quill_core::transaction::UndoGroupKind::Atomic);
            history.push(ed.export_all(false));
        }
        // Undo all the way back to empty.
        for expected in history.iter().rev().skip(1) {
            ed.command(Command::Undo);
            prop_assert_eq!(ed.export_all(false), expected.as_str());
        }
        // Redo all the way forward.
        for expected in history.iter().skip(1) {
            ed.command(Command::Redo);
            prop_assert_eq!(ed.export_all(false), expected.as_str());
        }
    }
}
