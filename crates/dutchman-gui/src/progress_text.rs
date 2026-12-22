//! The running card's progress lines in the selected language. The core words them in English
//! for the terminal and the logs; English here is the core's own text.

use crate::i18n::{self, Locale, Text};
use dutchman_core::{progress_words, FeatureStep, ProgressEvent, RunningStep, Stage, StepKind};

/// "3 of 8 designs read".
pub(crate) fn counts(locale: Locale, read: u64, total: Option<u64>) -> String {
    if locale == Locale::En {
        return progress_words::counts(read, total);
    }
    let read = read.to_string();
    match total {
        Some(total) => i18n::format(
            locale,
            Text::ProgressCounts,
            &[("read", &read), ("total", &total.to_string())],
        ),
        None => i18n::format(locale, Text::ProgressCountsOpen, &[("read", &read)]),
    }
}

/// "5 min elapsed".
pub(crate) fn total_elapsed(locale: Locale, ms: u64) -> String {
    if locale == Locale::En {
        return progress_words::total_elapsed(ms);
    }
    let time = dutchman_core::elapsed(ms / 1000);
    i18n::format(locale, Text::ProgressElapsed, &[("time", &time)])
}

/// The current step. `show_name` is false under a part's bar, which already names it.
///
/// Where the core says "the file", "the output", or "the design" for a missing name, each
/// sentence has its own text: those words cannot be put into another language's sentence.
pub(crate) fn running(locale: Locale, step: &RunningStep, show_name: bool) -> String {
    if locale == Locale::En {
        let english = if show_name {
            progress_words::running(step)
        } else {
            progress_words::running_without_name(step)
        };
        return i18n::check_text_for(locale, &english);
    }
    // Running and still running, with a name and without; then over the limit without one.
    let (named, unnamed, over_unnamed) = match step.kind {
        StepKind::Checking
        | StepKind::CheckingOriginal
        | StepKind::CheckingHistory
        | StepKind::CheckingBlends
        | StepKind::CheckingPrefix
        | StepKind::CheckingGeometry => {
            // The check's sentences have their own templates, which also drop the
            // command-line hint from the English.
            return i18n::check_text_for(locale, &progress_words::running(step));
        }
        StepKind::Opening => (
            [Text::ProgressReading, Text::ProgressStillReading],
            [Text::ProgressReadingFile, Text::ProgressStillReadingFile],
            Text::ProgressOverLimitFile,
        ),
        StepKind::Reading => (
            [Text::ProgressReading, Text::ProgressStillReading],
            [
                Text::ProgressReadingDesign,
                Text::ProgressStillReadingDesign,
            ],
            Text::ProgressOverLimitDesign,
        ),
        StepKind::Preparing => (
            if show_name {
                [Text::ProgressBuilding, Text::ProgressStillBuilding]
            } else {
                [Text::ProgressBuildingHere, Text::ProgressStillBuildingHere]
            },
            [Text::ProgressBuildingHere, Text::ProgressStillBuildingHere],
            Text::ProgressOverLimitDesign,
        ),
        StepKind::Writing => (
            [Text::ProgressWriting, Text::ProgressStillWriting],
            [
                Text::ProgressWritingOutput,
                Text::ProgressStillWritingOutput,
            ],
            Text::ProgressOverLimitOutput,
        ),
        StepKind::Projecting => (
            [Text::ProgressChecking, Text::ProgressStillChecking],
            [
                Text::ProgressCheckingDesign,
                Text::ProgressStillCheckingDesign,
            ],
            Text::ProgressOverLimitDesign,
        ),
    };
    let over = step.limit_ms.filter(|&limit| step.elapsed_ms >= limit);
    if let (Some(limit), Some(consequence)) = (over, &step.consequence) {
        let limit = dutchman_core::elapsed(limit / 1000);
        let consequence = i18n::check_text_for(locale, consequence);
        let values = [
            ("limit", limit.as_str()),
            ("consequence", consequence.as_str()),
        ];
        return match &step.name {
            Some(name) => i18n::format(
                locale,
                Text::ProgressOverLimit,
                &[("name", name.as_str()), values[0], values[1]],
            ),
            None => i18n::format(locale, over_unnamed, &values),
        };
    }
    let [running, still] = if step.name.is_some() { named } else { unnamed };
    let id = if step.elapsed_ms > step.usual_ms {
        still
    } else {
        running
    };
    let time = dutchman_core::elapsed(step.elapsed_ms / 1000);
    let name = step.name.as_deref().unwrap_or_default();
    i18n::format(locale, id, &[("name", name), ("time", &time)])
}

/// The step an event reports, or the one its stage stands for.
pub(crate) fn event_line(locale: Locale, event: &ProgressEvent) -> String {
    if let Some(step) = &event.running {
        return running(locale, step, true);
    }
    let kind = match event.stage {
        Stage::Input => StepKind::Opening,
        Stage::Decode => StepKind::Reading,
        Stage::Project => StepKind::Projecting,
        Stage::Map => StepKind::Preparing,
        Stage::Write => StepKind::Writing,
        Stage::SolidCraft => StepKind::Checking,
    };
    let step = RunningStep {
        kind,
        name: None,
        elapsed_ms: event.elapsed_ms,
        usual_ms: kind.usual_ms(),
        limit_ms: None,
        consequence: None,
        feature: None,
    };
    running(locale, &step, true)
}

/// "Feature 29 of 37 · Extrude 1".
pub(crate) fn feature(locale: Locale, feature: &FeatureStep) -> String {
    if locale == Locale::En {
        return progress_words::feature(feature);
    }
    let index = feature.index.to_string();
    let total = feature.total.to_string();
    match &feature.name {
        Some(name) => i18n::format(
            locale,
            Text::ProgressFeature,
            &[("index", &index), ("total", &total), ("name", name)],
        ),
        None => i18n::format(
            locale,
            Text::ProgressFeatureUnnamed,
            &[("index", &index), ("total", &total)],
        ),
    }
}

/// The note under a feature that SolidCraft measures against the original.
pub(crate) fn measured(locale: Locale) -> &'static str {
    i18n::text(locale, Text::ProgressMeasured)
}

/// The line for the longest-running file when several files convert.
pub(crate) fn running_file(
    locale: Locale,
    name: &str,
    event: &ProgressEvent,
    others: usize,
) -> String {
    if locale == Locale::En {
        return progress_words::running_file(name, event, others);
    }
    let stage = match event.stage {
        Stage::Input | Stage::Decode => Text::ProgressStageReading,
        Stage::Project | Stage::SolidCraft => Text::ProgressStageChecking,
        Stage::Map => Text::ProgressStageBuilding,
        Stage::Write => Text::ProgressStageWriting,
    };
    let colon = i18n::colon(locale);
    let mut line = format!("{name}{colon}{}", i18n::text(locale, stage));
    if others == 1 {
        line = i18n::format(locale, Text::ProgressOtherFile, &[("line", &line)]);
    } else if others > 1 {
        line = i18n::format(
            locale,
            Text::ProgressOtherFiles,
            &[("line", &line), ("count", &others.to_string())],
        );
    }
    line.push('\n');
    line.push_str(&event_line(locale, event));
    if let Some(step) = event
        .running
        .as_ref()
        .and_then(|step| step.feature.as_ref())
    {
        line.push('\n');
        line.push_str(&feature(locale, step));
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(kind: StepKind, name: Option<&str>, elapsed_ms: u64) -> RunningStep {
        RunningStep {
            kind,
            name: name.map(str::to_owned),
            elapsed_ms,
            usual_ms: kind.usual_ms(),
            limit_ms: None,
            consequence: None,
            feature: None,
        }
    }

    #[test]
    fn every_kind_of_step_is_german_with_and_without_a_name() {
        for kind in StepKind::ALL {
            let (unnamed, named) = match kind {
                StepKind::Opening => ("Die Datei wird gelesen: 0 s", "Bracket wird gelesen: 0 s"),
                StepKind::Reading => (
                    "Die Konstruktion wird gelesen: 0 s",
                    "Bracket wird gelesen: 0 s",
                ),
                StepKind::Preparing => (
                    "Verlauf wird aufgebaut: 0 s",
                    "Verlauf für Bracket wird aufgebaut: 0 s",
                ),
                StepKind::Writing => (
                    "Die Ausgabe wird geschrieben: 0 s",
                    "Bracket wird geschrieben: 0 s",
                ),
                StepKind::Projecting => (
                    "Die Konstruktion wird geprüft: 0 s",
                    "Bracket wird geprüft: 0 s",
                ),
                StepKind::Checking => (
                    "SolidCraft-Prüfung läuft: 0 s.",
                    "SolidCraft prüft Bracket: 0 s.",
                ),
                StepKind::CheckingOriginal => (
                    "SolidCraft-Prüfung läuft (Originalgeometrie): 0 s.",
                    "SolidCraft prüft Bracket (Originalgeometrie): 0 s.",
                ),
                StepKind::CheckingHistory => (
                    "SolidCraft-Prüfung läuft (rekonstruierter Verlauf): 0 s.",
                    "SolidCraft prüft Bracket (rekonstruierter Verlauf): 0 s.",
                ),
                StepKind::CheckingBlends => (
                    "SolidCraft-Prüfung läuft (Nachweis der Verrundungen): 0 s.",
                    "SolidCraft prüft Bracket (Nachweis der Verrundungen): 0 s.",
                ),
                StepKind::CheckingPrefix => (
                    "SolidCraft-Prüfung läuft (beibehaltener Verlauf): 0 s.",
                    "SolidCraft prüft Bracket (beibehaltener Verlauf): 0 s.",
                ),
                StepKind::CheckingGeometry => (
                    "SolidCraft-Prüfung läuft (konvertierte Geometrie): 0 s.",
                    "SolidCraft prüft Bracket (konvertierte Geometrie): 0 s.",
                ),
            };
            for (name, german) in [(None, unnamed), (Some("Bracket"), named)] {
                let line = running(Locale::De, &step(kind, name, 0), true);
                assert!(line.starts_with(german), "{kind:?}: {line}");
            }
        }
    }

    #[test]
    fn a_check_without_a_name_passing_its_limit_names_no_stand_in() {
        let mut over = step(StepKind::Checking, None, 120_000);
        over.limit_ms = Some(60_000);
        over.consequence = Some("the check stopped, and the macro is kept unverified".to_owned());
        assert_eq!(
            running(Locale::De, &over, true),
            "Die SolidCraft-Prüfung hat ihr Zeitlimit von 1 min überschritten und wurde \
             beendet; das Makro bleibt ungeprüft erhalten."
        );
        assert_eq!(
            running(Locale::En, &over, true),
            progress_words::running(&over)
        );
    }

    #[test]
    fn a_name_that_starts_like_the_stand_in_stays_a_name() {
        let named = step(StepKind::Checking, Some("the design plans"), 0);
        assert!(running(Locale::De, &named, true)
            .starts_with("SolidCraft prüft the design plans: 0 s."));
    }

    #[test]
    fn progress_is_german_and_english_stays_the_cores() {
        let reading = step(StepKind::Reading, None, 5_000);
        assert_eq!(
            running(Locale::De, &reading, true),
            "Die Konstruktion wird gelesen: 5 s"
        );
        assert_eq!(
            running(Locale::En, &reading, true),
            progress_words::running(&reading)
        );
        let building = step(StepKind::Preparing, Some("Bracket"), 40_000);
        assert_eq!(
            running(Locale::De, &building, false),
            "Verlauf wird noch aufgebaut: 40 s"
        );
        let mut over = step(StepKind::Writing, Some("out.sc"), 120_000);
        over.limit_ms = Some(60_000);
        over.consequence = Some(progress_words::headless_limit(true).to_owned());
        assert_eq!(
            running(Locale::De, &over, true),
            "out.sc hat das Zeitlimit von 1 min überschritten: die Konvertierung wurde \
             gestoppt, und es wurde kein Ausgabedokument geschrieben."
        );
        assert_eq!(
            counts(Locale::De, 3, Some(8)),
            "3 von 8 Konstruktionen gelesen"
        );
        assert_eq!(total_elapsed(Locale::De, 5_000), "5 s vergangen");
    }
}
