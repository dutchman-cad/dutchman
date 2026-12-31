//! Finds a rigid-group member that the design names only by the keys of the occurrences that
//! hold it, as it does for a part inside a linked design. Every key must name an occurrence, and
//! only one place may match: a member that could be two parts is not guessed.
use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::{ReadView, MAX_PATH, MAX_ROWS, ROOT_COMPONENT};

/// Where the design says a member is.
pub(super) enum Found<'a> {
    /// The occurrences from the owning definition down to the member.
    One(Vec<&'a str>),
    Several,
    /// Its key belongs to no placement, so the part was removed after the group was made.
    Removed,
    Nothing,
}

/// The product structure of a document, with the key each placement record carries.
pub(super) struct Keys<'a> {
    definitions: BTreeMap<&'a str, &'a Value>,
    /// The definitions of the document's own file, which stored key paths start from.
    roots: Vec<&'a str>,
    occurrences: BTreeMap<&'a str, &'a Value>,
    /// The occurrence key of each placement record, by the record's id.
    records: BTreeMap<&'a str, &'a str>,
}

impl<'a> Keys<'a> {
    pub(super) fn new(
        view: &'a ReadView,
        definitions: &'a [Value],
        occurrences: &BTreeMap<&'a str, &'a Value>,
    ) -> Self {
        let mut records = BTreeMap::new();
        for (arena, key) in [
            ("design_component_occurrences", "/occurrence_guid"),
            ("xref_references", "/placement_source/occurrence_guid"),
            (
                "design_parameter_scopes",
                "/component_insert_construction/occurrence_key/value",
            ),
        ] {
            records.extend(
                view.native_rows("f3d", arena).iter().filter_map(|row| {
                    Some((row.get("id")?.as_str()?, row.pointer(key)?.as_str()?))
                }),
            );
        }
        let roots = definitions
            .iter()
            .filter(|row| {
                row.pointer("/storage/kind").and_then(Value::as_str) == Some("file")
                    && row.pointer("/storage/source").is_none()
            })
            .filter_map(|row| row.get("id")?.as_str())
            .collect();
        Self {
            definitions: definitions
                .iter()
                .filter_map(|row| Some((row.get("id")?.as_str()?, row)))
                .collect(),
            roots,
            occurrences: occurrences.clone(),
            records,
        }
    }

    /// The member that `listing` names, seen from the definition `owner`. A listing is either
    /// the keys of the occurrences from the file's root down to the member, or an occurrence's
    /// identity, the object picked in it, and the keys below it, all joined by `/`.
    pub(super) fn find(&self, listing: &str, owner: &str) -> Found<'a> {
        let mut found = BTreeSet::new();
        // An occurrence identity can itself hold `/`, so it is matched as a whole prefix.
        let start = self
            .occurrences
            .keys()
            .copied()
            .filter(|id| {
                listing
                    .strip_prefix(id)
                    .is_some_and(|rest| rest.starts_with('/'))
            })
            .max_by_key(|id| id.len());
        let complete = match start {
            Some(start) => {
                let rest = listing.get(start.len() + 1..).unwrap_or("");
                let keys: Vec<&str> = rest.split('/').skip(1).collect();
                if keys.is_empty() || keys.len() > MAX_PATH {
                    return Found::Nothing;
                }
                let Some(prototype) = self.prototype(start) else {
                    return Found::Nothing;
                };
                let mut to_start = Vec::new();
                let mut budget = MAX_ROWS;
                let complete =
                    self.paths_to(owner, start, &mut Vec::new(), &mut to_start, &mut budget);
                match self.walk(prototype, &keys) {
                    Some(below) => {
                        for head in &to_start {
                            for tail in &below {
                                found.insert([head.as_slice(), tail.as_slice()].concat());
                            }
                        }
                        complete
                    }
                    None => false,
                }
            }
            None => {
                let mut keys: Vec<&str> = listing.split('/').collect();
                if keys.first() == Some(&ROOT_COMPONENT) {
                    keys.remove(0);
                }
                if keys.is_empty() || keys.len() > MAX_PATH {
                    return Found::Nothing;
                }
                let mut complete = true;
                match self.walk(owner, &keys) {
                    Some(paths) => found.extend(paths),
                    None => complete = false,
                }
                // A group of a component states its members from the file's root.
                for root in self.roots.iter().filter(|root| **root != owner) {
                    let Some(paths) = self.walk(root, &keys) else {
                        complete = false;
                        continue;
                    };
                    for path in paths {
                        let inside = path
                            .iter()
                            .position(|id| self.prototype(id) == Some(owner))
                            .and_then(|at| path.get(at + 1..))
                            .filter(|below| !below.is_empty());
                        if let Some(below) = inside {
                            found.insert(below.to_vec());
                        }
                    }
                }
                complete
            }
        };
        let mut found = found.into_iter();
        match (found.next(), found.next()) {
            _ if !complete => Found::Nothing,
            (Some(path), None) if path.len() <= MAX_PATH => Found::One(path),
            (Some(_), Some(_)) => Found::Several,
            (None, _) if start.is_none() && self.removed(listing, owner) => Found::Removed,
            _ => Found::Nothing,
        }
    }

    /// Whether the outermost part that `listing` names is placed nowhere. That is only certain
    /// when every part placed where the listing can start has a known key.
    fn removed(&self, listing: &str, owner: &str) -> bool {
        let Some(key) = listing.split('/').find(|key| *key != ROOT_COMPONENT) else {
            return false;
        };
        let known = |occurrence: &str| {
            self.occurrences
                .get(occurrence)
                .and_then(|row| row.get("native_ref"))
                .and_then(Value::as_str)
                .is_some_and(|record| self.records.contains_key(record))
        };
        let mut starts = self.roots.iter().copied().chain([owner]);
        self.listed(owner).next().is_some()
            && starts.all(|definition| self.listed(definition).all(known))
            && !self.occurrences.keys().any(|id| self.names(id, key))
    }

    fn prototype(&self, occurrence: &str) -> Option<&'a str> {
        self.occurrences.get(occurrence)?.get("prototype")?.as_str()
    }

    /// The occurrences a definition lists.
    fn listed(&self, definition: &str) -> impl Iterator<Item = &'a str> {
        self.definitions
            .get(definition)
            .copied()
            .and_then(|row| row.get("occurrences"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
    }

    fn names(&self, occurrence: &str, key: &str) -> bool {
        occurrence
            .rsplit(['#', ':'])
            .next()
            .is_some_and(|own| own.eq_ignore_ascii_case(key))
            || self
                .occurrences
                .get(occurrence)
                .and_then(|row| row.get("native_ref"))
                .and_then(Value::as_str)
                .and_then(|record| self.records.get(record))
                .is_some_and(|own| own.eq_ignore_ascii_case(key))
    }

    /// Every path below `definition` that the keys name, one occurrence for each key. An
    /// occurrence with no record of its own stands for a linked design's root component, which
    /// no key names, so it is passed through. `None` when there are too many to tell apart.
    fn walk(&self, definition: &str, keys: &[&str]) -> Option<Vec<Vec<&'a str>>> {
        let mut paths: Vec<Vec<&'a str>> = vec![Vec::new()];
        let mut budget = MAX_ROWS;
        for key in keys {
            let mut next = Vec::new();
            for path in &paths {
                let at = match path.last() {
                    Some(last) => self.prototype(last),
                    None => Some(definition),
                };
                let Some(at) = at else { continue };
                for child in self.listed(at) {
                    budget = budget.checked_sub(1)?;
                    if self.names(child, key) {
                        next.push([path.as_slice(), &[child]].concat());
                        continue;
                    }
                    let wrapper = self
                        .occurrences
                        .get(child)
                        .is_some_and(|row| row.get("native_ref").is_none_or(Value::is_null));
                    let Some(held) = self.prototype(child).filter(|_| wrapper) else {
                        continue;
                    };
                    for inner in self.listed(held) {
                        budget = budget.checked_sub(1)?;
                        if self.names(inner, key) {
                            next.push([path.as_slice(), &[child, inner]].concat());
                        }
                    }
                }
            }
            paths = next;
        }
        Some(paths)
    }

    /// The paths from `definition` to `target`; two are enough to know it is ambiguous. False
    /// when the search ran out before it saw every path.
    fn paths_to(
        &self,
        definition: &str,
        target: &str,
        path: &mut Vec<&'a str>,
        out: &mut Vec<Vec<&'a str>>,
        budget: &mut usize,
    ) -> bool {
        if path.len() >= MAX_PATH {
            return false;
        }
        for child in self.listed(definition) {
            if out.len() > 1 {
                return true;
            }
            let Some(left) = budget.checked_sub(1) else {
                return false;
            };
            *budget = left;
            path.push(child);
            let complete = if child == target {
                out.push(path.clone());
                true
            } else {
                self.prototype(child)
                    .is_none_or(|held| self.paths_to(held, target, path, out, budget))
            };
            path.pop();
            if !complete {
                return false;
            }
        }
        true
    }
}
