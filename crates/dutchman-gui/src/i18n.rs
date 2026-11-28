//! Shared desktop strings. The Sync window also offers an explicit language selector.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Language {
    #[default]
    English,
    German,
}
impl Language {
    pub fn text(self, english: &'static str) -> &'static str {
        if self == Self::English {
            return english;
        }
        match english {
            "Back" => "Zurück",
            "Auto-update" => "Automatisch aktualisieren",
            "Last checked" => "Zuletzt geprüft",
            "Not checked yet" => "Noch nicht geprüft",
            "Never" => "Noch nie",
            "Pause" => "Pausieren",
            "Resume" => "Fortsetzen",
            "Add folder" => "Ordner hinzufügen",
            "Update all changed" => "Alle geänderten aktualisieren",
            "Up to date" => "Aktuell",
            "Source changed" => "Quelle geändert",
            "Updating…" => "Aktualisierung…",
            "Update failed" => "Aktualisierung fehlgeschlagen",
            "Source missing" => "Quelle fehlt",
            "Update" => "Aktualisieren",
            "Why?" => "Warum?",
            _ => english,
        }
    }
}
