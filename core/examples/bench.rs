use std::hint::black_box;
use std::time::{Duration, Instant};

use quill_core::command::Command;
use quill_core::editor::Editor;
use quill_core::json_tool::{process_json, JsonOp};
use quill_core::search::SearchOptions;
use quill_core::segment::LanguageMode;
use quill_core::selection::{Selection, SelectionSet};
use quill_core::sql_tool::{process_sql, SqlOp};

fn median_us(mut samples: Vec<f64>) -> f64 {
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
    samples[samples.len() / 2]
}

fn bench<F: FnMut()>(name: &str, warmup: usize, iters: usize, mut f: F) -> f64 {
    for _ in 0..warmup {
        f();
    }
    let mut samples = Vec::with_capacity(iters);
    for _ in 0..iters {
        let t0 = Instant::now();
        f();
        let dt: Duration = t0.elapsed();
        samples.push(dt.as_secs_f64() * 1_000_000.0);
    }
    let med = median_us(samples);
    println!("{:<52} {:>12.2} us", name, med);
    med
}

fn build_mixed_auto_doc(blocks: usize) -> String {
    let mut out = String::with_capacity(blocks * 900);
    for i in 0..blocks {
        out.push_str(&format!(
            "## 模块说明 #{i}\n请检查下面的接口实现，确保 `request_id` 与 `retry_budget` 在高并发下保持幂等：\n\n"
        ));
        match i % 3 {
            0 => {
                out.push_str("```ts\n");
                for j in 0..18 {
                    out.push_str(&format!(
                        "export async function handleItem_{i}_{j}(ctx: Context, id: number): Promise<Result> {{\n  const key = `item_${{id}}_${{{j}}}`;\n  if (ctx.cache.has(key)) {{ return ctx.cache.get(key)!; }}\n  return await ctx.db.query(key, {{ timeout: 1500, retries: 3 }});\n}}\n"
                    ));
                }
                out.push_str("```\n\n");
            }
            1 => {
                out.push_str("```rust\n");
                for j in 0..18 {
                    out.push_str(&format!(
                        "pub fn compute_metric_{i}_{j}(items: &[u64], scale: u64) -> Option<u64> {{\n    let mut acc = 0u64;\n    for &v in items {{\n        acc = acc.checked_add(v.saturating_mul(scale))?;\n    }}\n    Some(acc)\n}}\n"
                    ));
                }
                out.push_str("```\n\n");
            }
            _ => {
                out.push_str("```sql\n");
                for j in 0..14 {
                    out.push_str(&format!(
                        "SELECT u.id, u.email, COUNT(o.id) AS total_orders FROM users u LEFT JOIN orders o ON o.user_id = u.id WHERE u.region = 'ap-east-{j}' AND u.active = TRUE GROUP BY u.id, u.email ORDER BY total_orders DESC LIMIT 50;\n"
                    ));
                }
                out.push_str("```\n\n");
            }
        }
    }
    out
}

fn build_large_ts_doc(funcs: usize) -> String {
    let mut out = String::with_capacity(funcs * 260);
    for i in 0..funcs {
        out.push_str(&format!(
            "export function processRecord_{i}(input: Record<string, unknown>, flag: boolean): number {{\n  const label = \"entry_{i}\";\n  const value = Number(input[label] ?? {i});\n  if (flag && value > 42) {{\n    return value * 2 + {i};\n  }}\n  return value - 1;\n}}\n"
        ));
    }
    out
}

fn build_json_doc(records: usize) -> String {
    let mut out = String::with_capacity(records * 180);
    out.push_str("{\"service\":\"quilldock\",\"version\":2,\"items\":[");
    for i in 0..records {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "{{\"id\":{},\"trace_id\":\"tr_{:08x}\",\"active\":{},\"score\":{}.25,\"tags\":[\"fast\",\"native\",\"utf8\"],\"meta\":{{\"retry\":{},\" note \":\"中文测试 \\\"ok\\\"\"}}}}",
            9007199254740993u64 + i as u64,
            i * 2654435761,
            if i % 2 == 0 { "true" } else { "false" },
            i,
            i % 5
        ));
    }
    out.push_str("]}");
    out
}

fn build_sql_doc(queries: usize) -> String {
    let mut out = String::with_capacity(queries * 260);
    for i in 0..queries {
        out.push_str(&format!(
            "select u.id, u.user_name as name, count(ev.id) as cnt, coalesce(sum(ev.amount), 0) as total from app_users u inner join user_events ev on ev.user_id = u.id where u.org_id = {i} and ev.created_at between '2026-01-01' and '2026-12-31' and (ev.status = 'paid' or ev.status = 'settled') group by u.id, u.user_name having count(ev.id) > 3 order by total desc limit 25;\n"
        ));
    }
    out
}

fn main() {
    println!("=== QuillDock Core Performance Benchmark ===");
    let auto_doc = build_mixed_auto_doc(36); // ~131 KB, 36 code blocks + prose
    let ts_doc = build_large_ts_doc(700); // ~168 KB, 5,600 lines
    let ts_huge = build_large_ts_doc(2500); // ~615 KB, 20,000 lines
    let json_compact = build_json_doc(2500); // ~400 KB JSON
    let sql_raw = build_sql_doc(600); // ~213 KB SQL

    println!(
        "Corpus sizes: auto={} KB, ts={} KB ({}L), ts_huge={} KB ({}L), json={} KB, sql={} KB\n",
        auto_doc.len() / 1024,
        ts_doc.len() / 1024,
        ts_doc.lines().count(),
        ts_huge.len() / 1024,
        ts_huge.lines().count(),
        json_compact.len() / 1024,
        sql_raw.len() / 1024,
    );

    // 1. Auto-mode keystroke + backspace (prose edit among 36 fenced blocks)
    let mut ed_auto = Editor::new(None, None);
    ed_auto.paste(&auto_doc);
    // Position in prose header near middle of doc
    let prose_pos = auto_doc.find("## 模块说明 #18").unwrap() + "## 模块说明 #18".len();
    bench("1a. auto_mode_prose_keystroke+bs (131KB, 36 blocks)", 3, 15, || {
        ed_auto.selections = SelectionSet::single(prose_pos);
        black_box(ed_auto.insert_text("x"));
        black_box(ed_auto.command(Command::Backspace));
    });

    // 1b. Auto-mode keystroke inside a fenced code block among 36 blocks
    let code_pos = auto_doc.find("handleItem_18_9").unwrap() + 10;
    bench("1b. auto_mode_code_keystroke+bs (131KB, 36 blocks)", 3, 15, || {
        ed_auto.selections = SelectionSet::single(code_pos);
        black_box(ed_auto.insert_text("x"));
        black_box(ed_auto.command(Command::Backspace));
    });

    // 2. Explicit TS mode initial full parse + flatten_spans (168KB, 5600 lines)
    let mut ed_ts = Editor::new(None, None);
    ed_ts.set_mode(LanguageMode::Web);
    ed_ts.paste(&ts_doc);
    bench("2a. ts_explicit_full_parse (168KB, 5600L)", 1, 7, || {
        ed_ts.highlighter.parse_sync(ed_ts.buffer.rope());
        black_box(ed_ts.highlighter.snapshot.spans.len());
    });

    // 2b. Explicit TS mode single keystroke + backspace (168KB, 5600 lines)
    bench("2b. ts_explicit_keystroke+bs (168KB, 5600L)", 3, 15, || {
        let mid = ed_ts.buffer.len_bytes() / 2;
        ed_ts.selections = SelectionSet::single(ed_ts.buffer.clamp_to_grapheme(mid));
        black_box(ed_ts.insert_text("x"));
        black_box(ed_ts.command(Command::Backspace));
    });

    // 3. Multi-cursor: 2,500 cursors typing + backspace on 20,000-line highlighted TS doc
    let mut ed_mc = Editor::new(None, None);
    ed_mc.set_mode(LanguageMode::Web);
    ed_mc.paste(&ts_huge);
    ed_mc.highlighter.parse_sync(ed_mc.buffer.rope());
    bench("3. multicursor_2500_type+bs (615KB, 20000L TS)", 1, 5, || {
        let carets: Vec<Selection> = (0..2500)
            .map(|line| Selection::caret(ed_mc.buffer.line_end_byte(line * 8)))
            .collect();
        ed_mc.selections = SelectionSet::from_ranges(carets, 2499);
        black_box(ed_mc.insert_text("!"));
        black_box(ed_mc.command(Command::Backspace));
    });

    // 4a. Find literal all matches (615KB, 10,000 matches)
    let mut ed_search = Editor::new(None, None);
    ed_search.set_mode(LanguageMode::Plain);
    ed_search.paste(&ts_huge);
    bench("4a. find_literal_10000_matches (615KB)", 3, 15, || {
        black_box(ed_search.find("value", SearchOptions::default()));
    });

    // 4b. Replace-All 10,000 matches + Undo on 615KB highlighted TS doc
    let mut ed_rep = Editor::new(None, None);
    ed_rep.set_mode(LanguageMode::Web);
    ed_rep.paste(&ts_huge);
    ed_rep.highlighter.parse_sync(ed_rep.buffer.rope());
    bench("4b. replace_all_10000_matches+undo (615KB TS)", 1, 5, || {
        ed_rep.find("value", SearchOptions::default());
        black_box(ed_rep.replace_all("computedVal"));
        black_box(ed_rep.command(Command::Undo));
    });

    // 4c. Add-Next-Occurrence (Cmd+D) x 300 on 615KB doc
    bench("4c. cmd_d_add_next_occurrence_x300 (615KB)", 1, 5, || {
        ed_search.selections = SelectionSet::single(0);
        for _ in 0..300 {
            black_box(ed_search.add_next_occurrence());
        }
    });

    // 5. Viewport line_snapshot (60 visible lines x 100 frames on 20,000L TS doc w/ 1000 cursors + search)
    let mut ed_vp = Editor::new(None, None);
    ed_vp.set_mode(LanguageMode::Web);
    ed_vp.paste(&ts_huge);
    ed_vp.highlighter.parse_sync(ed_vp.buffer.rope());
    ed_vp.find("value", SearchOptions::default());
    let vp_carets: Vec<Selection> = (0..1000)
        .map(|line| Selection::caret(ed_vp.buffer.line_end_byte(line * 15)))
        .collect();
    ed_vp.selections = SelectionSet::from_ranges(vp_carets, 500);
    bench("5. viewport_60_lines_x_100_frames (6000 snaps)", 2, 9, || {
        for frame in 0..100 {
            let base = (frame * 137) % 19_000;
            for l in base..(base + 60) {
                black_box(ed_vp.line_snapshot(l));
            }
        }
    });

    // 6. JSON Pretty & Compact (400KB)
    bench("6. json_pretty_format (400KB)", 2, 11, || {
        black_box(process_json(black_box(&json_compact), JsonOp::Pretty, false));
    });

    // 7. SQL Pretty & Compact (213KB)
    bench("7. sql_pretty_format (213KB)", 2, 11, || {
        black_box(process_sql(black_box(&sql_raw), SqlOp::Pretty));
    });
}
