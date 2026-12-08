//! Open a whole folder: scan it, let the user pick files, and pack the
//! chosen files into one request that fits a size budget.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use eframe::egui::{self, Color32, RichText};
use egui_phosphor::regular as icon;

use crate::theme::Palette;

/// Most text the app sends for one project (~80k tokens). Free models
/// commonly accept 128k+ tokens, and this leaves room for the answer.
pub const BUDGET_CHARS: usize = 320_000;
/// Stop listing after this many files, so huge folders stay responsive.
const MAX_FILES: usize = 3_000;
/// Files above this size are listed but not ticked by default.
const LARGE_FILE_BYTES: u64 = 100_000;
/// Files above this size are skipped entirely (generated or data files).
const MAX_FILE_BYTES: u64 = 2_000_000;
/// When the budget runs short, later files contribute their first lines.
const PREVIEW_LINES: usize = 60;

/// Folders that never help explain a project, even without a .gitignore.
const SKIP_DIRS: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    "target",
    "node_modules",
    "dist",
    "build",
    "out",
    ".next",
    ".nuxt",
    ".venv",
    "venv",
    "__pycache__",
    ".mypy_cache",
    ".pytest_cache",
    ".tox",
    ".idea",
    ".vscode",
    ".gradle",
    "obj",
    "coverage",
    ".cache",
    ".dart_tool",
    "Pods",
    "vendor",
];

const BINARY_EXTS: &[&str] = &[
    "png",
    "jpg",
    "jpeg",
    "gif",
    "bmp",
    "ico",
    "icns",
    "webp",
    "svgz",
    "tif",
    "tiff",
    "psd",
    "pdf",
    "zip",
    "gz",
    "tgz",
    "bz2",
    "xz",
    "7z",
    "rar",
    "jar",
    "war",
    "exe",
    "dll",
    "so",
    "dylib",
    "a",
    "lib",
    "o",
    "obj",
    "class",
    "pyc",
    "pyo",
    "wasm",
    "ttf",
    "otf",
    "woff",
    "woff2",
    "eot",
    "mp3",
    "mp4",
    "wav",
    "ogg",
    "flac",
    "mov",
    "avi",
    "mkv",
    "webm",
    "db",
    "sqlite",
    "sqlite3",
    "bin",
    "dat",
    "pak",
    "iso",
    "dmg",
    "pdb",
    "ipynb_checkpoints",
];

const LOCK_FILES: &[&str] = &[
    "Cargo.lock",
    "package-lock.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "poetry.lock",
    "Pipfile.lock",
    "composer.lock",
    "Gemfile.lock",
    "go.sum",
    "bun.lockb",
    "flake.lock",
];

/// Why a file starts unticked.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Flag {
    None,
    /// Might hold passwords or keys: never sent unless ticked by hand.
    Secret,
    /// Dependency lock file: long and rarely useful for an explanation.
    Lock,
    Large,
}

pub struct ProjectFile {
    /// Path relative to the project root, with `/` separators.
    pub rel: String,
    pub size: u64,
    pub included: bool,
    pub flag: Flag,
}

#[derive(Default)]
struct Node {
    dirs: BTreeMap<String, Node>,
    files: Vec<usize>,
}

pub struct Project {
    pub root: PathBuf,
    pub name: String,
    pub files: Vec<ProjectFile>,
    /// Files left out by the scan (binary, too large or unreadable).
    pub skipped: usize,
    /// The scan stopped at `MAX_FILES`.
    pub hit_limit: bool,
    tree: Node,
}

/// Scan `root`, honoring .gitignore files and skipping build output,
/// dependencies and binaries. Blocking: call from a background thread.
pub fn scan(root: &Path) -> Result<Project, String> {
    if !root.is_dir() {
        return Err(format!("{} is not a folder.", root.display()));
    }
    let walker = ignore::WalkBuilder::new(root)
        .hidden(false) // keep dotfiles such as .env, so they can be flagged
        .git_ignore(true)
        .require_git(false) // apply .gitignore even outside a git repository
        .filter_entry(|e| {
            let is_dir = e.file_type().is_some_and(|t| t.is_dir());
            !(is_dir
                && e.depth() > 0
                && SKIP_DIRS.contains(&e.file_name().to_string_lossy().as_ref()))
        })
        .build();

    let mut files = Vec::new();
    let mut skipped = 0;
    let mut hit_limit = false;
    for entry in walker.flatten() {
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        if files.len() >= MAX_FILES {
            hit_limit = true;
            break;
        }
        let path = entry.path();
        let Ok(rel) = path.strip_prefix(root) else {
            continue;
        };
        let rel = rel.to_string_lossy().replace('\\', "/");
        let name = entry.file_name().to_string_lossy().to_string();
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let size = entry.metadata().map(|m| m.len()).unwrap_or(0);

        if BINARY_EXTS.contains(&ext.as_str()) || size > MAX_FILE_BYTES || looks_binary(path) {
            skipped += 1;
            continue;
        }
        let flag = if is_secret(&name, &ext) {
            Flag::Secret
        } else if LOCK_FILES.contains(&name.as_str()) {
            Flag::Lock
        } else if size > LARGE_FILE_BYTES {
            Flag::Large
        } else {
            Flag::None
        };
        files.push(ProjectFile {
            rel,
            size,
            included: flag == Flag::None,
            flag,
        });
    }
    files.sort_by(|a, b| a.rel.cmp(&b.rel));

    let mut tree = Node::default();
    for (i, f) in files.iter().enumerate() {
        let mut node = &mut tree;
        let mut parts: Vec<&str> = f.rel.split('/').collect();
        parts.pop();
        for part in parts {
            node = node.dirs.entry(part.to_owned()).or_default();
        }
        node.files.push(i);
    }

    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| root.display().to_string());
    Ok(Project {
        root: root.to_owned(),
        name,
        files,
        skipped,
        hit_limit,
        tree,
    })
}

fn looks_binary(path: &Path) -> bool {
    let mut buf = [0u8; 4096];
    let Ok(mut f) = std::fs::File::open(path) else {
        return true;
    };
    let n = f.read(&mut buf).unwrap_or(0);
    buf[..n].contains(&0)
}

fn is_secret(name: &str, ext: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == ".env"
        || (lower.starts_with(".env.")
            && !lower.ends_with(".example")
            && !lower.ends_with(".sample"))
        || matches!(ext, "pem" | "key" | "p12" | "pfx" | "keystore" | "jks")
        || lower.starts_with("id_rsa")
        || lower.starts_with("id_ed25519")
        || lower.contains("secret")
        || lower.contains("credential")
        || lower == ".npmrc"
        || lower == ".pypirc"
        || lower == ".netrc"
}

impl Project {
    pub fn included_count(&self) -> usize {
        self.files.iter().filter(|f| f.included).count()
    }

    /// Rough size of the request in tokens (about 4 characters each).
    pub fn estimated_tokens(&self) -> usize {
        let content: u64 = self
            .files
            .iter()
            .filter(|f| f.included)
            .map(|f| f.size)
            .sum();
        let listing: usize = self.files.iter().map(|f| f.rel.len() + 12).sum();
        (content as usize).min(BUDGET_CHARS + 1) / 4 + listing / 4
    }

    pub fn over_budget(&self) -> bool {
        let content: u64 = self
            .files
            .iter()
            .filter(|f| f.included)
            .map(|f| f.size)
            .sum();
        content as usize > BUDGET_CHARS
    }

    pub fn has_secret_included(&self) -> bool {
        self.files
            .iter()
            .any(|f| f.included && f.flag == Flag::Secret)
    }

    /// Pack the listing and the chosen files into one prompt, most important
    /// files first, staying within the budget.
    pub fn build_digest(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "Project folder: {}\nAll files ({} listed; files marked * are included below):\n",
            self.name,
            self.files.len()
        ));
        for f in &self.files {
            let mark = if f.included { "*" } else { " " };
            out.push_str(&format!("{mark} {} ({})\n", f.rel, format_size(f.size)));
        }
        if self.skipped > 0 {
            out.push_str(&format!(
                "({} binary or very large files not listed.)\n",
                self.skipped
            ));
        }
        out.push('\n');

        let mut chosen: Vec<&ProjectFile> = self.files.iter().filter(|f| f.included).collect();
        chosen.sort_by_key(|f| (std::cmp::Reverse(importance(&f.rel)), depth(&f.rel), f.size));

        let mut budget = BUDGET_CHARS.saturating_sub(out.len());
        let mut left_out = Vec::new();
        for f in chosen {
            let Ok(bytes) = std::fs::read(self.root.join(&f.rel)) else {
                continue;
            };
            let text = String::from_utf8_lossy(&bytes);
            let overhead = f.rel.len() + 40;
            if text.len() + overhead <= budget {
                out.push_str(&format!(
                    "<file path=\"{}\">\n{}\n</file>\n\n",
                    f.rel,
                    text.trim_end()
                ));
                budget -= text.len() + overhead;
            } else if budget > 3_000 {
                let preview: String = text
                    .lines()
                    .take(PREVIEW_LINES)
                    .collect::<Vec<_>>()
                    .join("\n");
                let preview: String = preview.chars().take(budget - overhead - 200).collect();
                out.push_str(&format!(
                    "<file path=\"{}\" truncated=\"true\">\n{}\n[… rest of file not included]\n</file>\n\n",
                    f.rel, preview
                ));
                budget = budget.saturating_sub(preview.len() + overhead + 40);
            } else {
                left_out.push(f.rel.as_str());
            }
        }
        if !left_out.is_empty() {
            out.push_str(&format!(
                "These selected files did not fit and are not included: {}\n",
                left_out.join(", ")
            ));
        }
        out
    }

    /// Draw the file tree. Returns a file the user clicked to open on its own.
    pub fn tree_ui(&mut self, ui: &mut egui::Ui, p: &Palette) -> Option<String> {
        let mut clicked = None;
        let tree = std::mem::take(&mut self.tree);
        self.node_ui(ui, p, &tree, "", 0, &mut clicked);
        self.tree = tree;
        clicked
    }

    fn node_ui(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        node: &Node,
        path: &str,
        depth: usize,
        clicked: &mut Option<String>,
    ) {
        for (name, child) in &node.dirs {
            let child_path = if path.is_empty() {
                name.clone()
            } else {
                format!("{path}/{name}")
            };
            let mut ids = Vec::new();
            collect(child, &mut ids);
            let total = ids.len();
            let on = ids.iter().filter(|&&i| self.files[i].included).count();
            let id = ui.make_persistent_id(("dir", &child_path));
            egui::collapsing_header::CollapsingState::load_with_default_open(
                ui.ctx(),
                id,
                depth < 1,
            )
            .show_header(ui, |ui| {
                let mut all = on == total && total > 0;
                let response = ui.add(
                    egui::Checkbox::without_text(&mut all).indeterminate(on > 0 && on < total),
                );
                if response.clicked() {
                    for &i in &ids {
                        // Ticking a folder never ticks possible secrets.
                        self.files[i].included = all && self.files[i].flag != Flag::Secret;
                    }
                }
                ui.label(RichText::new(format!("{}  {name}", icon::FOLDER)).color(p.text));
                ui.label(
                    RichText::new(format!("{on}/{total}"))
                        .small()
                        .color(p.text_weak),
                );
            })
            .body(|ui| self.node_ui(ui, p, child, &child_path, depth + 1, clicked));
        }
        for &i in &node.files {
            let f = &mut self.files[i];
            let name = f.rel.rsplit('/').next().unwrap_or(&f.rel).to_owned();
            ui.horizontal(|ui| {
                ui.add_space(if depth == 0 { 0.0 } else { 4.0 });
                ui.checkbox(&mut f.included, "");
                let color = if f.included { p.text } else { p.text_weak };
                if ui
                    .add(
                        egui::Label::new(
                            RichText::new(format!("{}  {name}", icon::FILE_TEXT)).color(color),
                        )
                        .sense(egui::Sense::click()),
                    )
                    .on_hover_text("Open this file in the Code view")
                    .clicked()
                {
                    *clicked = Some(f.rel.clone());
                }
                match f.flag {
                    Flag::Secret => {
                        ui.label(RichText::new(icon::WARNING).color(p.warning))
                            .on_hover_text(
                            "May contain passwords or keys, so it isn't sent unless you tick it.",
                        );
                    }
                    Flag::Lock => {
                        ui.label(RichText::new(icon::LOCK).color(p.text_weak))
                            .on_hover_text(
                                "Dependency lock file: long and rarely useful, so unticked.",
                            );
                    }
                    Flag::Large => {
                        ui.label(RichText::new(icon::SCALES).color(p.text_weak))
                            .on_hover_text("Large file, so unticked by default.");
                    }
                    Flag::None => {}
                }
                ui.label(RichText::new(format_size(f.size)).small().color(muted(p)));
            });
        }
    }
}

fn collect(node: &Node, out: &mut Vec<usize>) {
    out.extend_from_slice(&node.files);
    for child in node.dirs.values() {
        collect(child, out);
    }
}

fn muted(p: &Palette) -> Color32 {
    p.text_weak.gamma_multiply(0.7)
}

fn depth(rel: &str) -> usize {
    rel.matches('/').count()
}

/// Files that explain a project best go first when the budget is tight.
fn importance(rel: &str) -> u8 {
    let name = rel.rsplit('/').next().unwrap_or(rel).to_ascii_lowercase();
    let stem = name.split('.').next().unwrap_or(&name);
    if stem == "readme" {
        return 5;
    }
    if matches!(
        name.as_str(),
        "cargo.toml"
            | "package.json"
            | "pyproject.toml"
            | "setup.py"
            | "requirements.txt"
            | "go.mod"
            | "pom.xml"
            | "build.gradle"
            | "build.gradle.kts"
            | "cmakelists.txt"
            | "makefile"
            | "dockerfile"
            | "docker-compose.yml"
            | "compose.yaml"
            | "gemfile"
            | "composer.json"
            | "pubspec.yaml"
            | "mix.exs"
            | "tsconfig.json"
    ) {
        return 4;
    }
    if matches!(
        stem,
        "main" | "lib" | "index" | "app" | "server" | "__main__" | "program" | "mod" | "cli"
    ) {
        return 3;
    }
    let boilerplate = [
        "license",
        "licence",
        "copying",
        "ofl",
        "notice",
        "changelog",
    ];
    if boilerplate.iter().any(|b| name.contains(b)) || is_test(rel) || rel.starts_with("docs/") {
        return 0;
    }
    1
}

/// Test files and folders, matched by whole names so files such as
/// `latest.rs` or `inspector.rs` are not mistaken for tests.
fn is_test(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    let mut parts: Vec<&str> = lower.split('/').collect();
    let file = parts.pop().unwrap_or_default();
    let test_dir = |d: &&str| {
        matches!(
            *d,
            "test" | "tests" | "__tests__" | "spec" | "specs" | "testdata" | "fixtures"
        )
    };
    if parts.iter().any(test_dir) {
        return true;
    }
    let stem = file.split('.').next().unwrap_or(file);
    stem == "test"
        || stem == "tests"
        || stem.starts_with("test_")
        || stem.ends_with("_test")
        || stem.ends_with("_tests")
        || stem.ends_with("_spec")
        || file.contains(".test.")
        || file.contains(".spec.")
}

pub fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_files_are_recognized() {
        for rel in [
            "tests/api.rs",
            "src/__tests__/App.tsx",
            "spec/models/user_spec.rb",
            "pkg/server_test.go",
            "test_utils.py",
            "src/button.test.ts",
            "src/button.spec.js",
        ] {
            assert!(is_test(rel), "{rel} should count as a test");
        }
    }

    #[test]
    fn names_containing_test_or_spec_are_not_tests() {
        for rel in ["src/latest.rs", "src/inspector.rs", "lib/special.py", "contest/main.c"] {
            assert!(!is_test(rel), "{rel} should not count as a test");
            assert!(importance(rel) > 0, "{rel} should not be ranked last");
        }
    }
}
