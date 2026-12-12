#![forbid(unsafe_code)]
//! P project (`.pproj`) XML loader and source discovery (Phase 1 implementation pending).

use p_diag::Diagnostic;
use p_span::Span;

/// Parsed representation of a `.pproj` manifest (no filesystem I/O).
#[derive(Debug, Clone, Default)]
pub struct ProjectManifest {
    pub name: String,
    pub input_files: Vec<String>,
    pub include_projects: Vec<String>,
    pub foreign_files: Vec<String>,
}

/// Parses a `.pproj` XML document from text.
pub fn parse_pproj(xml: &str) -> Result<ProjectManifest, Diagnostic> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| {
        Diagnostic::bare_error(format!("invalid .pproj XML: {e}")).with_code("P0001")
    })?;
    let mut manifest = ProjectManifest::default();
    for node in doc.descendants().filter(|n| n.is_element()) {
        match node.tag_name().name() {
            "ProjectName" => {
                if let Some(t) = node.text() {
                    manifest.name = t.trim().to_string();
                }
            }
            "InputFileName" => {
                if let Some(t) = node.text() {
                    let trimmed = t.trim();
                    if trimmed.ends_with(".cs") || trimmed.ends_with(".java") {
                        manifest.foreign_files.push(trimmed.to_string());
                    } else if !trimmed.is_empty() {
                        manifest.input_files.push(trimmed.to_string());
                    }
                }
            }
            "IncludeProject" => {
                if let Some(t) = node.text() {
                    let trimmed = t.trim();
                    if !trimmed.is_empty() {
                        manifest.include_projects.push(trimmed.to_string());
                    }
                }
            }
            _ => {}
        }
    }
    let _ = Span::DUMMY;
    Ok(manifest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_basic_pproj_xml() {
        let xml = r#"
<Project>
  <ProjectName>ClientServer</ProjectName>
  <InputFiles>
    <PFile>./PSrc/</PFile>
    <InputFileName>./PSrc/Server.p</InputFileName>
    <InputFileName>./Foreign/Helper.cs</InputFileName>
  </InputFiles>
  <IncludeProject>../Shared/Shared.pproj</IncludeProject>
</Project>"#;
        let m = parse_pproj(xml).expect("valid pproj");
        assert_eq!(m.name, "ClientServer");
        assert_eq!(m.input_files, vec!["./PSrc/Server.p"]);
        assert_eq!(m.foreign_files, vec!["./Foreign/Helper.cs"]);
        assert_eq!(m.include_projects, vec!["../Shared/Shared.pproj"]);
    }
}
