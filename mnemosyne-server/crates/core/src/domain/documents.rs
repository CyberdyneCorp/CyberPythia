//! Detection, classification and chunking of documentation files.

use super::enums::DocumentType;
use super::text::{basename, split_lines, strip, truncate_chars};

const DOC_DIRS: [&str; 3] = ["docs/", "doc/", "documentation/"];
const OPENSPEC_DIRS: [&str; 3] = ["openspec/", "specs/", "changes/"];
const MARKDOWN_CHUNK_CHARS: usize = 6000;

fn starts_with_any(path: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|prefix| path.starts_with(prefix))
}

fn well_known(name: &str) -> Option<DocumentType> {
    match name.split('.').next()? {
        "contributing" => Some(DocumentType::Contributing),
        "architecture" => Some(DocumentType::Architecture),
        "security" => Some(DocumentType::Security),
        "changelog" => Some(DocumentType::Changelog),
        "roadmap" => Some(DocumentType::Roadmap),
        _ => None,
    }
}

/// Whether a repository path is captured as documentation.
pub fn is_documentation_path(path: &str) -> bool {
    let lower = path.to_lowercase();
    if ![".md", ".markdown", ".mdx"].iter().any(|suffix| lower.ends_with(suffix)) {
        return false;
    }
    let name = basename(&lower);
    name.starts_with("readme")
        || starts_with_any(&lower, &DOC_DIRS)
        || starts_with_any(&lower, &OPENSPEC_DIRS)
        || (!lower.contains('/') && well_known(name).is_some())
}

pub fn classify(path: &str) -> DocumentType {
    let lower = path.to_lowercase();
    let name = basename(&lower);
    if name.starts_with("readme") {
        DocumentType::Readme
    } else if starts_with_any(&lower, &OPENSPEC_DIRS) {
        DocumentType::OpenSpec
    } else if let Some(kind) = well_known(name) {
        kind
    } else if starts_with_any(&lower, &DOC_DIRS) {
        DocumentType::Docs
    } else {
        DocumentType::GenericMarkdown
    }
}

/// The first level-one heading, or the file name.
pub fn title(path: &str, content: &str) -> String {
    split_lines(content)
        .into_iter()
        .find_map(|line| strip(line).strip_prefix("# "))
        .map_or_else(|| basename(path).to_owned(), |heading| strip(heading).to_owned())
}

/// Sections bounded by level-one and level-two headings, split further when oversized.
pub fn chunk_markdown(content: &str) -> Vec<String> {
    let mut sections: Vec<Vec<&str>> = Vec::new();
    for line in split_lines(content) {
        let is_heading = line.starts_with("# ") || line.starts_with("## ");
        match sections.last_mut() {
            Some(section) if !is_heading => section.push(line),
            _ => sections.push(vec![line]),
        }
    }
    sections.iter().flat_map(|section| split_section(strip(&section.join("\n")))).collect()
}

fn split_section(mut text: &str) -> Vec<String> {
    let mut chunks = Vec::new();
    while !text.is_empty() {
        let head = truncate_chars(text, MARKDOWN_CHUNK_CHARS);
        chunks.push(head.to_owned());
        text = &text[head.len()..];
    }
    chunks
}
