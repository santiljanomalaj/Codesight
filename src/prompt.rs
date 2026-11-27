//! Language detection and prompt construction.

use std::path::Path;

pub const LANGUAGES: &[&str] = &[
    "Auto-detect",
    "Rust",
    "Python",
    "JavaScript",
    "TypeScript",
    "Go",
    "Java",
    "Kotlin",
    "C",
    "C++",
    "C#",
    "Swift",
    "Ruby",
    "PHP",
    "Scala",
    "Haskell",
    "Elixir",
    "Lua",
    "Shell",
    "PowerShell",
    "SQL",
    "HTML",
    "CSS",
    "Dart",
    "R",
    "Zig",
    "Other",
];

/// Guess the language from a file extension. Returns `None` if unknown.
pub fn language_from_path(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "rs" => "Rust",
        "py" | "pyw" => "Python",
        "js" | "mjs" | "cjs" | "jsx" => "JavaScript",
        "ts" | "tsx" | "mts" | "cts" => "TypeScript",
        "go" => "Go",
        "java" => "Java",
        "kt" | "kts" => "Kotlin",
        "c" | "h" => "C",
        "cpp" | "cc" | "cxx" | "hpp" | "hh" | "hxx" => "C++",
        "cs" => "C#",
        "swift" => "Swift",
        "rb" => "Ruby",
        "php" => "PHP",
        "scala" | "sc" => "Scala",
        "hs" => "Haskell",
        "ex" | "exs" => "Elixir",
        "lua" => "Lua",
        "sh" | "bash" | "zsh" => "Shell",
        "ps1" | "psm1" => "PowerShell",
        "sql" => "SQL",
        "html" | "htm" => "HTML",
        "css" | "scss" | "sass" => "CSS",
        "dart" => "Dart",
        "r" => "R",
        "zig" => "Zig",
        _ => return None,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Detail {
    Overview,
    Walkthrough,
    Beginner,
}

impl Detail {
    pub const ALL: [Detail; 3] = [Detail::Overview, Detail::Walkthrough, Detail::Beginner];

    pub fn label(self) -> &'static str {
        match self {
            Detail::Overview => "Overview",
            Detail::Walkthrough => "Walkthrough",
            Detail::Beginner => "Beginner-friendly",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Detail::Overview => "Short summary of purpose, structure and key points",
            Detail::Walkthrough => "Section-by-section explanation for an experienced developer",
            Detail::Beginner => "Step-by-step, defining every concept along the way",
        }
    }

    /// Effort controls how much the model thinks before answering.
    pub fn effort(self) -> &'static str {
        match self {
            Detail::Overview => "low",
            Detail::Walkthrough | Detail::Beginner => "medium",
        }
    }

    /// Safety limit on output tokens for OpenAI-compatible providers, only
    /// to stop runaway answers. It counts the model's hidden reasoning too,
    /// and some free models reason at length even at low effort, so it sits
    /// far above the word targets below; those targets keep answers short.
    pub fn max_output_tokens(self) -> u32 {
        match self {
            Detail::Overview => 8_000,
            Detail::Walkthrough | Detail::Beginner => 16_000,
        }
    }

    fn instructions(self) -> &'static str {
        match self {
            Detail::Overview => concat!(
                "Give a concise overview: what the code does, how it is organized, and the ",
                "two or three things a reader most needs to know. Aim for a few short ",
                "paragraphs or a brief list, about 300 words; do not go line by line."
            ),
            Detail::Walkthrough => concat!(
                "Give a thorough walkthrough for an experienced developer. Use these sections:\n",
                "1. Summary: what the code does and where it fits, in a few sentences.\n",
                "2. Structure: the main types, functions and constants, and how they relate.\n",
                "3. Walkthrough: go through every function, method and important block in ",
                "order. For each, explain its purpose, inputs and outputs, how it works step ",
                "by step, and why it is written that way, quoting the relevant lines.\n",
                "4. Data and control flow: how a typical call or run moves through the code.\n",
                "5. Language features and idioms worth knowing that the code relies on.\n",
                "6. How to use it: a short example call or usage, if that makes sense.\n",
                "Be complete: do not skip functions or summarize them in one line when there ",
                "is more to say. Leave out only what is truly trivial."
            ),
            Detail::Beginner => concat!(
                "Explain the code thoroughly to someone new to programming or to this ",
                "language. Start with what the code does in plain words and a small everyday ",
                "analogy. Then go through it from top to bottom, one piece at a time, quoting ",
                "each piece before explaining it. Define every concept, keyword and piece of ",
                "syntax the first time it appears, and say why the code does each thing, not ",
                "only what it does. Cover every function. Finish with a short worked example ",
                "that traces what happens when the code runs, and a list of the new terms ",
                "with one-line definitions. Be complete rather than brief."
            ),
        }
    }
}

pub const SYSTEM_PROMPT: &str = "You are a patient senior engineer who explains source code. \
You are given one piece of code and asked to explain it.\n\n\
Be accurate: describe what the code actually does, not what its names suggest. If behavior \
depends on code that isn't shown, say so instead of guessing. Point out bugs, edge cases, or \
risky patterns you notice, briefly, in a section at the end titled \"Things to watch\"; omit \
that section if there is nothing worth flagging.\n\n\
Format the answer in Markdown with headings and fenced code blocks where useful. Start \
directly with the explanation: no introduction, no restating the question, and no closing \
summary. Do not repeat the whole input back.";

pub fn user_message(code: &str, language: &str, file_name: Option<&str>, detail: Detail) -> String {
    let lang_line = if language == "Auto-detect" || language == "Other" {
        "Language: not specified (identify it from the code).".to_owned()
    } else {
        format!("Language: {language}")
    };
    let file_line = file_name
        .map(|f| format!("\nFile: {f}"))
        .unwrap_or_default();
    format!(
        "{lang_line}{file_line}\n\n<code>\n{code}\n</code>\n\n{}",
        detail.instructions()
    )
}

pub const PROJECT_SYSTEM_PROMPT: &str = "You are a patient senior engineer who explains software projects. You are given a project's file listing and the contents of selected files, and asked to explain the project as a whole.

Be accurate: base everything on the files shown. Files marked truncated are partial, and some files appear only in the listing; say so when your explanation depends on code you could not see, instead of guessing. Refer to files by their paths. Point out notable risks, bugs or missing pieces briefly, in a final section titled \"Things to watch\"; omit it if there is nothing worth flagging.

Format the answer in Markdown with headings, short lists, and fenced code blocks for small excerpts. Start directly with the explanation: no introduction and no closing summary. Do \
not repeat whole files back.";

pub fn project_message(digest: &str, detail: Detail) -> String {
    let instructions = match detail {
        Detail::Overview => concat!(
            "Give a concise overview of this project: what it does, what it is built with, ",
            "how it is organized (the main folders and files and what each is for), how the ",
            "parts work together, and which files to read first. Keep it to a few short ",
            "sections, about 400 words."
        ),
        Detail::Walkthrough => concat!(
            "Explain this project thoroughly for an experienced developer joining it. Use ",
            "these sections:\n",
            "1. Purpose and tech stack: what it does, the languages, frameworks and main ",
            "libraries.\n",
            "2. Architecture: the main components and how they depend on each other.\n",
            "3. File by file: for every important file, what it is responsible for, its key ",
            "types and functions, and how it connects to the others.\n",
            "4. How it runs: trace the flow from the entry point through the main features ",
            "to the output, naming the functions involved.\n",
            "5. Design decisions and patterns, and why they were likely chosen.\n",
            "6. Building, running and configuring it, as far as the files show.\n",
            "Be complete: cover every important file rather than only the main ones."
        ),
        Detail::Beginner => concat!(
            "Explain this project thoroughly to someone new to programming or to this kind ",
            "of project. Start with what it does in plain language. Explain the tools and ",
            "technologies it uses and why projects use them. Then go through its folders and ",
            "important files one at a time, defining each concept the first time it appears ",
            "and quoting small pieces of code to illustrate. Trace step by step what happens ",
            "when the program runs. Finish with which files to read first and why, and a ",
            "list of the new terms with one-line definitions. Be complete rather than brief."
        ),
    };
    format!("{digest}\n{instructions}")
}
