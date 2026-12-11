//! Combined update checks and desktop presentation.
pub mod cache;
pub(crate) mod desktop;
pub(crate) mod lifeboat_install;
pub mod model;
pub mod prompt;
pub mod scheduler;
pub mod settings;
pub mod source;
pub mod sources {
    pub mod app;
    pub mod electronics;
    pub mod lifeboat;
    mod notes;
    pub mod policy;
    pub mod solidcraft;
}
#[cfg(test)]
mod tests;

use crate::i18n::{self, Locale, Text};

/// One of the update check's own messages, in the app's language, with `values` filled in.
/// The text is made where the message starts: the check runs away from the window, and its
/// reasons are kept in the update cache between starts.
pub(crate) fn say(text: Text, values: &[(&str, &str)]) -> String {
    i18n::format(Locale::default(), text, values)
}
