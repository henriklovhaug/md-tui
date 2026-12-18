use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use md_tui::nodes::word::{Word, WordType};
use md_tui::search::find_with_ref;

fn document(words: usize) -> Vec<Word> {
    let sentence = "The quick brown fox jumps over the lazy dog while some \
**bold** and *italic* and `code` text appears here to be wrapped ";
    let mut doc = Vec::with_capacity(words);
    while doc.len() < words {
        for word in sentence.split_whitespace() {
            doc.push(Word::new(word.to_string(), WordType::Normal));
            if doc.len() >= words {
                break;
            }
        }
    }
    doc
}

fn search(c: &mut Criterion) {
    let words = document(100_000);
    c.bench_function("search/find_with_ref (100K words)", |b| {
        b.iter(|| {
            let refs: Vec<&Word> = words.iter().collect();
            black_box(find_with_ref(black_box("the fox"), refs).len());
        });
    });
}

criterion_group!(benches, search);
criterion_main!(benches);
