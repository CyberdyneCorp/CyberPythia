//! Heuristic code chunker.
//!
//! Finds declared symbols, bounds each by braces or indentation, windows the remaining lines
//! and splits oversized chunks. Stored chunks came from the Python version, so the output
//! must stay identical.

use super::enums::ChunkType;
use super::text::{is_space, static_regex, strip};

static_regex!(
    BRACE_DECLARATION,
    concat!(
        r"^\s*(?:(?:export|public|private|protected|internal|static|async|final|abstract|pub",
        r"|const|virtual|override|inline)\s+)*",
        r"(?P<kw>class|interface|struct|trait|enum|impl|func|function|fn)\b",
        r"\s*(?P<name>[A-Za-z_]\w*)?"
    )
);
static_regex!(CONTROL_STATEMENT, r"^\s*(?:if|for|while|switch|return|else|do|catch|sizeof)\b");
// A C-family function without a keyword: `int main() {`.
static_regex!(
    C_FUNCTION,
    concat!(
        r"^\s*(?:[A-Za-z_][\w:<>*&,\[\]\s]*?\s+[*&]?)+",
        r"(?P<name>[A-Za-z_]\w*)\s*\([^;{]*\)\s*(?:const|noexcept|override|final)?\s*\{?\s*$"
    )
);
static_regex!(
    PYTHON_DECLARATION,
    r"^(?P<indent>\s*)(?:async\s+)?(?P<kw>def|class)\s+(?P<name>[A-Za-z_]\w*)"
);

const BRACE_LANGUAGES: [&str; 13] = [
    "C",
    "C++",
    "Java",
    "Go",
    "TypeScript",
    "JavaScript",
    "Svelte",
    "Solidity",
    "Rust",
    "Kotlin",
    "PHP",
    "SystemVerilog",
    "Verilog",
];

/// A chunk of a source file; line numbers are 1-based and inclusive.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CodeChunk {
    pub chunk_type: ChunkType,
    pub symbol_name: Option<String>,
    pub start_line: usize,
    pub end_line: usize,
    pub content: String,
}

/// A symbol's 0-based, inclusive line range.
struct Span {
    start: usize,
    end: usize,
    kind: ChunkType,
    name: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct CodeChunker {
    pub window_lines: usize,
    pub overlap: usize,
    pub max_chunk_lines: usize,
}

impl Default for CodeChunker {
    fn default() -> Self {
        Self { window_lines: 80, overlap: 10, max_chunk_lines: 120 }
    }
}

impl CodeChunker {
    pub fn chunk(&self, content: &str, language: Option<&str>) -> Vec<CodeChunk> {
        let lines: Vec<&str> = content.split('\n').collect();
        if is_blank(&lines) {
            return Vec::new();
        }
        let spans = match language {
            Some("Python") => python_spans(&lines),
            Some(name) if BRACE_LANGUAGES.contains(&name) => brace_spans(&lines),
            _ => Vec::new(),
        };
        self.assemble(&lines, spans).into_iter().flat_map(|c| self.enforce_max(c)).collect()
    }

    /// Symbol chunks, plus windows over the lines between them.
    fn assemble(&self, lines: &[&str], spans: Vec<Span>) -> Vec<CodeChunk> {
        let mut chunks = Vec::new();
        let mut cursor = 0;
        for span in spans {
            if span.start > cursor {
                self.push_windows(&mut chunks, lines, cursor, span.start - 1);
            }
            chunks.push(CodeChunk {
                chunk_type: span.kind,
                symbol_name: span.name,
                start_line: span.start + 1,
                end_line: span.end + 1,
                content: lines[span.start..=span.end].join("\n"),
            });
            cursor = span.end + 1;
        }
        if cursor < lines.len() {
            self.push_windows(&mut chunks, lines, cursor, lines.len() - 1);
        }
        chunks
    }

    fn push_windows(&self, chunks: &mut Vec<CodeChunk>, lines: &[&str], start: usize, end: usize) {
        if is_blank(&lines[start..=end]) {
            return;
        }
        chunks.extend(self.windows(start, end).into_iter().map(|(s, e)| CodeChunk {
            chunk_type: if e - s < self.window_lines {
                ChunkType::Module
            } else {
                ChunkType::Window
            },
            symbol_name: None,
            start_line: s + 1,
            end_line: e + 1,
            content: lines[s..=e].join("\n"),
        }));
    }

    fn windows(&self, start: usize, end: usize) -> Vec<(usize, usize)> {
        if end - start < self.window_lines {
            return vec![(start, end)];
        }
        let step = self.window_lines.saturating_sub(self.overlap).max(1);
        let mut windows = Vec::new();
        let mut s = start;
        loop {
            let e = (s + self.window_lines - 1).min(end);
            windows.push((s, e));
            if e == end {
                return windows;
            }
            s += step;
        }
    }

    fn enforce_max(&self, chunk: CodeChunk) -> Vec<CodeChunk> {
        if chunk.end_line - chunk.start_line < self.max_chunk_lines {
            return vec![chunk];
        }
        let lines: Vec<&str> = chunk.content.split('\n').collect();
        self.windows(0, lines.len() - 1)
            .into_iter()
            .map(|(s, e)| CodeChunk {
                chunk_type: chunk.chunk_type,
                symbol_name: chunk.symbol_name.clone(),
                start_line: chunk.start_line + s,
                end_line: chunk.start_line + e,
                content: lines[s..=e].join("\n"),
            })
            .collect()
    }
}

fn is_blank(lines: &[&str]) -> bool {
    lines.iter().all(|line| strip(line).is_empty())
}

fn brace_spans(lines: &[&str]) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let Some((kind, name)) = brace_symbol(lines, i) else {
            i += 1;
            continue;
        };
        let end = brace_body_end(lines, i);
        spans.push(Span { start: i, end, kind, name });
        i = end + 1;
    }
    spans
}

fn brace_symbol(lines: &[&str], i: usize) -> Option<(ChunkType, Option<String>)> {
    if let Some(found) = BRACE_DECLARATION.captures(lines[i]) {
        let name = found.name("name").map(|m| m.as_str().to_owned());
        return Some((keyword_type(&found["kw"]), name));
    }
    if CONTROL_STATEMENT.is_match(lines[i]) {
        return None;
    }
    let found = C_FUNCTION.captures(lines[i])?;
    // A signature is a function only if a body opens within three lines.
    let has_body = lines[i..].iter().take(3).any(|line| line.contains('{'));
    has_body.then(|| (ChunkType::Function, Some(found["name"].to_owned())))
}

fn keyword_type(keyword: &str) -> ChunkType {
    match keyword {
        "class" | "enum" | "impl" => ChunkType::Class,
        "interface" | "trait" => ChunkType::Interface,
        "struct" => ChunkType::Struct,
        _ => ChunkType::Function,
    }
}

/// Last line of the braced body starting at or after `start`.
fn brace_body_end(lines: &[&str], start: usize) -> usize {
    let mut depth = 0_isize;
    let mut opened = false;
    for (j, line) in lines.iter().enumerate().skip(start) {
        let opens = line.matches('{').count();
        depth += opens.cast_signed() - line.matches('}').count().cast_signed();
        opened |= opens > 0;
        // Without a brace after a few lines this is a forward declaration.
        if (opened && depth <= 0) || (!opened && j - start > 4) {
            return j;
        }
    }
    lines.len() - 1
}

/// Top-level definitions only: a class covers its methods.
fn python_spans(lines: &[&str]) -> Vec<Span> {
    let mut spans: Vec<Span> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if spans.last().is_some_and(|previous| i <= previous.end) {
            continue;
        }
        let Some(found) = PYTHON_DECLARATION.captures(line) else { continue };
        let kind = if &found["kw"] == "class" { ChunkType::Class } else { ChunkType::Function };
        spans.push(Span {
            start: i,
            end: python_body_end(lines, i, found["indent"].chars().count()),
            kind,
            name: Some(found["name"].to_owned()),
        });
    }
    spans
}

fn python_body_end(lines: &[&str], start: usize, indent: usize) -> usize {
    let mut end = start;
    for (j, line) in lines.iter().enumerate().skip(start + 1) {
        if strip(line).is_empty() {
            continue;
        }
        if line.chars().take_while(|c| is_space(*c)).count() <= indent {
            return end;
        }
        end = j;
    }
    lines.len() - 1
}
