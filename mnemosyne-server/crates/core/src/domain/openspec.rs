//! Detection and parsing of OpenSpec changes in a repository.

use std::collections::{BTreeSet, HashMap};

use indexmap::IndexMap;

use super::enums::OpenSpecStatus;
use super::text::{basename, sha256_hex, static_regex};

const CHANGE_ROOTS: [&str; 2] = ["openspec/changes/", "changes/"];

static_regex!(DATE_PREFIX, r"^\d{4}-\d{2}-\d{2}-");

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedChange {
    pub change_id: String,
    pub path: String,
    pub status: OpenSpecStatus,
    pub proposal: Option<String>,
    pub design: Option<String>,
    pub tasks: Option<String>,
    pub affected_specs: Vec<String>,
}

impl ParsedChange {
    pub fn content_hash(&self) -> String {
        let part = |text: &Option<String>| text.clone().unwrap_or_default();
        let parts = [part(&self.proposal), part(&self.design), part(&self.tasks)];
        sha256_hex(parts.join("\0").as_bytes())
    }
}

/// Change folders and their ids, in the order they first appear.
pub fn find_change_folders<'a>(
    paths: impl IntoIterator<Item = &'a str>,
) -> IndexMap<String, String> {
    paths.into_iter().filter_map(change_folder).collect()
}

fn change_folder(path: &str) -> Option<(String, String)> {
    let (root, remainder) =
        CHANGE_ROOTS.iter().find_map(|root| Some((root, path.strip_prefix(root)?)))?;
    let mut segments = remainder.split('/');
    let first = segments.next()?;
    let second = segments.next();
    if first == "archive" {
        let id = second?;
        return Some((format!("{root}archive/{id}"), id.to_owned()));
    }
    (second.is_some() && !first.is_empty()).then(|| (format!("{root}{first}"), first.to_owned()))
}

/// The files of a change that are captured.
pub fn interesting_files(folder: &str) -> [String; 3] {
    ["proposal.md", "design.md", "tasks.md"].map(|name| format!("{folder}/{name}"))
}

/// Assemble a change from the repository listing and its fetched files.
pub fn parse_change<'a>(
    folder: &str,
    change_id: &str,
    paths: impl IntoIterator<Item = &'a str>,
    contents: &HashMap<String, String>,
) -> ParsedChange {
    let [proposal, design, tasks] =
        interesting_files(folder).map(|path| contents.get(&path).cloned());
    ParsedChange {
        change_id: DATE_PREFIX.replace(change_id, "").into_owned(),
        path: folder.to_owned(),
        status: infer_status(folder),
        proposal,
        design,
        tasks,
        affected_specs: affected_specs(paths, folder),
    }
}

fn infer_status(folder: &str) -> OpenSpecStatus {
    let archived =
        format!("/{folder}/").contains("/archive/") || DATE_PREFIX.is_match(basename(folder));
    if archived { OpenSpecStatus::Archived } else { OpenSpecStatus::Active }
}

fn affected_specs<'a>(paths: impl IntoIterator<Item = &'a str>, folder: &str) -> Vec<String> {
    let prefix = format!("{folder}/specs/");
    let specs: BTreeSet<&str> = paths
        .into_iter()
        .filter_map(|path| Some(path.strip_prefix(&prefix)?.split_once('/')?.0))
        .collect();
    specs.into_iter().map(str::to_owned).collect()
}
