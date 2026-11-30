use crate::updates::{
    model::{Action, Offer},
    source::{Checked, Context, Source},
};
pub struct SolidCraft {
    pub installed: Option<[u64; 2]>,
}
impl Source for SolidCraft {
    fn id(&self) -> &'static str {
        "solidcraft"
    }
    fn applicable(&self) -> bool {
        self.installed.is_some()
    }
    fn check(&self, _: &Context) -> Result<Checked, String> {
        let newest = dutchman_solidcraft::NEWEST_SOLIDCRAFT;
        let Some(installed) = self.installed.filter(|v| *v < newest) else {
            return Ok(Checked::Current);
        };
        let label = |[major, minor]: [u64; 2]| format!("{major}.{minor}");
        Ok(Checked::Offer(Offer {
            item: self.id().into(),
            installed: label(installed),
            version: label(newest),
            summary: "A newer supported SolidCraft release is available.".into(),
            action: Action::Releases("https://github.com/tangency-labs/solidcraft/releases".into()),
        }))
    }
}
