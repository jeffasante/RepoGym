use git2::{Repository, DiffOptions};
use serde::{Deserialize, Serialize};
use anyhow::Result;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Task {
    pub id: Option<i64>,
    pub repo: String,
    pub base_commit: String,
    pub fix_commit: String,
    pub files_modified: Vec<String>,
    pub task_type: TaskType,
    pub description: String,
    pub test_command: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub enum TaskType {
    BugFix,
    Feature,
    Refactor,
}

const BUGFIX_KEYWORDS: &[&str] = &[
    "fix", "bug", "patch", "issue", "error",
    "crash", "resolve", "correct", "regression",
];

const NOISE_KEYWORDS: &[&str] = &[
    "revert", "merge", "bump", "version", "changelog",
    "readme", "docs", "typo", "comment", "whitespace",
    "format", "lint", "style", "refactor",
];

pub fn is_bugfix_commit(message: &str) -> bool {
    let msg = message.to_lowercase();
    let has_fix = BUGFIX_KEYWORDS.iter().any(|kw| msg.contains(kw));
    let is_noise = NOISE_KEYWORDS.iter().any(|kw| msg.contains(kw));
    has_fix && !is_noise
}
 
 pub fn is_useful_task(task: &Task) -> bool {
    let has_source_file = task.files_modified.iter().any(|f| {
        !f.starts_with("test") &&
        !f.starts_with("tests") &&
        !f.contains("_test.") &&
        !f.ends_with(".md") &&
        !f.ends_with(".rst") &&
        !f.ends_with(".txt")
    });
    has_source_file
}

pub fn extract_tasks(repo_path: &str, repo_name: &str) -> Result<Vec<Task>> {
    let repo = Repository::open(repo_path)?;
    let mut revwalk = repo.revwalk()?;
    revwalk.push_head()?;

    let mut tasks = Vec::new();
    let commits: Vec<_> = revwalk
        .filter_map(|id| id.ok())
        .filter_map(|id| repo.find_commit(id).ok())
        .collect();

    for window in commits.windows(2) {
        let fix_commit = &window[0];
        let base_commit = &window[1];

        let msg = fix_commit.summary().unwrap_or("");
        if !is_bugfix_commit(msg) {
            continue;
        }

        // get changed files
        let base_tree = base_commit.tree()?;
        let fix_tree = fix_commit.tree()?;
        let diff = repo.diff_tree_to_tree(
            Some(&base_tree),
            Some(&fix_tree),
            Some(&mut DiffOptions::new()),
        )?;

        let files: Vec<String> = diff
            .deltas()
            .filter_map(|d| d.new_file().path())
            .filter_map(|p| p.to_str())
            .map(String::from)
            .collect();

        if files.is_empty() {
            continue;
        }

        tasks.push(Task {
            id: None,
            repo: repo_name.to_string(),
            base_commit: base_commit.id().to_string(),
            fix_commit: fix_commit.id().to_string(),
            files_modified: files,
            task_type: TaskType::BugFix,
            description: msg.to_string(),
            test_command: "pytest tests/".to_string(),
        });
    }

    tasks.retain(is_useful_task);
    Ok(tasks)
}
