//! The library `std`: P files that are built into `p`.
//!
//! Each file stands alone. A program only gets the files whose names it uses, so that reports and
//! exports do not show machines that nobody asked for.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use p_diag::STD;
use p_sema::Projects;
use p_sema::projects::names_declared_in;
use p_span::{FileId, SourceMap};
use p_syntax::ast::ProgramFile;

/// A file of the library, under the name that places in it have in messages.
#[derive(Debug)]
pub struct LibraryFile {
    pub path: &'static str,
    pub text: &'static str,
}

pub const LIBRARY: [LibraryFile; 2] = [
    LibraryFile {
        path: "<std>/FailureInjector.p",
        text: include_str!("../std/FailureInjector.p"),
    },
    LibraryFile {
        path: "<std>/Timer.p",
        text: include_str!("../std/Timer.p"),
    },
];

/// What each file declares.
fn declared() -> &'static [Vec<String>] {
    static DECLARED: OnceLock<Vec<Vec<String>>> = OnceLock::new();
    DECLARED.get_or_init(|| {
        let parse = |file: &LibraryFile| p_syntax::parse(FileId(0), file.text).file;
        LIBRARY.iter().map(parse).map(names_declared_in).collect()
    })
}

/// Adds the files of the library whose names are `used`.
pub(crate) fn add_used_files(
    used: &BTreeSet<String>,
    sm: &mut SourceMap,
    projects: &mut Projects,
    files: &mut Vec<ProgramFile>,
) {
    for (file, names) in LIBRARY.iter().zip(declared()) {
        if names.iter().any(|name| used.contains(name)) {
            let id = sm.add_file(file.path, file.text);
            projects.add_file(STD, &[], id, false);
            files.push(p_syntax::parse(id, file.text).file);
        } else {
            for name in names {
                projects.add_unused_name(&format!("{STD}.{name}"));
            }
        }
    }
}
