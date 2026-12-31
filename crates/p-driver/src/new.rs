//! `p new`: a small project that works, to start from.

use p_diag::STD;
use p_project::is_project_name;
use p_syntax::TokenKind;

use crate::host::Host;

const HELP: &str = "\
Usage: p new <folder>

Creates a project with the name of the folder: a server and its clients, a spec, and two tests that
pass.

  p.toml   the name of the project, and the settings of `p check`
  src/     the machines
  spec/    what has to hold
  test/    the tests, with the machines that set them up
";

/// The files of a new project. In the first one, `NAME` stands for its name.
const FILES: [(&str, &str); 5] = [
    ("p.toml", include_str!("../new_project/p.toml")),
    ("src/Server.p", include_str!("../new_project/src/Server.p")),
    ("src/Client.p", include_str!("../new_project/src/Client.p")),
    (
        "spec/Answered.p",
        include_str!("../new_project/spec/Answered.p"),
    ),
    ("test/Tests.p", include_str!("../new_project/test/Tests.p")),
];

/// Runs `p new`. It never writes into a folder that has something in it.
pub fn run_new_cmd(args: &[String], host: &mut dyn Host) -> i32 {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        host.write_stdout(HELP);
        return 0;
    }
    let mut usage_error = |text: &str| {
        host.write_stderr(&format!("error: {text}\n"));
        2
    };
    let folder = match args {
        [] => return usage_error("p new needs the folder for the project, as in `p new lock`"),
        [arg, ..] if arg.starts_with('-') => {
            return usage_error(&format!("unrecognized option '{arg}'"));
        }
        [folder] => folder.trim_end_matches('/'),
        _ => return usage_error("p new creates one project"),
    };
    let name = folder.rsplit('/').next().unwrap_or(folder);
    if name == STD {
        return usage_error(
            "'std' is the library that comes with p, so no project can have this name",
        );
    }
    if !is_project_name(name) || TokenKind::keyword(name).is_some() {
        return usage_error(&format!(
            "'{name}' cannot be the name of a project: use letters, digits and '_', no digit at \
             the start, and no word that P reserves"
        ));
    }
    let has_content = host.read_dir(folder).is_ok_and(|files| !files.is_empty());
    if has_content || (host.exists(folder) && !host.is_dir(folder)) {
        host.write_stderr(&format!("error: '{folder}' exists already\n"));
        return 1;
    }
    for (file, text) in FILES {
        let path = format!("{folder}/{file}");
        let text = match file {
            "p.toml" => text.replace("NAME", name),
            _ => text.to_string(),
        };
        if let Err(e) = host.write_file(&path, &text) {
            host.write_stderr(&format!("error: failed to write '{path}': {e}\n"));
            return 1;
        }
    }
    host.write_stdout(&format!(
        "Created the project '{name}' in {folder}/. To check it:\n\n  cd {folder}\n  p check\n"
    ));
    0
}
