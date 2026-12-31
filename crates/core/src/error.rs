use std::fmt;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    /// An expected failure with a message a person can act on.
    Expected {
        message: String,
        suggestion: Option<String>,
        cause: Option<String>,
    },
    Io(std::io::Error),
    Cancelled,
    Other(String),
}

impl Error {
    pub fn new(message: impl Into<String>) -> Self {
        Self::Expected { message: message.into(), suggestion: None, cause: None }
    }

    pub fn advise(message: impl Into<String>, suggestion: impl Into<String>) -> Self {
        Self::Expected { message: message.into(), suggestion: Some(suggestion.into()), cause: None }
    }

    pub fn caused(message: impl Into<String>, suggestion: Option<String>, cause: impl fmt::Display) -> Self {
        Self::Expected { message: message.into(), suggestion, cause: Some(cause.to_string()) }
    }

    pub fn is_expected(&self) -> bool {
        matches!(self, Self::Expected { .. })
    }

    pub fn message(&self) -> String {
        match self {
            Self::Expected { message, .. } => message.clone(),
            Self::Io(error) => error.to_string(),
            Self::Cancelled => "The operation was cancelled.".into(),
            Self::Other(message) => message.clone(),
        }
    }

    pub fn suggestion(&self) -> Option<&str> {
        match self {
            Self::Expected { suggestion, .. } => suggestion.as_deref(),
            _ => None,
        }
    }

    /// The message followed by the advice, when there is some.
    pub fn full_message(&self) -> String {
        match self.suggestion() {
            Some(suggestion) => format!("{}\n\n{suggestion}", self.message()),
            None => self.message(),
        }
    }

    /// Everything known about the failure, for the log.
    pub fn detail(&self) -> String {
        match self {
            Self::Expected { message, suggestion, cause } => {
                let mut text = message.clone();
                if let Some(suggestion) = suggestion {
                    text.push_str(&format!("\n{suggestion}"));
                }
                if let Some(cause) = cause {
                    text.push_str(&format!("\ncaused by: {cause}"));
                }
                text
            }
            other => other.message(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<tonic::Status> for Error {
    fn from(status: tonic::Status) -> Self {
        Self::Other(format!("The engine did not answer: {:?} {}", status.code(), status.message()))
    }
}

impl From<zip::result::ZipError> for Error {
    fn from(error: zip::result::ZipError) -> Self {
        match error {
            zip::result::ZipError::Io(io) => Self::Io(io),
            other => Self::Other(other.to_string()),
        }
    }
}
