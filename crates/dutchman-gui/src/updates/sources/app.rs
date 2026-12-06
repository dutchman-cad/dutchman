use crate::i18n::Text;
use crate::updates::{
    model::{newer, version, Action, AppMethod, Offer},
    source::{Checked, Context, Source},
};
pub struct App {
    pub installed: String,
    pub(crate) install: crate::update::package::Install,
}
impl App {
    pub fn new(installed: String) -> Result<Self, String> {
        let executable = std::env::current_exe().map_err(|e| e.to_string())?;
        Ok(Self {
            installed,
            install: crate::update::package::Install::detect(&executable),
        })
    }
}
impl Source for App {
    fn id(&self) -> &'static str {
        "app"
    }
    fn check(&self, c: &Context) -> Result<Checked, String> {
        let install = &self.install;
        let mut release = None;
        let tag = if let Some(endpoint) = install.source() {
            let bytes = c.fetch(self.id(), endpoint, |b| {
                crate::update::package::parse_version(install, b).map(|_| ())
            })?;
            Some(crate::update::package::parse_version(install, &bytes)?)
        } else {
            None
        };
        let endpoint = "https://github.com/dutchman-cad/dutchman/releases.atom";
        if let Ok(bytes) = c.fetch(self.id(), endpoint, |b| {
            crate::update::parse_feed(b).map(|_| ())
        }) {
            release = crate::update::feed_entries(&bytes)?
                .into_iter()
                .filter(|r| tag.as_ref().is_none_or(|t| *t == r.tag))
                .max_by_key(|r| version(&r.tag));
        }
        if tag.is_none() && release.is_none() {
            let bytes = c.fetch(
                self.id(),
                "https://api.github.com/repos/dutchman-cad/dutchman/releases/latest",
                |b| crate::update::combined_api(b, &self.installed).map(|_| ()),
            )?;
            release = crate::update::combined_api(&bytes, &self.installed)?;
            if release.is_none() {
                return Ok(Checked::Current);
            }
        }
        let tag = tag.or_else(|| release.as_ref().map(|r| r.tag.clone()));
        let Some(tag) = tag else {
            return Err(crate::updates::say(Text::UpdatesAppReleaseUnread, &[]));
        };
        if !newer(&tag, &self.installed) {
            return Ok(Checked::Current);
        }
        Ok(Checked::Offer(Offer {
            item: self.id().into(),
            installed: self.installed.clone(),
            version: tag.clone(),
            summary: release
                .and_then(|r| super::notes::first_line(&r.notes))
                .or_else(|| super::notes::release(c, self.id(), "dutchman-cad/dutchman", &tag))
                .unwrap_or_default(),
            action: Action::App {
                method: match install.action() {
                    crate::update::package::Action::Download => AppMethod::Download,
                    crate::update::package::Action::Homebrew => AppMethod::Homebrew,
                    crate::update::package::Action::Scoop => AppMethod::Scoop,
                    crate::update::package::Action::AppImage => AppMethod::AppImage,
                    crate::update::package::Action::Msi => AppMethod::Msi,
                    crate::update::package::Action::Zip => AppMethod::Zip,
                },
                releases: format!("https://github.com/dutchman-cad/dutchman/releases/tag/{tag}"),
            },
        }))
    }
}
