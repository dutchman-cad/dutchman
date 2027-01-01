//! The one error type of this crate: a message for a person.

use std::fmt;

/// Something went wrong, said in words a person can act on.
///
/// Dutchman shows the message as it is, so say what happened and what to do next.
///
/// ```
/// use dutchman_module::Error;
/// fn need_a_body(count: usize) -> Result<(), Error> {
///     if count == 0 {
///         return Err("This design has no body to write.".into());
///     }
///     Ok(())
/// }
/// assert_eq!(need_a_body(0).unwrap_err().to_string(), "This design has no body to write.");
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(String);

impl Error {
    /// An error with this message.
    ///
    /// ```
    /// let error = dutchman_module::Error::new("There is no room on the disk.");
    /// assert_eq!(error.to_string(), "There is no room on the disk.");
    /// ```
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }

    /// The same error, with the place it happened in front.
    ///
    /// ```
    /// let error = dutchman_module::Error::new("not found").at("history.json");
    /// assert_eq!(error.to_string(), "history.json: not found");
    /// ```
    #[must_use]
    pub fn at(self, place: impl fmt::Display) -> Self {
        Self(format!("{place}: {}", self.0))
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<String> for Error {
    fn from(message: String) -> Self {
        Self(message)
    }
}

impl From<&str> for Error {
    fn from(message: &str) -> Self {
        Self(message.to_owned())
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self(error.to_string())
    }
}

impl From<std::fmt::Error> for Error {
    fn from(error: std::fmt::Error) -> Self {
        Self(error.to_string())
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Self(error.to_string())
    }
}
