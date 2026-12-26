//! Keep the provenance of facet settings through the reader's dynamic special-variable scopes.
//! The IR carries values but does not distinguish defaults from settings in the script.

use super::*;

pub(super) const EXPLICIT: &str = "$dutchman_explicit_facets";

fn setting(name: &str) -> bool {
    matches!(name, "$fa" | "$fs")
}

fn arguments(args: &[Argument]) -> bool {
    args.iter().any(|a| a.name.as_deref().is_some_and(setting))
}

pub(super) fn sets_settings(text: &str) -> Words<bool> {
    Ok(everywhere(&tree(text)?).iter().any(|s| match &s.kind {
        S::Assignment(name, _) => setting(name),
        S::Definition { params, .. } | S::Call(_, params, _) | S::Loop(_, params, _) => {
            arguments(params)
        }
        _ => false,
    }))
}

/// Marks explicit settings where they take effect. A one-item `$fa` in a primitive's IR
/// carries the mark without changing the setting seen by other script expressions.
pub(super) fn marked(text: &str) -> Words<String> {
    let list = tree(text)?;
    let all = everywhere(&list);
    let modules: BTreeSet<&str> = all
        .iter()
        .filter_map(|s| match &s.kind {
            S::Definition { name, .. } => Some(name.as_str()),
            _ => None,
        })
        .collect();
    let mut edits = Edits::default();
    for scope in scopes(&list) {
        let sets = scope
            .iter()
            .any(|s| matches!(&s.kind, S::Assignment(name, _) if setting(name)));
        if let (true, Some(first)) = (sets, scope.first()) {
            edits.insert(first.span.start, format!("{EXPLICIT} = true; "));
        }
    }
    for s in all {
        let (name, args) = match &s.kind {
            S::Definition { params, body, .. } | S::Loop(_, params, body) => {
                if arguments(params) {
                    edits.insert(body.span.start, format!("let ({EXPLICIT} = true) "));
                }
                continue;
            }
            S::Call(name, args, _) => (name.as_str(), args.as_slice()),
            _ => continue,
        };
        let explicit = arguments(args);
        if explicit && passes_on(name, modules.contains(name)) {
            edits.insert(s.span.start, format!("let ({EXPLICIT} = true) "));
        }
        if modules.contains(name) || !matches!(name, "circle" | "cylinder" | "sphere") {
            continue;
        }
        if let Some(fa) = args.iter().find(|a| a.name.as_deref() == Some("$fa")) {
            edits.insert(fa.value.span.start, "[");
            edits.insert(fa.value.span.end, "]");
        } else {
            let value = if explicit {
                "[$fa]".to_owned()
            } else {
                format!("(is_undef({EXPLICIT}) ? $fa : [$fa])")
            };
            let open = lex(slice(text, s.span.start, s.span.end)?, &limits())
                .map_err(|error| error.message)?
                .into_iter()
                .find(|t| t.kind == Kind::Symbol("(".to_owned()))
                .ok_or_else(misplaced)?;
            let comma = if args.is_empty() { "" } else { ", " };
            // Put it last: inserting a named argument before positional ones changes how
            // the reader assigns those positions.
            let at = args
                .last()
                .map_or(s.span.start + open.span.end, |a| a.value.span.end);
            edits.insert(at, format!("{comma}$fa = {value}"));
        }
    }
    edits.apply(text)
}
