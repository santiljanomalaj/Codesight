//! Syntax highlighting with syntect, cached per frame by egui.

use std::sync::OnceLock;

use eframe::egui::{self, text::LayoutJob, Color32, FontId, TextFormat};

use crate::theme;
use syntect::easy::HighlightLines;
use syntect::highlighting::{FontStyle, ThemeSet};
use syntect::parsing::{SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;

/// Above this size the editor shows plain text: re-highlighting a huge file
/// on every keystroke would make typing lag.
pub const MAX_HIGHLIGHT_BYTES: usize = 150_000;

struct Assets {
    syntaxes: SyntaxSet,
    themes: ThemeSet,
}

fn assets() -> &'static Assets {
    static ASSETS: OnceLock<Assets> = OnceLock::new();
    ASSETS.get_or_init(|| Assets {
        syntaxes: SyntaxSet::load_defaults_newlines(),
        themes: ThemeSet::load_defaults(),
    })
}

/// Find a grammar for a language name, code-fence tag or file extension.
/// Languages without a bundled grammar borrow a close relative.
fn find_syntax(token: &str) -> Option<&'static SyntaxReference> {
    let ss = &assets().syntaxes;
    let token = token.trim().to_ascii_lowercase();
    if token.is_empty() {
        return None;
    }
    let alias = match token.as_str() {
        "typescript" | "ts" | "tsx" | "mts" | "cts" | "jsx" | "javascript" | "mjs" | "cjs" => "js",
        "kotlin" | "kt" | "kts" | "dart" | "swift" => "java",
        "c++" | "cxx" | "hpp" | "hh" => "cpp",
        "c#" | "csharp" => "cs",
        "shell" | "bash" | "zsh" | "console" | "powershell" | "ps1" => "sh",
        "python3" | "py3" => "py",
        "golang" => "go",
        "elixir" | "ex" | "exs" => "rb",
        "zig" => "rs",
        "toml" | "ini" | "cfg" => "ini",
        other => other,
    };
    ss.find_syntax_by_token(alias)
        .or_else(|| ss.find_syntax_by_extension(alias))
}

/// Syntax for the editor: the file's extension first, then the chosen language,
/// then a shebang line such as `#!/usr/bin/env python`.
pub fn editor_token(file_ext: Option<&str>, language: &str, code: &str) -> String {
    if let Some(ext) = file_ext.filter(|e| find_syntax(e).is_some()) {
        return ext.to_owned();
    }
    if find_syntax(language).is_some() {
        return language.to_owned();
    }
    let first_line = code.lines().next().unwrap_or_default();
    assets()
        .syntaxes
        .find_syntax_by_first_line(first_line)
        .map(|s| s.name.clone())
        .unwrap_or_default()
}

/// Highlighted layout for `code`, memoized so it can be called every frame.
pub fn highlight(ctx: &egui::Context, code: &str, token: &str, font: &FontId) -> LayoutJob {
    type Cache = egui::cache::FrameCache<LayoutJob, Highlighter>;
    let dark = ctx.style().visuals.dark_mode;
    let scheme = theme::current(ctx).code_theme(dark);
    ctx.memory_mut(|mem| {
        mem.caches
            .cache::<Cache>()
            .get((code, token, dark, scheme, font))
    })
}

#[derive(Default)]
struct Highlighter;

type Key<'a> = (&'a str, &'a str, bool, &'static str, &'a FontId);

impl egui::cache::ComputerMut<Key<'_>, LayoutJob> for Highlighter {
    fn compute(&mut self, (code, token, dark, scheme, font): Key<'_>) -> LayoutJob {
        let plain = if dark {
            Color32::from_rgb(0xC0, 0xC5, 0xCE)
        } else {
            Color32::from_rgb(0x24, 0x29, 0x2E)
        };
        if code.len() <= MAX_HIGHLIGHT_BYTES {
            if let Some(job) = layout(code, token, scheme, font) {
                return job;
            }
        }
        LayoutJob::simple(code.to_owned(), font.clone(), plain, f32::INFINITY)
    }
}

fn layout(code: &str, token: &str, scheme: &str, font: &FontId) -> Option<LayoutJob> {
    let syntax = find_syntax(token)?;
    let a = assets();
    let theme = a.themes.themes.get(scheme)?;
    let mut h = HighlightLines::new(syntax, theme);

    let mut job = LayoutJob {
        text: code.to_owned(),
        ..Default::default()
    };
    job.wrap.max_width = f32::INFINITY;
    let base = code.as_ptr() as usize;
    for line in LinesWithEndings::from(code) {
        for (style, piece) in h.highlight_line(line, &a.syntaxes).ok()? {
            let start = piece.as_ptr() as usize - base;
            let fg = style.foreground;
            job.sections.push(egui::text::LayoutSection {
                leading_space: 0.0,
                byte_range: start..start + piece.len(),
                format: TextFormat {
                    font_id: font.clone(),
                    color: Color32::from_rgb(fg.r, fg.g, fg.b),
                    italics: style.font_style.contains(FontStyle::ITALIC),
                    ..Default::default()
                },
            });
        }
    }
    Some(job)
}
