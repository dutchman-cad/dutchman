use crate::{
    i18n::Text,
    module_update::{platform, Manifest},
    updates::{
        model::{Action, Offer},
        source::{Checked, Context, Source},
    },
};
pub struct Electronics {
    pub installed: String,
}
impl Source for Electronics {
    fn id(&self) -> &'static str {
        "electronics"
    }
    fn applicable(&self) -> bool {
        platform().is_some()
    }
    fn check(&self, c: &Context) -> Result<Checked, String> {
        let target = platform()
            .ok_or_else(|| crate::updates::say(Text::UpdatesElectronicsPlatformUnsupported, &[]))?;
        let parse = |bytes: &[u8]| -> Result<Manifest, String> {
            let manifest: Manifest = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
            manifest.newer(&self.installed)?;
            manifest.asset(target)?;
            Ok(manifest)
        };
        let bytes = c.fetch(self.id(),"https://github.com/dutchman-cad/dutchman-electronics/releases/latest/download/release.json",|b|parse(b).map(|_|()))?;
        let manifest = parse(&bytes)?;
        if !manifest.newer(&self.installed)? {
            return Ok(Checked::Current);
        }
        let asset = manifest.asset(target)?;
        Ok(Checked::Offer(Offer {
            item: self.id().into(),
            installed: self.installed.clone(),
            version: manifest.version.clone(),
            summary: super::notes::inline(&bytes, &["notes", "body"])
                .or_else(|| {
                    super::notes::release(
                        c,
                        self.id(),
                        "dutchman-cad/dutchman-electronics",
                        &format!("v{}", manifest.version),
                    )
                })
                .unwrap_or_default(),
            action: Action::Install {
                url: format!(
                    "https://github.com/dutchman-cad/dutchman-electronics/releases/download/v{}/{}",
                    manifest.version, asset.file
                ),
                sha256: asset.sha256.clone(),
            },
        }))
    }
}
