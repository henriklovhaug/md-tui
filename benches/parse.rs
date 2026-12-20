use std::hint::black_box;

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use md_tui::parser::{MdParser, ReflowCache, Rule, parse_markdown, reflow_document};
use pest::Parser;

fn local_file(relative: &str) -> Option<String> {
    std::fs::read_to_string(format!("{}/{}", env!("CARGO_MANIFEST_DIR"), relative)).ok()
}

fn synthetic_paragraphs(paragraphs: usize) -> String {
    let sentence = "The quick brown fox jumps over the lazy dog while some \
**bold** and *italic* and `code` text appears here to be wrapped. ";
    let mut doc = String::with_capacity(paragraphs * 160);
    for i in 0..paragraphs {
        doc.push_str(&format!("## Heading {i}\n\n{sentence}\n\n"));
    }
    doc
}

fn synthetic_list(items: usize) -> String {
    let mut doc = String::with_capacity(items * 80);
    for i in 0..items {
        doc.push_str(&format!(
            "- Item number {i} with enough text to wrap around the viewport width\n"
        ));
    }
    doc
}

fn synthetic_table(rows: usize) -> String {
    let mut doc = String::with_capacity(rows * 60 + 80);
    doc.push_str("| Column one | Column two | Column three |\n| --- | --- | --- |\n");
    for i in 0..rows {
        doc.push_str(&format!(
            "| Value {i} | Another value {i} | Yet another {i} |\n"
        ));
    }
    doc
}

fn synthetic_code(lines: usize) -> String {
    let mut doc = String::with_capacity(lines * 40 + 20);
    doc.push_str("```rust\n");
    for i in 0..lines {
        doc.push_str(&format!("fn function_{i}(x: i32) -> i32 {{ x + {i} }}\n"));
    }
    doc.push_str("```\n");
    doc
}

fn documents() -> Vec<(&'static str, String)> {
    let mut docs = vec![
        ("paragraphs (30K)", synthetic_paragraphs(200)),
        ("list (20K)", synthetic_list(250)),
        ("table (15K)", synthetic_table(250)),
        ("code (15K)", synthetic_code(350)),
    ];
    for (name, relative) in [
        ("university notes (7K)", "md_tests/900-lecture1.md"),
        ("code-heavy (28K)", "md_tests/test2.md"),
        ("mixed (10K)", "test5.md"),
    ] {
        if let Some(content) = local_file(relative) {
            docs.push((name, content));
        }
    }
    docs
}

fn raw_pest(c: &mut Criterion) {
    let mut group = c.benchmark_group("pest");
    for (name, content) in documents() {
        group.bench_with_input(BenchmarkId::new("parse", name), &content, |b, content| {
            b.iter(|| {
                let pairs = MdParser::parse(Rule::txt, black_box(content));
                black_box(pairs.map(|pairs| pairs.count()).ok())
            });
        });
    }
    group.finish();
}

fn pipeline(c: &mut Criterion) {
    let mut group = c.benchmark_group("pipeline");
    for (name, content) in documents() {
        group.bench_with_input(
            BenchmarkId::new("parse_markdown", name),
            &content,
            |b, content| {
                b.iter(|| black_box(parse_markdown(None, black_box(content), 80).height()));
            },
        );
    }
    group.finish();
}

// Time per byte stays flat only if the pipeline is linear.
fn scaling(c: &mut Criterion) {
    let mut group = c.benchmark_group("scaling");
    for (name, content) in [
        ("1x", synthetic_paragraphs(100)),
        ("4x", synthetic_paragraphs(400)),
        ("16x", synthetic_paragraphs(1600)),
    ] {
        group.bench_with_input(BenchmarkId::new("pest", name), &content, |b, content| {
            b.iter(|| {
                let pairs = MdParser::parse(Rule::txt, black_box(content));
                black_box(pairs.map(|pairs| pairs.count()).ok())
            });
        });
        group.bench_with_input(
            BenchmarkId::new("parse_markdown", name),
            &content,
            |b, content| {
                b.iter(|| black_box(parse_markdown(None, black_box(content), 80).height()));
            },
        );
    }
    group.finish();
}

// A window drag re-wraps the whole document on every width change. The
// reflow cache keeps the width-independent tree, so only the first change
// pays the grammar; later changes clone the tree and rebuild.
fn reflow(c: &mut Criterion) {
    let mut group = c.benchmark_group("reflow");
    for (name, content) in documents() {
        group.bench_with_input(
            BenchmarkId::new("cache_miss", name),
            &content,
            |b, content| {
                b.iter(|| {
                    let mut cache = ReflowCache::default();
                    black_box(reflow_document(None, black_box(content), 120, &mut cache).height())
                });
            },
        );
        group.bench_with_input(
            BenchmarkId::new("cache_hit", name),
            &content,
            |b, content| {
                let mut cache = ReflowCache::default();
                let _ = reflow_document(None, black_box(content), 80, &mut cache);
                b.iter(|| {
                    black_box(reflow_document(None, black_box(content), 120, &mut cache).height())
                });
            },
        );
    }
    group.finish();
}

criterion_group!(benches, raw_pest, pipeline, reflow, scaling);
criterion_main!(benches);
