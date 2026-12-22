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
pub(crate) fn running(locale: Locale, step: &RunningStep, show_name: bool) -> String {
    let checking = matches!(
        step.kind,
        StepKind::Checking
            | StepKind::CheckingOriginal
            | StepKind::CheckingHistory
            | StepKind::CheckingBlends
            | StepKind::CheckingPrefix
            | StepKind::CheckingGeometry
    );
    if locale == Locale::En || checking {
        // The check's sentences have their own templates, which also drop the command-line
        // hint from the English. In other languages they always name what is checked.
        let english = if show_name || locale != Locale::En {
            progress_words::running(step)
        } else {
            progress_words::running_without_name(step)
        };
        return i18n::check_text_for(locale, &english);
    }
    let stand_in = i18n::text(
        locale,
        match step.kind {
            StepKind::Opening => Text::ProgressTheFile,
            StepKind::Writing => Text::ProgressTheOutput,
            _ => Text::ProgressTheDesign,
        },
    );
    let name = step.name.as_deref().unwrap_or(stand_in);
    let over = step.limit_ms.filter(|&limit| step.elapsed_ms >= limit);
    let line = match (over, &step.consequence) {
        (Some(limit), Some(consequence)) => i18n::format(
            locale,
            Text::ProgressOverLimit,
            &[
                ("name", name),
                ("limit", &dutchman_core::elapsed(limit / 1000)),
                ("consequence", &i18n::check_text_for(locale, consequence)),
            ],
        ),
        _ => {
            let still = step.elapsed_ms > step.usual_ms;
            let id = match step.kind {
                StepKind::Preparing if show_name && still => Text::ProgressStillBuilding,
                StepKind::Preparing if show_name => Text::ProgressBuilding,
                StepKind::Preparing if still => Text::ProgressStillBuildingHere,
                StepKind::Preparing => Text::ProgressBuildingHere,
                StepKind::Writing if still => Text::ProgressStillWriting,
                StepKind::Writing => Text::ProgressWriting,
                _ if still => Text::ProgressStillReading,
                _ => Text::ProgressReading,
            };
            let time = dutchman_core::elapsed(step.elapsed_ms / 1000);
            i18n::format(locale, id, &[("name", name), ("time", &time)])
        }
    };
    // A stand-in may start the sentence; a design's own name stays as the file has it.
    let first = line.chars().next();
    match first {
        Some(first) if step.name.is_none() && line.starts_with(stand_in) => {
            let rest = line.get(first.len_utf8()..).unwrap_or_default();
            format!("{}{rest}", first.to_uppercase())
        }
        _ => line,
    }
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
