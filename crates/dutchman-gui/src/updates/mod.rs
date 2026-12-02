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
