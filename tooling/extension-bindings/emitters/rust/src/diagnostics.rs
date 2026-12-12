//! Diagnostics: the errors the emitter reports, with the shared code, category,
//! coordinate, and JSON Pointer of the other binding emitters.

use std::fmt;

/// One emitter failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub category: String,
    pub code: String,
    pub coordinate: String,
    pub message: String,
    pub json_pointer: String,
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.json_pointer.is_empty() {
            write!(
                formatter,
                "{} {}: {}",
                self.code, self.coordinate, self.message
            )
        } else {
            write!(
                formatter,
                "{} {} {}: {}",
                self.code, self.coordinate, self.json_pointer, self.message
            )
        }
    }
}

impl std::error::Error for Diagnostic {}

/// An emitter error: a diagnostic, or a plain message such as a usage error or
/// a verify mismatch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Diagnostic(Box<Diagnostic>),
    Message(String),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Diagnostic(diagnostic) => diagnostic.fmt(formatter),
            Error::Message(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for Error {}

impl Error {
    /// The diagnostic, when this error is one.
    pub fn diagnostic(&self) -> Option<&Diagnostic> {
        match self {
            Error::Diagnostic(diagnostic) => Some(diagnostic),
            Error::Message(_) => None,
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Builds a diagnostic error without a JSON Pointer.
pub fn fail(category: &str, code: &str, coordinate: &str, message: impl Into<String>) -> Error {
    fail_at(category, code, coordinate, message, "")
}

/// Builds a `model` diagnostic error without a JSON Pointer.
pub fn model_error(code: &str, coordinate: &str, message: impl Into<String>) -> Error {
    fail("model", code, coordinate, message)
}

/// Builds a diagnostic error with a JSON Pointer.
pub fn fail_at(
    category: &str,
    code: &str,
    coordinate: &str,
    message: impl Into<String>,
    json_pointer: &str,
) -> Error {
    Error::Diagnostic(Box::new(Diagnostic {
        category: category.to_owned(),
        code: code.to_owned(),
        coordinate: coordinate.to_owned(),
        message: message.into(),
        json_pointer: json_pointer.to_owned(),
    }))
}

/// Builds a plain message error.
pub fn message(text: impl Into<String>) -> Error {
    Error::Message(text.into())
}
