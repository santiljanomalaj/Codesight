# Codesight

A desktop app that explains source code in plain language. Paste a snippet, open a file or open a whole project folder, choose how detailed you want the answer, and an AI model explains what the code does as it streams in.

It is written in Rust with [egui](https://github.com/emilk/egui) and runs on **Windows** and **Linux**, including WSL on Windows. It works with free AI providers, so you don't need a paid API key.

**[Download for Windows](https://github.com/santiljanomalaj/Codesight/releases/latest)** · Linux: [build from source](#option-b-build-from-source)

![Codesight explaining a Rust file](docs/screenshots/main.png)

## Features

- **Explain a file or a snippet.** Paste code, open a file, or drag one onto the window. The language is detected from the file extension, or you can pick it yourself (25+ languages).
- **Explain a whole project.** Open a folder and the app scans it and lists the files in a tree. It respects `.gitignore` and skips build output, dependencies, binaries and very large files. Lock files and likely secret files such as `.env` start unticked, so they aren't sent unless you choose them. A token estimate shows how much you're about to send.
- **Three levels of detail:**
  - **Overview:** a short summary of what the code does.
  - **Walkthrough:** a structured explanation for developers that covers every function, the data flow, the language features used, and how to use the code.
  - **Beginner-friendly:** a step-by-step explanation with everyday comparisons, a worked example and a glossary.
- **Streaming answers.** The explanation appears as it is written. While the model is reasoning, you see what it's thinking and a timer.
- **Readable output.** Markdown with headings, tables, lists and quotes, plus code blocks with syntax highlighting and a Copy button.
- **Code editor** with line numbers and syntax highlighting.
- **Customizable appearance:** light, dark or system mode; five color themes (Slate, Graphite, Midnight, Warm, High contrast); accent colors including a custom color; four text sizes; and a choice of code color schemes.
- **Several AI providers**, which you can switch in Settings.

## Screenshots

| Project mode | Appearance settings |
|---|---|
| ![Project mode with the file tree](docs/screenshots/project.png) | ![Appearance settings](docs/screenshots/settings.png) |

| Light mode |
|---|
| ![Light mode](docs/screenshots/light.png) |

## AI providers

| Provider | Cost | Key | Environment variable |
|---|---|---|---|
| **OpenRouter** (default) | Free models available | [openrouter.ai/settings/keys](https://openrouter.ai/settings/keys) | `OPENROUTER_API_KEY` |
| Groq | Free tier | [console.groq.com/keys](https://console.groq.com/keys) | `GROQ_API_KEY` |
| Google Gemini | Free tier (not available in every country) | [aistudio.google.com/apikey](https://aistudio.google.com/apikey) | `GEMINI_API_KEY` |
| Ollama | Free; runs on your own computer | No key needed | none |
| Claude (Anthropic) | Paid | [console.anthropic.com](https://console.anthropic.com/settings/keys) | `ANTHROPIC_API_KEY` |
| Custom | Any OpenAI-compatible server | Optional | `OPENAI_API_KEY` |

By default the app uses OpenRouter with the `openrouter/free` model, which automatically picks a free model. In **Settings → AI provider** you can pick a specific free model from a list loaded from OpenRouter.

You can enter your key in Settings (the app can remember it on your computer) or set the environment variable before you start the app. Never share your API key or commit it to Git.

## Getting started

### Option A: Download (Windows)

1. Download `codesight.exe` from the [latest release](https://github.com/santiljanomalaj/Codesight/releases/latest).
2. Run it. Nothing needs to be installed.

The app isn't code-signed yet, so the first time you open it Windows may show **"Windows protected your PC"**. Click **More info**, then **Run anyway**.

### Option B: Build from source

Install Rust from [rustup.rs](https://rustup.rs).

**Linux / WSL (Ubuntu)** also needs a few system packages:

```bash
sudo apt update
sudo apt install build-essential pkg-config libgtk-3-dev
```

Then build and run:

```bash
git clone https://github.com/santiljanomalaj/Codesight.git
cd Codesight
cargo run --release
```

The first build takes a few minutes; later builds are much faster.

### Add a key

1. Create a free key at [openrouter.ai/settings/keys](https://openrouter.ai/settings/keys).
2. In the app, open **Settings → AI provider** and paste the key.
3. Paste some code and press **Explain code**, or press **Ctrl+Enter**.

## Usage

| Action | How |
|---|---|
| Explain code | **Explain code** button or **Ctrl+Enter** |
| Open a file | **Open file…**, or drag and drop a file |
| Explain a project | **Project** tab → **Open folder…**, untick files you don't want sent → **Explain project** |
| Change the level of detail | **Overview / Walkthrough / Beginner-friendly** |
| Copy the answer | **Copy** button above the explanation |
| Change the look | **Settings → Appearance**, or the sun/moon button for light and dark |

**Tips**

- **Overview** is the fastest. **Walkthrough** and **Beginner-friendly** give longer, more complete answers, so they take longer.
- For large projects, untick files you don't need so the request stays small and fast.

## Notes on WSL and Linux

- **Software rendering:** WSL has no GPU access for the app, so the app switches to software rendering when it detects WSL (`LIBGL_ALWAYS_SOFTWARE=1`).
- **Custom title bar:** on Linux the app draws its own title bar and window controls. This avoids leftover window borders under WSLg/Wayland.
- **File dialogs** use GTK on Linux, so they also work in WSL without a desktop portal.
- **Drag and drop** isn't available under Wayland in WSL. Use the **Open file…** and **Open folder…** buttons instead.

## Project structure

```
src/
├── main.rs          Entry point, window setup, WSL and GTK fixes
├── app.rs           Main UI: editor, project mode, settings, streaming view
├── prompt.rs        System prompts, detail levels and language detection
├── provider.rs      AI provider list, defaults and API key lookup
├── claude.rs        Anthropic Messages API client (streaming)
├── openai.rs        OpenAI-compatible client (OpenRouter, Groq, Gemini, Ollama…)
├── stream.rs        Events shared by the streaming clients
├── project.rs       Folder scanning, file tree and the digest sent to the model
├── markdown.rs      Markdown renderer for explanations
├── highlight.rs     Syntax highlighting with syntect
├── theme.rs         Color themes, fonts and appearance settings
└── window_frame.rs  Custom title bar and resize edges on Linux
assets/fonts/        Inter and JetBrains Mono (SIL Open Font License)
```

## Built with

- [eframe / egui](https://github.com/emilk/egui): the user interface
- [syntect](https://github.com/trishume/syntect): syntax highlighting
- [pulldown-cmark](https://github.com/pulldown-cmark/pulldown-cmark): Markdown parsing
- [reqwest](https://github.com/seanmonstar/reqwest): HTTP and streaming
- [ignore](https://github.com/BurntSushi/ripgrep/tree/master/crates/ignore): folder scanning that respects `.gitignore`
- [rfd](https://github.com/PolyMeilleur/rfd): file and folder dialogs
- [egui-phosphor](https://github.com/amPerl/egui-phosphor): icons
- Fonts: [Inter](https://rsms.me/inter/) and [JetBrains Mono](https://www.jetbrains.com/lp/mono/)
