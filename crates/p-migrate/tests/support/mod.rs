//! Migrates a model of one file, and checks that both texts are right.

use p_migrate::{Options, migrate};
use p_span::SourceMap;

/// The new text and the notes. Both texts have to be correct, and the new one is final.
pub fn migrated_with(source: &str, options: &Options) -> (String, Vec<String>) {
    let once = |source: &str| {
        let mut sm = SourceMap::new();
        let file = sm.add_file("M.p", source.to_string());
        let parsed = p_syntax::parse(file, source);
        assert!(parsed.errors.is_empty(), "{:#?}\n{source}", parsed.errors);
        let files = [parsed.file];
        let (program, errors) = p_sema::analyze(&sm, &files, true);
        assert!(!errors.has_errors(), "{:#?}\n{source}", errors.diagnostics);
        let new = migrate(&sm, &files, &program, options);
        let place = |span: p_span::Span| &source[span.start as usize..span.end as usize];
        let notes = new.notes.iter().map(|n| {
            let span = n.labels[0].span;
            format!("{}: {}", place(span), n.message)
        });
        let notes: Vec<String> = notes.collect();
        let text = new.texts.into_iter().next();
        (text.map_or(source.to_string(), |(_, text)| text), notes)
    };
    let (text, notes) = once(source);
    let (again, _) = once(&text);
    assert_eq!(again, text);
    (text, notes)
}

pub fn migrated(source: &str) -> (String, Vec<String>) {
    let options = Options {
        keep_queues: false,
        ..Options::default()
    };
    migrated_with(source, &options)
}

/// Checks declarations that need nobody to look at them.
#[track_caller]
pub fn check(old: &str, new: &str) {
    let (text, notes) = migrated(old);
    assert_eq!(text, new);
    assert!(notes.is_empty(), "{notes:?}");
}
