//! The AI services the app can talk to, and how to reach each one.

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ProviderKind {
    Claude,
    Gemini,
    Groq,
    OpenRouter,
    Ollama,
    Custom,
}

impl ProviderKind {
    pub const ALL: [ProviderKind; 6] = [
        ProviderKind::Claude,
        ProviderKind::Gemini,
        ProviderKind::Groq,
        ProviderKind::OpenRouter,
        ProviderKind::Ollama,
        ProviderKind::Custom,
    ];

    pub fn id(self) -> &'static str {
        match self {
            ProviderKind::Claude => "claude",
            ProviderKind::Gemini => "gemini",
            ProviderKind::Groq => "groq",
            ProviderKind::OpenRouter => "openrouter",
            ProviderKind::Ollama => "ollama",
            ProviderKind::Custom => "custom",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.id() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            ProviderKind::Claude => "Claude (Anthropic, paid)",
            ProviderKind::Gemini => "Google Gemini (free tier)",
            ProviderKind::Groq => "Groq (free tier)",
            ProviderKind::OpenRouter => "OpenRouter (free models)",
            ProviderKind::Ollama => "Ollama (local, free)",
            ProviderKind::Custom => "Custom OpenAI-compatible",
        }
    }

    /// Base URL for OpenAI-compatible providers; `/chat/completions` is appended.
    pub fn default_base_url(self) -> &'static str {
        match self {
            ProviderKind::Claude => "https://api.anthropic.com",
            ProviderKind::Gemini => "https://generativelanguage.googleapis.com/v1beta/openai",
            ProviderKind::Groq => "https://api.groq.com/openai/v1",
            ProviderKind::OpenRouter => "https://openrouter.ai/api/v1",
            ProviderKind::Ollama => "http://localhost:11434/v1",
            ProviderKind::Custom => "",
        }
    }

    pub fn default_model(self) -> &'static str {
        match self {
            ProviderKind::Claude => "claude-opus-5-5",
            ProviderKind::Gemini => "gemini-flash-latest",
            ProviderKind::Groq => "llama-3.3-70b-versatile",
            ProviderKind::OpenRouter => "openrouter/free",
            ProviderKind::Ollama => "qwen2.5-coder:7b",
            ProviderKind::Custom => "",
        }
    }

    /// Environment variable checked for this provider's key.
    pub fn env_var(self) -> Option<&'static str> {
        match self {
            ProviderKind::Claude => Some("ANTHROPIC_API_KEY"),
            ProviderKind::Gemini => Some("GEMINI_API_KEY"),
            ProviderKind::Groq => Some("GROQ_API_KEY"),
            ProviderKind::OpenRouter => Some("OPENROUTER_API_KEY"),
            ProviderKind::Ollama => None,
            ProviderKind::Custom => Some("OPENAI_API_KEY"),
        }
    }

    pub fn needs_key(self) -> bool {
        !matches!(self, ProviderKind::Ollama | ProviderKind::Custom)
    }

    pub fn base_url_editable(self) -> bool {
        matches!(self, ProviderKind::Ollama | ProviderKind::Custom)
    }

    /// Where to get a key (or the software), with a short hint.
    pub fn signup(self) -> (&'static str, &'static str) {
        match self {
            ProviderKind::Claude => (
                "Paid. Create a key at",
                "https://console.anthropic.com/settings/keys",
            ),
            ProviderKind::Gemini => (
                "Free key (no card needed) at",
                "https://aistudio.google.com/apikey",
            ),
            ProviderKind::Groq => ("Free key at", "https://console.groq.com/keys"),
            ProviderKind::OpenRouter => (
                "Free key at openrouter.ai; models ending in \":free\" cost nothing:",
                "https://openrouter.ai/settings/keys",
            ),
            ProviderKind::Ollama => (
                "No key needed. Install Ollama, then run `ollama pull <model>`:",
                "https://ollama.com/download",
            ),
            ProviderKind::Custom => (
                "Any service with an OpenAI-compatible /chat/completions endpoint.",
                "",
            ),
        }
    }
}

/// Resolve the key: one typed into the app wins, then the provider's
/// environment variable. `Ok(None)` means "send no key" (e.g. Ollama).
pub fn resolve_key(kind: ProviderKind, ui_key: &str) -> Result<Option<String>, String> {
    let ui_key = ui_key.trim();
    if !ui_key.is_empty() {
        return Ok(Some(ui_key.to_owned()));
    }
    if let Some(var) = kind.env_var() {
        if let Ok(key) = std::env::var(var) {
            if !key.trim().is_empty() {
                return Ok(Some(key.trim().to_owned()));
            }
        }
    }
    if kind.needs_key() {
        let var = kind.env_var().unwrap_or("an environment variable");
        Err(format!(
            "No API key for {}. Paste one in Settings or set {var}.",
            kind.label()
        ))
    } else {
        Ok(None)
    }
}
