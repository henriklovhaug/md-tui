use std::hint::black_box;

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use md_tui::nodes::root::Component;
use md_tui::parser::parse_markdown;
use ratatui::{Terminal, backend::TestBackend};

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
    let mut doc = String::with_capacity(rows * 90 + 80);
    doc.push_str("| Column one | Column two | Column three |\n| --- | --- | --- |\n");
    for i in 0..rows {
        doc.push_str(&format!(
            "| Value {i} with extra words | Another value {i} that is longer | Yet another value {i} |\n"
        ));
    }
    doc
}

fn synthetic_giant_code(lines: usize) -> String {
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
        // One component spanning the whole document: the viewport check bounds
        // the component count, not a single component's size.
        ("giant list (200K)", synthetic_list(2500)),
        ("giant code (200K)", synthetic_giant_code(5000)),
        ("table (15K)", synthetic_table(250)),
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

fn frame_render(c: &mut Criterion) {
    let mut group = c.benchmark_group("render");
    for (name, content) in documents() {
        let mut markdown = parse_markdown(None, &content, 80);
        group.bench_function(BenchmarkId::new("frame", name), move |b| {
            let mut terminal = Terminal::new(TestBackend::new(80, 24)).expect("test terminal");
            b.iter(|| {
                markdown.set_scroll(0);
                let mut links = md_tui::links::LinkRegions::default();
                terminal
                    .draw(|f| {
                        let area = f.area();
                        for child in markdown.children_mut() {
                            if let Component::TextComponent(comp) = child {
                                if comp.is_hidden() {
                                    continue;
                                }
                                if comp.y_offset().saturating_sub(comp.scroll_offset())
                                    >= area.height
                                {
                                    continue;
                                }
                                md_tui::pages::markdown_renderer::render_text_component(
                                    comp,
                                    area,
                                    f.buffer_mut(),
                                    &mut links,
                                );
                            }
                        }
                    })
                    .expect("draw");
            });
        });
    }
    group.finish();
}

// Widget::render takes the component by value, so every frame clones the
// whole word tree of each visible component.
fn clone_cost(c: &mut Criterion) {
    let mut group = c.benchmark_group("clone");
    for (name, content) in documents() {
        let markdown = parse_markdown(None, &content, 80);
        group.bench_with_input(
            BenchmarkId::new("components", name),
            &markdown,
            |b, markdown| {
                b.iter(|| {
                    let components = markdown.components();
                    black_box(components.into_iter().cloned().collect::<Vec<_>>().len())
                });
            },
        );
    }
    group.finish();
}

criterion_group!(benches, frame_render, clone_cost);
criterion_main!(benches);
