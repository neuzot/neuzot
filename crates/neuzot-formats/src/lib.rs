//! A local, non-executing analysis of one UTF-8 document or fenced body.
mod grammar;
mod pretty;
mod registry;
mod structure;
pub use pretty::can_format;
pub use registry::{Format, detect_paste};

use std::ops::Range;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub offset: usize,
    pub message: String,
}
impl Diagnostic {
    pub fn new(offset: usize, message: impl Into<String>) -> Self {
        Self {
            offset,
            message: message.into(),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Keyword,
    String,
    Number,
    Comment,
    Type,
    Property,
    Function,
    Constant,
    Operator,
    Tag,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub bytes: Range<usize>,
    pub kind: TokenKind,
}
#[derive(Debug, Default)]
pub struct Syntax {
    pub tokens: Vec<Token>,
    pub folds: Vec<Range<usize>>,
    pub diagnostic: Option<Diagnostic>,
}
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Preview {
    #[default]
    Source,
    Outline(Vec<Row>),
    Grid(Vec<Record>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub offset: usize,
    pub cells: Vec<String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    Branch,
    Field,
    Heading,
    Text,
    Code,
    Quote,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub offset: usize,
    pub depth: usize,
    pub label: String,
    pub value: String,
    pub kind: RowKind,
}

/// An analysis can fail without affecting the source or the ability to save.
#[derive(Debug, Default)]
pub struct Analysis {
    pub syntax: Syntax,
    pub preview: Preview,
}

pub const MAX_BYTES: usize = 256 * 1024;

fn check_size(text: &str) -> Result<(), Diagnostic> {
    if text.len() > MAX_BYTES || text.lines().nth(12_000).is_some() {
        return Err(Diagnostic::new(0, "Analysis limit exceeded"));
    }
    Ok(())
}

pub fn highlight(format: Format, text: &str) -> Vec<Token> {
    if !format.is_code() || check_size(text).is_err() {
        return Vec::new();
    }
    grammar::syntax(format, text).tokens
}

impl Analysis {
    pub fn failed(error: Diagnostic) -> Self {
        Self {
            syntax: Syntax {
                diagnostic: Some(error),
                ..Default::default()
            },
            preview: Preview::Source,
        }
    }
}

/// Generated labels are independent of source keys and values. A header
/// named "Body", for example, is always kept exactly as supplied.
#[derive(Clone, Copy, Debug)]
pub struct Labels {
    pub line: &'static str,
    pub document: &'static str,
    pub request: &'static str,
    pub status: &'static str,
    pub headers: &'static str,
    pub body: &'static str,
    pub notification: &'static str,
    pub response: &'static str,
    pub error_response: &'static str,
    pub batch: &'static str,
}

impl Labels {
    pub const ENGLISH: Self = Self {
        line: "Line",
        document: "Document",
        request: "Request",
        status: "Status",
        headers: "Headers",
        body: "Body",
        notification: "Notification",
        response: "Response",
        error_response: "Error response",
        batch: "Batch",
    };
}

pub fn analyze(format: Format, text: &str) -> Analysis {
    analyze_with_labels(format, text, Labels::ENGLISH)
}

pub fn analyze_with_labels(format: Format, text: &str, labels: Labels) -> Analysis {
    if let Err(error) = check_size(text) {
        return Analysis::failed(error);
    }
    let mut syntax = grammar::syntax(format, text);
    // The interchange parser is authoritative for data. The highlighter's
    // grammar can accept extensions (comments in JSON) or reject valid input.
    if format.structured() && !matches!(format, Format::GraphQl | Format::Html) {
        syntax.diagnostic = None;
    }
    let preview = match structure::preview_with_labels(format, text, labels) {
        Ok(preview) if syntax.diagnostic.is_none() => preview,
        Ok(_) => Preview::Source,
        Err(error) => {
            syntax.diagnostic = Some(error);
            Preview::Source
        }
    };
    if let Some(e) = &mut syntax.diagnostic {
        e.offset = text.floor_char_boundary(e.offset.min(text.len()));
    }
    Analysis { syntax, preview }
}

pub fn validate(format: Format, text: &str) -> Result<(), Diagnostic> {
    match analyze(format, text).syntax.diagnostic {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

pub fn format_text(format: Format, text: &str) -> Result<String, Diagnostic> {
    validate(format, text)?;
    let result = pretty::format_text(format, text)?;
    validate(format, &result)?;
    Ok(result)
}
