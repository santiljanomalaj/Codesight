//! Events shared by every provider's streaming client.

/// Events sent from the worker thread to the UI.
#[derive(Debug)]
pub enum StreamEvent {
    /// The model serving the response (may be a fallback model).
    Model(String),
    /// The model is reasoning before it answers; carries any reasoning text
    /// the provider shares (often empty).
    Thinking(String),
    Text(String),
    /// A refusal fallback switched models mid-response (Claude only).
    FellBack {
        from: String,
        to: String,
    },
    Done(Outcome),
    Error(String),
}

#[derive(Debug)]
pub enum Outcome {
    /// `output_tokens` is `None` when the provider doesn't report usage.
    Complete {
        output_tokens: Option<u64>,
    },
    Refused {
        category: Option<String>,
    },
    Truncated,
    Cancelled,
    Other(String),
}
