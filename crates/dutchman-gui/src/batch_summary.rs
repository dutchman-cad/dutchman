//! End-of-run classification uses the report contract, never message keywords.
use serde_json::Value;

/// The action refers to the number of files in its own summary section.
pub(crate) fn action(locale: crate::i18n::Locale, count: usize, problems: bool) -> &'static str {
    use crate::i18n::{text, Text};
    text(
        locale,
        match (problems, count == 1) {
            (false, true) => Text::BatchPerfectActionOne,
            (false, false) => Text::BatchPerfectAction,
            (true, true) => Text::BatchProblemsActionOne,
            (true, false) => Text::BatchProblemsAction,
        },
    )
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Problem,
    Notes,
    Fine,
    Perfect,
}

pub(crate) fn classify(report: &Value) -> Kind {
    let losses = report.get("losses").and_then(Value::as_array);
    let problem_loss = losses.into_iter().flatten().any(|loss| {
        let area = loss
            .get("code")
            .and_then(Value::as_str)
            .and_then(|code| {
                code.split_once('/')
                    .map_or(code, |(_, area)| area)
                    .split('.')
                    .next()
            })
            .or_else(|| {
                loss.get("subject")
                    .and_then(Value::as_str)
                    .and_then(|subject| {
                        subject
                            .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
                            .next()
                    })
            })
            .unwrap_or_default();
        let harmless = matches!(
            area.to_ascii_lowercase().as_str(),
            "appearance"
                | "material"
                | "presentation"
                | "scene"
                | "layer"
                | "viewport"
                | "colour"
                | "color"
                | "pmi"
                | "annotation"
                | "drawing"
                | "drawings"
                | "detail"
                | "hatch"
        );
        !harmless
            && matches!(
                loss.get("level").and_then(Value::as_str),
                Some("Degraded" | "Dropped")
            )
    });
    let history_stopped = report
        .pointer("/history/rebuilt")
        .or_else(|| report.pointer("/history/mapped"))
        .and_then(Value::as_u64)
        .zip(
            report
                .pointer("/history/needing")
                .or_else(|| report.pointer("/history/total"))
                .and_then(Value::as_u64),
        )
        .is_some_and(|(rebuilt, total)| {
            let reapplied = report
                .pointer("/history/reapplied")
                .and_then(Value::as_u64)
                .unwrap_or_default();
            rebuilt.saturating_add(reapplied)
                < total.saturating_sub(dutchman::present::counted_left_out(report))
        });
    let verification = report
        .pointer("/verification/status")
        .and_then(Value::as_str);
    if report.get("ok").and_then(Value::as_bool) == Some(false)
        || dutchman::present::incomplete(report)
        || history_stopped
        || problem_loss
        || matches!(verification, Some("differs" | "flattened" | "partial"))
        || report.get("mode").and_then(Value::as_str) == Some("partial_history")
    {
        Kind::Problem
    } else if verification == Some("verified")
        && report.get("mode").and_then(Value::as_str) == Some("history")
        && !losses
            .into_iter()
            .flatten()
            .any(|loss| loss.get("level").and_then(Value::as_str) != Some("Info"))
    {
        Kind::Perfect
    } else if losses.is_some_and(|notes| !notes.is_empty()) {
        Kind::Notes
    } else {
        Kind::Fine
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    #[allow(clippy::indexing_slicing)]
    fn intentional_omissions_alone_do_not_make_history_a_problem() {
        let mut report = json!({"ok": true, "mode": "history",
            "verification": {"status": "verified"},
            "history": {"rebuilt": 3, "needing": 5, "counted_left_out": 2}});
        assert_eq!(classify(&report), Kind::Perfect);
        report["history"]["needing"] = json!(6);
        assert_eq!(classify(&report), Kind::Problem);
    }

    #[test]
    fn actions_match_each_sections_file_count_in_both_languages() {
        use crate::i18n::Locale;
        for (locale, one_open, many_open, one_send, many_send) in [
            (
                Locale::En,
                "Open it in SolidCraft",
                "Open them in SolidCraft",
                "Send it so Dutchman can fix it",
                "Send them so Dutchman can fix them",
            ),
            (
                Locale::De,
                "In SolidCraft öffnen",
                "In SolidCraft öffnen",
                "Senden Sie die Datei, damit Dutchman sie beheben kann",
                "Senden Sie die Dateien, damit Dutchman sie beheben kann",
            ),
        ] {
            assert_eq!(action(locale, 1, false), one_open);
            assert_eq!(action(locale, 1, true), one_send);
            for count in [0, 2, 47] {
                assert_eq!(action(locale, count, false), many_open);
                assert_eq!(action(locale, count, true), many_send);
            }
        }
    }

    #[test]
    fn loss_levels_apply_to_every_subject_without_message_guessing() {
        for subject in [
            "body",
            "geometry",
            "placement",
            "transform",
            "history",
            "feature",
            "solidcraft",
        ] {
            for (level, expected) in [
                ("Info", Kind::Notes),
                ("Degraded", Kind::Problem),
                ("Dropped", Kind::Problem),
            ] {
                assert_eq!(
                    classify(
                        &json!({"ok": true, "losses": [{"level": level, "subject": subject, "message": "Synthetic note"}]})
                    ),
                    expected
                );
            }
        }
    }

    #[test]
    fn history_stops_and_body_loss_override_verified_history() {
        for detail in [
            json!({"history": {"rebuilt": 1, "needing": 2}}),
            json!({"history": {"mapped": 1, "total": 2}}),
            json!({"losses": [{"code": "f3d/body.missing", "level": "Dropped"}]}),
        ] {
            let mut report =
                json!({"ok": true, "mode": "history", "verification": {"status": "verified"}});
            report
                .as_object_mut()
                .unwrap()
                .extend(detail.as_object().unwrap().clone());
            assert_eq!(classify(&report), Kind::Problem);
        }
    }

    #[test]
    fn reapplied_features_are_kept_history() {
        assert_eq!(
            classify(
                &json!({"ok": true, "mode": "history", "verification": {"status": "verified"}, "history": {"rebuilt": 1, "reapplied": 1, "needing": 2}})
            ),
            Kind::Perfect
        );
    }

    #[test]
    fn appearance_notes_follow_the_report_code_area() {
        for loss in [
            json!({"code": "f3d/appearance.unsupported", "level": "Dropped"}),
            json!({"code": "appearance.unsupported", "level": "Degraded"}),
            json!({"subject": "Color", "level": "Dropped"}),
        ] {
            assert_eq!(
                classify(&json!({"ok": true, "losses": [loss]})),
                Kind::Notes
            );
        }
    }

    #[test]
    fn perfect_requires_rebuilt_history_and_matching_shape() {
        assert_eq!(
            classify(
                &json!({"ok": true, "mode": "history", "verification": {"status": "verified"}, "losses": [{"level": "Info", "subject": "seam edges"}]})
            ),
            Kind::Perfect
        );
        assert_eq!(
            classify(
                &json!({"ok": true, "mode": "history", "verification": {"status": "verified"}, "losses": [{"level": "Degraded", "subject": "color"}]})
            ),
            Kind::Notes
        );
    }

    #[test]
    fn verification_and_completeness_override_info_notes() {
        for status in ["differs", "flattened", "partial"] {
            assert_eq!(
                classify(&json!({"ok": true, "verification": {"status": status}})),
                Kind::Problem
            );
        }
        for status in ["verified", "none"] {
            assert_eq!(
                classify(&json!({"ok": true, "verification": {"status": status}})),
                Kind::Fine
            );
        }
        for report in [
            json!({"ok": false}),
            json!({"ok": true, "mode": "partial_history"}),
            json!({"ok": true, "completeness": {"left_out": [{}]}}),
        ] {
            assert_eq!(classify(&report), Kind::Problem);
        }
    }
}
