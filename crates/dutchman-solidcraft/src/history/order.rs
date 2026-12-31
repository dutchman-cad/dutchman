//! What a written step uses from other steps, and the order that puts each step after it.
//!
//! SolidCraft rebuilds a timeline from the first step to the last, so a step can only use a
//! sketch, a step, or a body that an earlier step makes. [`references`] is the one list of the
//! fields that name them. Planes, axes, and end points are written as coordinates, and projected
//! curves as fixed curves of their own sketch, so those name no step.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::{cut_at, keeps_bodies, History, Mapping, BODY_FIELDS, BODY_LISTS};

/// The fields that hold the id of a sketch: a profile (also of a thin wall, an open region, or a
/// Split Face tool), the path of a sweep, the points of a hole, and the path of a pattern.
const SKETCH_FIELDS: [&str; 4] = [
    "/sketch",
    "/path_sketch",
    "/points/sketch",
    "/pattern/path_sketch",
];

/// The lists whose rows each hold the id of a sketch: the sections of a loft, guide rails, and
/// the curves of a sweep path outside its path sketch.
const SKETCH_LISTS: [&str; 3] = ["/sections", "/rails", "/path"];

/// One thing a step uses that another step makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reference<'a> {
    /// A sketch, by the id of its step.
    Sketch(u64),
    /// A step that a pattern or a mirror repeats, by its name.
    Step(&'a str),
    /// A body, by its name.
    Body(&'a str),
}

/// Everything `step` uses from other steps.
pub(crate) fn references(step: &Value) -> Vec<Reference<'_>> {
    let mut found: Vec<Reference> = sketches(step).map(Reference::Sketch).collect();
    let names = |key: &str| {
        step.get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
    };
    found.extend(names("features").map(Reference::Step));
    for key in BODY_LISTS {
        found.extend(names(key).map(Reference::Body));
    }
    found.extend(
        BODY_FIELDS
            .iter()
            .filter_map(|key| step.get(*key).and_then(Value::as_str))
            .map(Reference::Body),
    );
    found
}

/// The ids of the sketches `step` uses. A sweep along body edges writes 0 for "no sketch".
pub(crate) fn sketches(step: &Value) -> impl Iterator<Item = u64> + '_ {
    let fields = SKETCH_FIELDS
        .iter()
        .filter_map(move |field| step.pointer(field));
    let rows = SKETCH_LISTS
        .iter()
        .filter_map(move |list| step.pointer(list).and_then(Value::as_array))
        .flatten()
        .filter_map(|row| row.get("sketch"));
    fields
        .chain(rows)
        .filter_map(Value::as_u64)
        .filter(|id| *id != 0)
}

/// Adds `offset` to the id of every sketch `step` uses.
pub(super) fn shift_sketches(step: &mut Value, offset: u64) {
    let shift = |id: &mut Value| {
        if let Some(old) = id.as_u64().filter(|old| *old != 0) {
            *id = Value::from(old.saturating_add(offset));
        }
    };
    for field in SKETCH_FIELDS {
        if let Some(id) = step.pointer_mut(field) {
            shift(id);
        }
    }
    for list in SKETCH_LISTS {
        for row in step
            .pointer_mut(list)
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if let Some(id) = row.get_mut("sketch") {
                shift(id);
            }
        }
    }
}

/// The step names of a design made of several parts' histories.
///
/// A pattern or a mirror names the steps it repeats, and SolidCraft looks a name up in the whole
/// design, not in the pattern's own part.
#[derive(Default)]
pub(crate) struct StepNames {
    /// How many steps of the design are read.
    read: usize,
    given: HashSet<String>,
    repeated: HashSet<String>,
}

impl StepNames {
    /// Renames the steps of `part` that would share a name with a step of `design` where a
    /// pattern or a mirror of either repeats that name.
    pub(crate) fn keep_apart(&mut self, design: &[Value], part: &mut [Value]) {
        for step in design.iter().skip(self.read) {
            self.given.extend(step_name(step).map(str::to_owned));
            self.repeated.extend(repeated(step).map(str::to_owned));
        }
        self.read = design.len();
        let own: HashSet<String> = part
            .iter()
            .filter_map(step_name)
            .map(str::to_owned)
            .collect();
        let used: HashSet<&str> = part.iter().flat_map(repeated).collect();
        let mut renamed: HashMap<String, String> = HashMap::new();
        for name in part.iter().filter_map(step_name) {
            if renamed.contains_key(name)
                || !self.given.contains(name)
                || !used.contains(name) && !self.repeated.contains(name)
            {
                continue;
            }
            let mut number = 2_u64;
            let mut new = format!("{name} ({number})");
            while self.given.contains(&new) || own.contains(&new) {
                number += 1;
                new = format!("{name} ({number})");
            }
            renamed.insert(name.to_owned(), new);
        }
        if renamed.is_empty() {
            return;
        }
        for step in part {
            let lists = step.get_mut("features").and_then(Value::as_array_mut);
            for name in lists.into_iter().flatten() {
                rename(name, &renamed);
            }
            if let Some(name) = step.get_mut("name") {
                rename(name, &renamed);
            }
        }
    }
}

fn rename(name: &mut Value, renamed: &HashMap<String, String>) {
    if let Some(new) = name.as_str().and_then(|name| renamed.get(name)) {
        *name = Value::from(new.as_str());
    }
}

fn step_name(step: &Value) -> Option<&str> {
    step.get("name").and_then(Value::as_str)
}

/// The names of the steps `step` repeats.
fn repeated(step: &Value) -> impl Iterator<Item = &str> {
    references(step)
        .into_iter()
        .filter_map(|reference| match reference {
            Reference::Step(name) => Some(name),
            _ => None,
        })
}

/// Where the steps of a timeline make what other steps use.
struct Makers<'a> {
    ids: HashMap<u64, usize>,
    names: HashMap<&'a str, usize>,
    bodies: HashMap<&'a str, usize>,
    /// The first step that may make a body without a stated name. SolidCraft names such a body
    /// itself, so a name used after this step proves nothing about a later step.
    unnamed: Option<usize>,
}

impl<'a> Makers<'a> {
    fn new(steps: &'a [Value]) -> Self {
        let mut makers = Makers {
            ids: HashMap::new(),
            names: HashMap::new(),
            bodies: HashMap::new(),
            unnamed: None,
        };
        for (at, step) in steps.iter().enumerate() {
            if let Some(id) = step.get("id").and_then(Value::as_u64) {
                makers.ids.entry(id).or_insert(at);
            }
            if let Some(name) = step.get("name").and_then(Value::as_str) {
                makers.names.entry(name).or_insert(at);
            }
            match step.get("body_names").and_then(Value::as_array) {
                Some(names) => {
                    for name in names.iter().filter_map(Value::as_str) {
                        makers.bodies.entry(name).or_insert(at);
                    }
                }
                None if !keeps_bodies(step) => {
                    makers.unnamed.get_or_insert(at);
                }
                None => {}
            }
        }
        makers
    }

    /// The step that states it makes `reference`.
    fn of(&self, reference: Reference<'_>) -> Option<usize> {
        match reference {
            Reference::Sketch(id) => self.ids.get(&id),
            Reference::Step(name) => self.names.get(name),
            Reference::Body(name) => self.bodies.get(name),
        }
        .copied()
    }

    /// The step after `user` that makes `reference`, when no earlier step can have made it.
    fn after(&self, reference: Reference<'_>, user: usize) -> Option<usize> {
        let maybe_earlier = matches!(reference, Reference::Body(_))
            && self.unnamed.is_some_and(|unnamed| unnamed < user);
        self.of(reference)
            .filter(|maker| *maker > user && !maybe_earlier)
    }
}

/// A step that uses what a later step makes, by their places in the timeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Forward {
    pub(crate) user: usize,
    pub(crate) maker: usize,
    /// Whether the later step can go right before its user: it makes no body, and uses nothing
    /// made at or after that place.
    movable: bool,
}

/// The first step of `steps` that uses what a later one makes; `None` when the order is right.
pub(crate) fn forward(steps: &[Value]) -> Option<Forward> {
    let makers = Makers::new(steps);
    let (user, maker) = steps.iter().enumerate().find_map(|(user, step)| {
        references(step)
            .into_iter()
            .find_map(|reference| Some((user, makers.after(reference, user)?)))
    })?;
    let movable = steps.get(maker).is_some_and(|step| {
        keeps_bodies(step)
            && references(step)
                .into_iter()
                .all(|reference| makers.of(reference).is_some_and(|at| at < user))
    });
    Some(Forward {
        user,
        maker,
        movable,
    })
}

/// A step that cannot come after what it uses.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Misplaced {
    /// Its place in the timeline.
    pub(crate) user: usize,
    /// Why, naming it and the step it uses.
    pub(crate) reason: String,
}

impl History {
    /// Moves each sketch or datum that comes after a step using it to right before that step.
    /// Ids, names, and the order of all other steps stay. Stops at the first step whose later
    /// maker cannot move.
    pub(crate) fn order(&mut self) -> Result<(), Misplaced> {
        while let Some(Forward {
            user,
            maker,
            movable,
        }) = forward(&self.features)
        {
            if !movable {
                let name = |at: usize| {
                    self.features
                        .get(at)
                        .and_then(|step| step.get("name"))
                        .and_then(Value::as_str)
                        .unwrap_or("Unnamed step")
                };
                return Err(Misplaced {
                    user,
                    reason: format!(
                        "step \"{}\" uses step \"{}\", which comes later in the timeline and \
                         cannot move before it; this order is not supported yet",
                        name(user),
                        name(maker)
                    ),
                });
            }
            let step = self.features.remove(maker);
            self.features.insert(user, step);
            if let Some(marker) = self.marker.as_mut() {
                if user < *marker && maker >= *marker {
                    *marker = marker.saturating_add(1);
                }
            }
            for blend in &mut self.blends {
                if blend.feature == maker {
                    blend.feature = user;
                } else if (user..maker).contains(&blend.feature) {
                    blend.feature = blend.feature.saturating_add(1);
                }
            }
        }
        Ok(())
    }
}

/// Orders the history of `mapping`, and ends it before the first step that cannot come after
/// what it uses.
pub(super) fn settle(mapping: &mut Mapping) {
    loop {
        let Ok(history) = &mut mapping.result else {
            return;
        };
        let Err(misplaced) = history.order() else {
            return;
        };
        let source = history
            .features
            .get(misplaced.user)
            .filter(|step| step.get("type").and_then(Value::as_str) != Some("sketch"))
            .and_then(|step| step.get("id"))
            .and_then(Value::as_u64)
            .and_then(|id| history.sources.get(&id))
            .copied();
        // Cutting drops the step, so this ends. A step of no source row has no place to cut at.
        let Some(source) = source else {
            mapping.result = Err(misplaced.reason);
            return;
        };
        cut_at(mapping, source, misplaced.reason);
    }
}

#[cfg(test)]
mod tests {
    use dutchman_core::{FeatureOutcome, FeatureStatus, Report};
    use serde_json::json;

    use super::*;

    fn sketch(id: u64) -> Value {
        json!({"id": id, "name": format!("Sketch{id}"), "type": "sketch",
            "plane": {"type": "origin", "name": "XY"},
            "sketch": {"points": [], "curves": [], "constraints": []}})
    }

    fn ids(history: &History) -> Vec<u64> {
        history
            .features
            .iter()
            .filter_map(|step| step.get("id").and_then(Value::as_u64))
            .collect()
    }

    /// The fields of a step that uses sketch 7, one for each kind of reference to a sketch.
    fn sketch_users() -> Vec<Value> {
        vec![
            json!({"type": "extrude", "sketch": 7}),
            json!({"type": "extrude", "sketch": 7, "thin": {"thickness": "1 mm"}}),
            json!({"type": "surface_extrude", "sketch": 7, "curves": ["l1"]}),
            json!({"type": "revolve", "sketch": 7, "axis": {"type": "sketch_line", "curve": "l1"}}),
            json!({"type": "coil", "sketch": 7}),
            json!({"type": "sheet_base", "sketch": 7}),
            json!({"type": "sheet_contour", "sketch": 7}),
            json!({"type": "split_face", "sketch": 7, "loops": true}),
            json!({"type": "sweep", "path_sketch": 7}),
            json!({"type": "sweep", "rails": [{"sketch": 7, "curves": ["l1"]}]}),
            json!({"type": "sweep", "path": [{"sketch": 7, "curves": ["l1"]}]}),
            json!({"type": "loft", "sections": [{"sketch": 7}]}),
            json!({"type": "hole", "points": {"sketch": 7, "ids": ["p1"]}}),
            json!({"type": "pattern", "pattern": {"type": "path", "path_sketch": 7}}),
        ]
    }

    #[test]
    fn every_reference_to_a_sketch_is_found_ordered_and_shifted() {
        for mut user in sketch_users() {
            user["id"] = json!(3);
            user["name"] = json!("User");
            assert_eq!(references(&user), [Reference::Sketch(7)], "{user}");
            let mut history = History {
                features: vec![sketch(1), user.clone(), sketch(2), sketch(7)],
                ..History::default()
            };
            assert_eq!(
                forward(&history.features).map(|found| (found.user, found.maker)),
                Some((1, 3)),
                "{user}"
            );
            history.order().unwrap();
            assert_eq!(ids(&history), [1, 7, 3, 2], "{user}");
            assert_eq!(history.features[1], sketch(7));
            assert_eq!(history.features[2], user);
            shift_sketches(&mut user, 10);
            assert_eq!(references(&user), [Reference::Sketch(17)], "{user}");
        }
    }

    #[test]
    fn a_sketch_step_and_an_empty_path_use_no_sketch() {
        assert!(references(&sketch(1)).is_empty());
        let mut sweep = json!({"type": "sweep", "sketch": 4, "path_sketch": 0, "path": []});
        assert_eq!(references(&sweep), [Reference::Sketch(4)]);
        shift_sketches(&mut sweep, 10);
        assert_eq!(sweep["path_sketch"], 0);
        assert_eq!(sweep["sketch"], 14);
    }

    #[test]
    fn a_repeated_step_that_comes_later_stops_the_user() {
        for kind in ["pattern", "mirror"] {
            let user = json!({"id": 1, "name": "Copies", "type": kind, "features": ["Boss"]});
            assert_eq!(references(&user), [Reference::Step("Boss")]);
            let boss = json!({"id": 2, "name": "Boss", "type": "extrude"});
            assert_eq!(forward(&[boss.clone(), user.clone()]), None);
            let mut history = History {
                features: vec![user, boss],
                ..History::default()
            };
            let misplaced = history.order().unwrap_err();
            assert_eq!(misplaced.user, 0);
            assert!(misplaced.reason.contains("\"Copies\""), "{misplaced:?}");
            assert!(misplaced.reason.contains("\"Boss\""), "{misplaced:?}");
            assert_eq!(ids(&history), [1, 2]);
        }
    }

    #[test]
    fn a_body_that_a_later_step_makes_stops_the_user() {
        for (key, value) in [
            ("bodies", json!(["Lid"])),
            ("tools", json!(["Lid"])),
            ("targets", json!(["Lid"])),
            ("target", json!("Lid")),
            ("body", json!("Lid")),
            ("path_body", json!("Lid")),
        ] {
            let mut user = json!({"id": 2, "name": "User", "type": "combine"});
            user[key] = value;
            assert_eq!(references(&user), [Reference::Body("Lid")], "{key}");
            let base = json!({"id": 1, "name": "Base", "type": "extrude", "body_names": ["Case"]});
            let lid = json!({"id": 3, "name": "Cover", "type": "extrude", "body_names": ["Lid"]});
            assert_eq!(forward(&[base.clone(), lid.clone(), user.clone()]), None);
            let found = forward(&[base.clone(), user.clone(), lid.clone()]).unwrap();
            assert_eq!((found.user, found.maker, found.movable), (1, 2, false));
            // An earlier step that states no body name may have made a body of that name.
            let mut unnamed = base;
            unnamed.as_object_mut().unwrap().remove("body_names");
            assert_eq!(forward(&[unnamed, user, lid]), None, "{key}");
        }
    }

    #[test]
    fn a_moved_sketch_keeps_the_rollback_bar_after_the_same_steps() {
        let mut history = History {
            features: vec![
                sketch(1),
                json!({"id": 2, "type": "extrude", "sketch": 4}),
                json!({"id": 3, "type": "fillet"}),
                sketch(4),
                sketch(5),
            ],
            marker: Some(3),
            ..History::default()
        };
        history.order().unwrap();
        assert_eq!(ids(&history), [1, 4, 2, 3, 5]);
        assert_eq!(history.marker, Some(4));
    }

    #[test]
    fn a_datum_moves_only_when_it_uses_nothing_later() {
        let user = json!({"id": 1, "name": "User", "type": "extrude", "sketch": 2});
        let datum = json!({"id": 2, "name": "Datum", "type": "datum_plane", "sketch": 3});
        let found = forward(&[user.clone(), datum.clone(), sketch(3)]).unwrap();
        assert!(!found.movable);
        let mut history = History {
            features: vec![sketch(3), user, datum],
            ..History::default()
        };
        history.order().unwrap();
        assert_eq!(ids(&history), [3, 2, 1]);
    }

    fn outcome(name: &str, kind: &str) -> FeatureOutcome {
        FeatureOutcome {
            source_id: None,
            selected_face_ids: Vec::new(),
            fillet_order_evidence: None,
            blend_diagnostics: Vec::new(),
            output: Default::default(),
            name: Some(name.to_owned()),
            kind: kind.to_owned(),
            status: FeatureStatus::Mapped,
            reason: None,
            ordinal: None,
            variant: None,
            profile_unverified: false,
            body_unchecked: false,
            reapplied: false,
            final_body: false,
            inferred: None,
            stated: None,
        }
    }

    /// A mapping of `steps`, each of its own source row.
    fn mapping(steps: Vec<Value>) -> Mapping {
        let field = |step: &Value, key: &str| step[key].as_str().unwrap().to_owned();
        Mapping {
            notes: Report::default(),
            features: steps
                .iter()
                .map(|step| outcome(&field(step, "name"), &field(step, "type")))
                .collect(),
            references: History::default(),
            keep_sketches: true,
            withdrawn: Vec::new(),
            result: Ok(History {
                sources: steps
                    .iter()
                    .enumerate()
                    .map(|(row, step)| (step["id"].as_u64().unwrap(), row))
                    .collect(),
                mapped: steps.len(),
                total: steps.len(),
                next_id: 100,
                features: steps,
                ..History::default()
            }),
        }
    }

    #[test]
    fn a_shortened_history_keeps_each_sketch_before_its_user() {
        let mut mapping = mapping(vec![
            sketch(1),
            json!({"id": 2, "name": "Base", "type": "extrude", "sketch": 1}),
            json!({"id": 3, "name": "Drill", "type": "hole",
                "points": {"sketch": 5, "ids": ["p1"]}}),
            json!({"id": 4, "name": "Round", "type": "fillet"}),
            sketch(5),
            sketch(6),
        ]);
        super::super::shorten(&mut mapping, 3, "synthetic stop".to_owned());
        let history = mapping.result.as_ref().unwrap();
        assert_eq!(ids(history), [1, 2, 5, 3, 6]);
        assert_eq!(history.stop.as_deref(), Some("synthetic stop"));
        assert_eq!(history.folded_sketches(), [6]);
        assert_eq!(forward(&history.features), None);
        // The report keeps the order and the names of the source.
        let names: Vec<_> = mapping
            .features
            .iter()
            .filter_map(|row| row.name.as_deref())
            .collect();
        assert_eq!(
            names,
            ["Sketch1", "Base", "Drill", "Round", "Sketch5", "Sketch6"]
        );
        assert_eq!(mapping.features[2].status, FeatureStatus::Mapped);
        assert_eq!(mapping.features[3].status, FeatureStatus::Blocked);
    }

    #[test]
    fn a_step_goes_with_the_failed_sketch_it_uses() {
        let mut mapping = mapping(vec![
            sketch(1),
            json!({"id": 2, "name": "Base", "type": "extrude", "sketch": 1}),
            sketch(3),
            json!({"id": 4, "name": "Drill", "type": "hole",
                "points": {"sketch": 3, "ids": ["p1"]}}),
        ]);
        // A sketch written for a later step has no source row of its own.
        mapping.result.as_mut().unwrap().sources.remove(&3);
        assert!(crate::SolidCraftWriter::new().stop_replay(
            &mut mapping,
            "feature \"Sketch3\" failed: synthetic",
            &mut Report::default(),
        ));
        let history = mapping.result.as_ref().unwrap();
        assert_eq!(ids(history), [1, 2]);
        let stop = history.stop.as_deref().unwrap();
        assert!(
            stop.contains("\"Drill\"") && stop.contains("\"Sketch3\""),
            "{stop}"
        );
    }

    fn mirrored_cut() -> Vec<Value> {
        vec![
            json!({"id": 1, "name": "Base", "type": "extrude"}),
            json!({"id": 2, "name": "Cut", "type": "extrude"}),
            json!({"id": 3, "name": "Mirror", "type": "mirror", "features": ["Cut"]}),
        ]
    }

    #[test]
    fn a_mirror_repeats_the_cut_of_its_own_part() {
        let mut names = StepNames::default();
        let mut design = Vec::new();
        for _ in 0..3 {
            let mut part = mirrored_cut();
            names.keep_apart(&design, &mut part);
            design.append(&mut part);
        }
        let stated: Vec<_> = design.iter().filter_map(step_name).collect();
        assert_eq!(
            stated,
            ["Base", "Cut", "Mirror", "Base", "Cut (2)", "Mirror", "Base", "Cut (3)", "Mirror"]
        );
        let sources: Vec<_> = design.iter().flat_map(repeated).collect();
        assert_eq!(sources, ["Cut", "Cut (2)", "Cut (3)"]);
    }

    #[test]
    fn a_step_does_not_take_the_name_an_earlier_mirror_repeats() {
        let design = mirrored_cut();
        let mut part = vec![
            json!({"id": 4, "name": "Cut", "type": "extrude"}),
            json!({"id": 5, "name": "Cut (2)", "type": "extrude"}),
        ];
        StepNames::default().keep_apart(&design, &mut part);
        assert_eq!(part[0]["name"], "Cut (3)");
        assert_eq!(part[1]["name"], "Cut (2)");
    }

    #[test]
    fn steps_that_nothing_repeats_keep_a_shared_name() {
        let design = vec![json!({"id": 1, "name": "Base", "type": "extrude"})];
        let mut part = design.clone();
        StepNames::default().keep_apart(&design, &mut part);
        assert_eq!(part, design);
    }

    #[test]
    fn two_steps_that_use_each_other_end_the_history_before_them() {
        let mut mapping = mapping(vec![
            sketch(1),
            json!({"id": 2, "name": "Base", "type": "extrude", "sketch": 1}),
            json!({"id": 3, "name": "First copy", "type": "pattern", "features": ["Second copy"]}),
            json!({"id": 4, "name": "Second copy", "type": "pattern", "features": ["First copy"]}),
        ]);
        settle(&mut mapping);
        let history = mapping.result.as_ref().unwrap();
        assert_eq!(ids(history), [1, 2]);
        let stop = history.stop.as_deref().unwrap();
        assert!(
            stop.contains("\"First copy\"") && stop.contains("\"Second copy\""),
            "{stop}"
        );
        for row in &mapping.features[2..] {
            assert_eq!(row.status, FeatureStatus::Blocked);
            assert_eq!(row.reason.as_deref(), Some(stop));
        }
    }

    #[test]
    fn a_step_moved_before_the_end_of_its_part_stays_on() {
        // The bar lies before the fillet; the sketch after it is used by the extrude.
        let mut mapping = mapping(vec![
            sketch(1),
            json!({"id": 2, "name": "Base", "type": "extrude", "sketch": 4}),
            json!({"id": 3, "name": "Round", "type": "fillet"}),
            sketch(4),
            json!({"id": 5, "name": "Late", "type": "fillet"}),
        ]);
        let history = mapping.result.as_mut().unwrap();
        // A sketch kept without a step of its own has no row.
        history.features.push(sketch(6));
        history.marker = Some(2);
        history.end_row = Some(2);
        settle(&mut mapping);
        mapping.switch_off_past_end();
        let history = mapping.result.as_ref().unwrap();
        assert_eq!(ids(history), [1, 4, 2, 3, 5, 6]);
        let off: Vec<bool> = history
            .features
            .iter()
            .map(|step| step.get("suppressed") == Some(&json!(true)))
            .collect();
        assert_eq!(off, [false, false, false, true, true, false]);
        let rows: Vec<_> = mapping.features.iter().map(|row| row.status).collect();
        use FeatureStatus::{Mapped, NotNeeded};
        assert_eq!(rows, [Mapped, Mapped, NotNeeded, Mapped, NotNeeded]);
        assert_eq!((history.rebuilt(), history.needing()), (3, 3));
    }
}
