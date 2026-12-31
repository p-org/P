//! `p.toml`: the description of a project, or of a workspace with several projects.
//!
//! ```toml
//! [project]
//! name = "two_phase_commit"
//!
//! [dependencies]       # other projects, whose names are `common.Timer` here
//! common = { path = "../common" }
//!
//! [check]              # defaults for the options of `p check`
//! schedules = 1000
//!
//! [check.ci]           # p check --profile ci
//! schedules = 100000
//!
//! [workspace]          # p check --all
//! projects = ["tutorial/*"]
//! ```

use p_diag::{Diagnostic, STD, codes, did_you_mean};
use p_span::{FileId, Span};
use toml::Spanned;
use toml::de::{DeTable, DeValue};

/// The name of the file that describes a project.
pub const PROJECT_FILE: &str = "p.toml";

/// What a `p.toml` says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectFile {
    /// The name of the project. A file without one only lists other projects.
    pub name: Option<Text>,
    pub dependencies: Vec<Dependency>,
    pub check: CheckSettings,
    /// The folders of the projects that belong to this workspace. `*` stands for any folder.
    pub workspace: Option<Vec<Text>>,
}

/// One line of `[dependencies]`: `common = { path = "../common" }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dependency {
    /// The name of the other project, which P code writes in front of its names.
    pub name: Text,
    /// Its folder, seen from the folder of this file.
    pub path: Text,
}

/// A text with its place in the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text {
    pub text: String,
    pub span: Span,
}

/// The table `[check]`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckSettings {
    pub defaults: Vec<Setting>,
    /// `[check.ci]` and so on, by name.
    pub profiles: Vec<(Text, Vec<Setting>)>,
}

/// One line of `[check]`, as `p check` reads it from the command line: `["--schedules", "1000"]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Setting {
    pub args: Vec<String>,
    /// The place of the value.
    pub span: Span,
}

impl CheckSettings {
    /// The defaults, followed by the settings of the profile, which win. `None` if there is no such
    /// profile.
    pub fn with_profile(&self, profile: Option<&str>) -> Option<Vec<&Setting>> {
        let mut settings: Vec<&Setting> = self.defaults.iter().collect();
        if let Some(wanted) = profile {
            let (_, more) = self.profiles.iter().find(|(name, _)| name.text == wanted)?;
            settings.extend(more);
        }
        Some(settings)
    }
}

/// The names of all settings.
pub fn setting_names() -> impl Iterator<Item = &'static str> {
    SETTINGS.iter().map(|(name, _)| *name)
}

/// What a setting can be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// `true` stands for `--name`, and `false` for `--no-name`.
    Switch,
    Number,
    /// Such as 0.5.
    Seconds,
    Text,
    /// A number, or two of them: for unfair and for fair schedules.
    Steps,
}

/// The settings, which have the names of the options of `p check`.
const SETTINGS: &[(&str, Kind)] = &[
    ("default-buffer", Kind::Text),
    ("dpor", Kind::Switch),
    ("exact-state", Kind::Switch),
    ("invariants", Kind::Switch),
    ("jobs", Kind::Number),
    ("liveness", Kind::Switch),
    ("liveness-threshold", Kind::Number),
    ("max-depth", Kind::Number),
    ("max-queue-size", Kind::Number),
    ("max-states", Kind::Number),
    ("max-steps", Kind::Steps),
    ("mode", Kind::Text),
    ("scalarset", Kind::Switch),
    ("schedules", Kind::Number),
    ("seed", Kind::Number),
    ("shrink", Kind::Switch),
    ("strategy", Kind::Text),
    ("strict-lints", Kind::Switch),
    ("symmetry", Kind::Switch),
    ("timeout", Kind::Seconds),
];

impl ProjectFile {
    /// Reads the text of a `p.toml`. Reports all mistakes at once, except that the text has to be
    /// TOML first.
    pub fn parse(file: FileId, text: &str) -> Result<Self, Vec<Diagnostic>> {
        let mut reader = Reader {
            file,
            errors: Vec::new(),
        };
        let table = match DeTable::parse(text) {
            Ok(table) => table.into_inner(),
            Err(error) => {
                let at = error.span().unwrap_or(0..0);
                // An error at the end of the text is shown there, and not behind it.
                let span = reader.span(at.start.min(text.len())..at.end.min(text.len()));
                return Err(vec![invalid(span, error.message().to_string())]);
            }
        };
        let read = reader.root(&table);
        if reader.errors.is_empty() {
            return Ok(read);
        }
        // The tables come sorted by name.
        (reader.errors).sort_by_key(|error| error.primary_span().map(|span| span.start));
        Err(reader.errors)
    }
}

/// Whether `name` is a word that P code can write in front of a `.`. Which words P reserves is not
/// known here.
pub fn is_project_name(name: &str) -> bool {
    let is_letter = |c: char| c.is_ascii_alphabetic() || c == '_';
    name.starts_with(is_letter) && name.chars().all(|c| is_letter(c) || c.is_ascii_digit())
}

fn invalid(span: Span, message: impl Into<String>) -> Diagnostic {
    Diagnostic::error(span, message).with_code(codes::P_INVALID_TOML)
}

struct Reader {
    file: FileId,
    errors: Vec<Diagnostic>,
}

type Key<'a> = Spanned<std::borrow::Cow<'a, str>>;
type Value<'a> = Spanned<DeValue<'a>>;

impl Reader {
    fn span(&self, range: std::ops::Range<usize>) -> Span {
        Span::new(self.file, range.start as u32, range.end as u32)
    }

    fn root(&mut self, root: &DeTable<'_>) -> ProjectFile {
        let mut read = ProjectFile::default();
        let mut needs_project = Vec::new();
        for (key, value) in root {
            match key.get_ref().as_ref() {
                "project" => read.name = self.project(key, value),
                "dependencies" => {
                    needs_project.push(key);
                    read.dependencies = self.dependencies(value);
                }
                "check" => {
                    needs_project.push(key);
                    read.check = self.check(value);
                }
                "workspace" => read.workspace = self.workspace(key, value),
                _ => {
                    let known = ["project", "dependencies", "check", "workspace"];
                    self.unknown(key, "table", &known);
                }
            }
        }
        if root.is_empty() {
            let text = format!("an empty {PROJECT_FILE} describes nothing");
            let error = invalid(self.span(0..0), text);
            self.errors.push(error.with_help(EXAMPLE));
        } else if !root.iter().any(|(key, _)| key.get_ref() == "project") {
            for key in needs_project {
                let text = format!("[{}] needs a [project]", key.get_ref());
                let help = "it is about one project; a workspace only lists projects";
                let error = invalid(self.span(key.span()), text);
                self.errors.push(error.with_help(help));
            }
        }
        read
    }

    fn project(&mut self, key: &Key<'_>, value: &Value<'_>) -> Option<Text> {
        let (mut name, before) = (None, self.errors.len());
        for (key, value) in self.table("project", value)? {
            match key.get_ref().as_ref() {
                "name" => name = self.name(value),
                _ => self.unknown(key, "key", &["name"]),
            }
        }
        if name.is_none() && self.errors.len() == before {
            let error = invalid(self.span(key.span()), "a project needs a name");
            self.errors.push(error.with_help(EXAMPLE));
        }
        name
    }

    /// Other projects write the name in front of the names of this one, as in `common.Timer`.
    fn name(&mut self, value: &Value<'_>) -> Option<Text> {
        let name = self.text("name", value)?;
        if name.text == STD {
            let text = "'std' is the library that comes with p, so no project can have this name";
            self.errors.push(invalid(name.span, text));
            return None;
        }
        if is_project_name(&name.text) {
            return Some(name);
        }
        let text = format!("'{}' cannot be the name of a project", name.text);
        let help = "use letters, digits and '_', with no digit at the start: other projects write \
                    `name.Machine`";
        self.errors.push(invalid(name.span, text).with_help(help));
        None
    }

    fn dependencies(&mut self, value: &Value<'_>) -> Vec<Dependency> {
        let mut read = Vec::new();
        for (key, value) in self.table("dependencies", value).into_iter().flatten() {
            let name = Text {
                text: key.get_ref().to_string(),
                span: self.span(key.span()),
            };
            if name.text == STD {
                let error = invalid(
                    name.span,
                    "'std' comes with p, and every project can use it",
                );
                self.errors.push(error.with_help("leave out this line"));
                continue;
            }
            let (before, mut path) = (self.errors.len(), None);
            if let DeValue::Table(table) = value.get_ref() {
                for (key, value) in table {
                    match key.get_ref().as_ref() {
                        "path" => path = self.text("path", value),
                        _ => self.unknown(key, "key", &["path"]),
                    }
                }
            }
            match path {
                Some(path) => read.push(Dependency { name, path }),
                None if self.errors.len() == before => {
                    let text = format!("the project '{}' needs a path", name.text);
                    let help = format!("write `{0} = {{ path = \"../{0}\" }}`", name.text);
                    let error = invalid(self.span(value.span()), text);
                    self.errors.push(error.with_help(help));
                }
                None => {}
            }
        }
        read
    }

    fn check(&mut self, value: &Value<'_>) -> CheckSettings {
        let mut read = CheckSettings::default();
        for (key, value) in self.table("check", value).into_iter().flatten() {
            let name = key.get_ref().as_ref();
            let is_setting = SETTINGS.iter().any(|(setting, _)| *setting == name);
            if let (DeValue::Table(profile), false) = (value.get_ref(), is_setting) {
                let settings = (profile.iter())
                    .filter_map(|(key, value)| self.setting(key, value))
                    .collect();
                let name = Text {
                    text: name.to_string(),
                    span: self.span(key.span()),
                };
                read.profiles.push((name, settings));
            } else {
                read.defaults.extend(self.setting(key, value));
            }
        }
        read
    }

    fn setting(&mut self, key: &Key<'_>, value: &Value<'_>) -> Option<Setting> {
        let name = key.get_ref().as_ref();
        let Some((_, kind)) = SETTINGS.iter().find(|(setting, _)| *setting == name) else {
            let known: Vec<&str> = setting_names().collect();
            self.unknown(key, "setting", &known);
            return None;
        };
        let number = |value: &Value<'_>| match value.get_ref() {
            DeValue::Integer(n) if n.radix() == 10 && !n.as_str().starts_with('-') => {
                Some(n.as_str().trim_start_matches('+').to_string())
            }
            _ => None,
        };
        let arg = match (kind, value.get_ref()) {
            (Kind::Switch, DeValue::Boolean(true)) => Some(None),
            (Kind::Switch, DeValue::Boolean(false)) => {
                return Some(Setting {
                    args: vec![format!("--no-{name}")],
                    span: self.span(value.span()),
                });
            }
            (Kind::Text, DeValue::String(text)) => Some(Some(text.to_string())),
            (Kind::Seconds, DeValue::Float(n)) => Some(Some(n.as_str().to_string())),
            (Kind::Steps, DeValue::Array(both)) if both.len() == 2 => {
                (both.iter().map(number).collect::<Option<Vec<_>>>()).map(|n| Some(n.join(",")))
            }
            (Kind::Number | Kind::Seconds | Kind::Steps, _) => number(value).map(Some),
            _ => None,
        };
        let Some(arg) = arg else {
            let wanted = match kind {
                Kind::Switch => "true or false",
                Kind::Number => "a whole number that is not negative",
                Kind::Seconds => "a number of seconds",
                Kind::Text => "a text in quotes",
                Kind::Steps => "a number, or two: `[10000, 100000]`",
            };
            self.wrong_type(name, wanted, value);
            return None;
        };
        let args = std::iter::once(format!("--{name}")).chain(arg).collect();
        let span = self.span(value.span());
        Some(Setting { args, span })
    }

    fn workspace(&mut self, key: &Key<'_>, value: &Value<'_>) -> Option<Vec<Text>> {
        let (mut projects, before) = (None, self.errors.len());
        for (key, value) in self.table("workspace", value)? {
            match (key.get_ref().as_ref(), value.get_ref()) {
                ("projects", DeValue::Array(list)) => {
                    projects = Some(
                        (list.iter())
                            .filter_map(|v| self.text("projects", v))
                            .collect(),
                    );
                }
                ("projects", _) => self.wrong_type("projects", "a list of folders", value),
                _ => self.unknown(key, "key", &["projects"]),
            }
        }
        let is_empty = projects.as_ref().is_none_or(Vec::is_empty);
        if is_empty && self.errors.len() == before {
            let error = invalid(
                self.span(key.span()),
                "a workspace needs a list of projects",
            );
            let help = "write, for example, `projects = [\"client\", \"tutorial/*\"]`";
            self.errors.push(error.with_help(help));
        }
        projects
    }

    fn table<'a, 'b>(&mut self, name: &str, value: &'b Value<'a>) -> Option<&'b DeTable<'a>> {
        if let DeValue::Table(table) = value.get_ref() {
            return Some(table);
        }
        self.wrong_type(name, &format!("a table: `[{name}]`"), value);
        None
    }

    fn text(&mut self, name: &str, value: &Value<'_>) -> Option<Text> {
        if let DeValue::String(text) = value.get_ref() {
            let (text, span) = (text.to_string(), self.span(value.span()));
            return Some(Text { text, span });
        }
        self.wrong_type(name, "a text in quotes", value);
        None
    }

    fn wrong_type(&mut self, name: &str, wanted: &str, value: &Value<'_>) {
        let error = invalid(
            self.span(value.span()),
            format!("'{name}' has to be {wanted}"),
        );
        self.errors.push(error);
    }

    fn unknown(&mut self, key: &Key<'_>, what: &str, known: &[&str]) {
        let name = key.get_ref().as_ref();
        let error = invalid(self.span(key.span()), format!("unknown {what} '{name}'"));
        self.errors
            .push(match did_you_mean(name, known.iter().copied()) {
                Some(meant) => error.with_help(format!("did you mean '{meant}'?")),
                None => error.with_help(format!("known here: {}", known.join(", "))),
            });
    }
}

const EXAMPLE: &str = "write, for example, `[project]` and below it `name = \"two_phase_commit\"`";
