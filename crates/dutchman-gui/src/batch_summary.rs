//! End-of-run classification uses the report contract, never message keywords.
use serde_json::Value;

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
            rebuilt.saturating_add(reapplied) < total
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
