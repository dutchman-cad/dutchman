use crate::updates::source::{Checked, Context, Source};
pub struct Policy;
impl Source for Policy {
    fn id(&self) -> &'static str {
        "policy"
    }
    fn cadence(&self) -> u64 {
        86400
    }
    fn check(&self, c: &Context) -> Result<Checked, String> {
        c.fetch(self.id(), dutchman::report_policy::REFRESH_URL, validate)
            .map(Checked::Silent)
    }
}

pub(crate) fn validate(bytes: &[u8]) -> Result<(), String> {
    let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
    dutchman::report_policy::ReportPolicy::parse(text).map(|_| ())
}
