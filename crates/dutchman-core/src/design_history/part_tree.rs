//! The objects of a FreeCAD Part document as one history.
//!
//! A Part document is a tree: a Boolean names the objects it takes, each object keeps its own
//! shape, and the design lists them all in one group that states no order. A history is a line of
//! steps in which a Boolean changes its target body and uses up its tools. This module arranges
//! the tree as such a line before the rows are written:
//!
//! - An object comes after the objects it uses. The objects a refused one does not touch come
//!   first, so only the refused object and what depends on it stop.
//! - A Boolean's result is the body of the object at the bottom of its target, so an operand
//!   resolves to that body. An object needed again later is kept as a tool, or copied when a
//!   Boolean would change it.
//! - A placement of a result, and a box or a torus turned off the axes SolidCraft builds it on,
//!   becomes a move after the step. Every size stays on the step the file states it on.
//! - An object that is hidden and that nothing shown uses builds no body. A shown object without
//!   a shape is refused, so that its row and its reason stay.
//! - A compound is written as a join. Unless its objects are shown to be apart ([`apart`]), the
//!   join is marked, and the writer keeps it only when a check compares it with the source.
//!
//! Only what the design states is read. A design that is not such a group is left alone.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

mod apart;

use super::json::{kind, member, payload, rows, text, vector, xyz};
use super::{datum, ops, parameters, sketch, timeline, Plan};
use crate::assembly::strings;

/// How many objects a document may hold before its tree is left as the design lists it.
const MAX_MEMBERS: usize = 20_000;

/// How close (as a cosine) an axis must be to a model axis to lie along it, as in the
/// SolidCraft writer's boxes and tori.
const ALONG_AXIS: f64 = 1.0 - 1e-9;

/// How far a stated frame may be from a rigid one.
const RIGID: f64 = 1e-9;

/// One row the tree adds beside the rows of the design's own features.
pub(super) struct Step {
    pub id: String,
    pub name: String,
    pub definition: Value,
    pub dependencies: Vec<String>,
}

/// How one object is written.
#[derive(Default)]
pub(super) struct Steps {
    pub before: Vec<Step>,
    /// The object's own row, when the tree resolves its operands.
    pub operation: Option<(Value, Vec<String>)>,
    pub after: Vec<Step>,
    /// The object only holds one other object, so it needs no row.
    pub grouped: bool,
}

/// A Part document arranged as one history.
pub(super) struct Tree {
    /// The design with its group in the order of the history.
    pub design: Value,
    /// Why each object the tree stops at is refused, by feature id.
    pub refusals: BTreeMap<String, String>,
    pub steps: BTreeMap<String, Steps>,
    /// The bodies each body-making row makes, by row id.
    pub outputs: BTreeMap<String, Vec<String>>,
    /// The result rows of the bodies that a later step uses up.
    pub results: Vec<Value>,
    /// The names of the hidden objects nothing shown uses.
    pub unused: Vec<String>,
    /// The names of the compounds whose objects are not shown to be apart.
    pub joined: Vec<String>,
    /// The rows that join them.
    pub unproven: BTreeSet<String>,
}

/// A Boolean and the objects it takes, its target first when the file names one.
struct Boolean<'a> {
    op: &'static str,
    shapes: Vec<&'a str>,
    /// It holds its objects side by side, and does not fuse them.
    compound: bool,
}

/// What an object is to the history.
enum Role<'a> {
    /// It makes a body of its own.
    Solid,
    /// It combines the results of other objects.
    Boolean(Boolean<'a>),
    /// It builds no body: a sketch, a spreadsheet, or a datum.
    Aside,
    /// The tree does not know what it does to the bodies.
    Other,
}

/// A rigid motion as the fields of a move.
#[derive(Clone)]
struct Motion {
    translation: Value,
    rotation: Option<Value>,
}

/// One body of the history, from the row that makes it to the last step that changes it.
struct Body {
    /// The row that makes it.
    row: String,
    /// Its own id, before the history says which final body it becomes.
    local: String,
    copied: bool,
    /// The final body it becomes.
    shown: Option<String>,
}

/// A step whose bodies are known by index, until the whole history says what each becomes.
enum Work {
    Copy {
        from: usize,
    },
    Combine {
        target: usize,
        /// Each tool, and whether a later step still needs it.
        tools: Vec<(usize, bool)>,
        op: &'static str,
        /// It stands for a compound whose objects are not shown to be apart.
        unproven: bool,
    },
    Move {
        body: usize,
        motion: Motion,
    },
}

struct Draft<'a> {
    owner: &'a str,
    id: String,
    name: String,
    uses: Vec<&'a str>,
    work: Work,
}

impl Tree {
    /// Arranges the objects of a FreeCAD Part document. `None` leaves the design as it is.
    pub(super) fn read(ir: &CadIr, design: &Value) -> Option<Self> {
        ir.native.namespace("fcstd")?;
        let bodies: BTreeSet<&str> = ir
            .geometry
            .bodies
            .iter()
            .map(|body| body.id.as_str())
            .collect();
        Self::arrange(design, &bodies, || {
            let native = serde_json::to_value(&ir.native).unwrap_or_default();
            let document = json!({ "native": native });
            let hidden: BTreeSet<String> = crate::hidden::hidden_objects(&document)
                .into_iter()
                .map(str::to_owned)
                .collect();
            hidden
        })
    }

    /// Arranges the objects of `design`, whose converted bodies are `bodies`. `hidden` names
    /// the objects of the file that it hides.
    fn arrange(
        design: &Value,
        bodies: &BTreeSet<&str>,
        hidden: impl FnOnce() -> BTreeSet<String>,
    ) -> Option<Self> {
        let scopes: Vec<&Value> = rows(design, "scopes").collect();
        let [scope] = scopes.as_slice() else {
            return None;
        };
        let [root] = scope.get("roots")?.as_array()?.as_slice() else {
            return None;
        };
        let root = root.as_str()?;
        let members = group_members(design, root)?;
        let all: BTreeSet<&str> = members.iter().copied().collect();
        if members.len() > MAX_MEMBERS || all.len() != members.len() {
            return None;
        }
        let mut features: BTreeMap<&str, &Value> = rows(design, "features")
            .filter_map(|feature| Some((text(feature, "id")?, feature)))
            .collect();
        features.retain(|id, _| all.contains(id));
        if features.len() != all.len() || !is_part_document(&features) {
            return None;
        }

        // The body each object ended as, and which of them the conversion carries.
        let mut own: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for state in rows(scope, "current") {
            let after = state.get("at").filter(|at| kind(at) == Some("after"));
            if let Some(("feature", id)) = after.and_then(|at| member(payload(at))) {
                own.entry(id)
                    .or_default()
                    .extend(rows(state, "bodies").filter_map(Value::as_str));
            }
        }
        let shown: BTreeMap<&str, &str> = own
            .iter()
            .filter(|(id, _)| all.contains(*id))
            .filter_map(|(id, held)| {
                let body = held.iter().find(|body| bodies.contains(*body))?;
                Some((*id, *body))
            })
            .collect();
        if shown.is_empty() {
            return None;
        }

        // What each object is, and what stops it on its own account.
        let mut faults: BTreeMap<&str, String> = BTreeMap::new();
        let mut roles: BTreeMap<&str, Role<'_>> = BTreeMap::new();
        for (id, feature) in &features {
            let role = role(feature, &all).unwrap_or_else(|reason| {
                faults.insert(id, reason);
                Role::Other
            });
            if !matches!(role, Role::Aside) && own.get(id).is_some_and(|held| held.len() > 1) {
                faults.insert(
                    id,
                    "its result is several bodies, which is not supported yet".to_owned(),
                );
            }
            roles.insert(id, role);
        }
        // An object the file shows and holds no shape for did not compute in the source. It is
        // no unused object: it keeps its row, and nothing is built in its place.
        let hidden = hidden();
        let mut shapeless: Vec<&str> = Vec::new();
        for (id, feature) in &features {
            let concealed =
                text(feature, "native_ref").is_some_and(|object| hidden.contains(object));
            if concealed || shown.contains_key(id) || matches!(roles.get(id), Some(Role::Aside)) {
                continue;
            }
            shapeless.push(*id);
            faults.entry(*id).or_insert_with(|| {
                "the file shows it but holds no shape for it, as when it fails to compute"
                    .to_owned()
            });
        }
        let inputs = inputs(design, &features);
        let (topological, looped) = sorted(&members, &inputs, &BTreeMap::new());
        for id in &looped {
            faults.insert(
                id,
                "the objects it uses lead back to a loop, which is not supported yet".to_owned(),
            );
        }

        // Restate each step in the order of the history, then try the ones that stand alone.
        let mut arranged = design.clone();
        let mut motions: BTreeMap<&str, Vec<Motion>> = BTreeMap::new();
        for feature in arranged
            .get_mut("features")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            let id = text(feature, "id").and_then(|id| all.get(id).copied());
            let Some(id) = id.filter(|id| !faults.contains_key(id)) else {
                continue;
            };
            if !matches!(roles.get(id), Some(Role::Solid | Role::Boolean(_))) {
                continue;
            }
            match restate(feature) {
                Ok(moves) => {
                    motions.insert(id, moves);
                }
                Err(reason) => {
                    faults.insert(id, reason);
                }
            }
        }
        let order: Vec<&str> = topological.iter().chain(&looped).copied().collect();
        set_members(&mut arranged, root, &order);
        let stopped = stopped_alone(&arranged, &order, &roles, &mut faults)?;

        // An object that takes a refused one is refused with it.
        let mut healthy: BTreeSet<&str> = BTreeSet::new();
        for id in &topological {
            if faults.contains_key(id) || stopped.contains(id) {
                continue;
            }
            match roles.get(id) {
                Some(Role::Solid | Role::Aside) => {
                    healthy.insert(id);
                }
                Some(Role::Boolean(boolean)) => {
                    // A sketch or a datum has no body to combine.
                    let flat = boolean
                        .shapes
                        .iter()
                        .find(|shape| matches!(roles.get(*shape), Some(Role::Aside)));
                    let broken = boolean
                        .shapes
                        .iter()
                        .find(|shape| !healthy.contains(*shape));
                    match flat.or(broken) {
                        None => {
                            healthy.insert(id);
                        }
                        Some(shape) if flat.is_some() => {
                            let name = name_of(&features, shape);
                            faults.insert(
                                id,
                                format!("it uses {name}, which makes no solid, and that is not supported yet"),
                            );
                        }
                        Some(shape) => {
                            let name = name_of(&features, shape);
                            faults.insert(
                                id,
                                format!("it uses {name}, which is not supported yet as an editable step"),
                            );
                        }
                    }
                }
                Some(Role::Other) | None => {}
            }
        }

        // What the shown objects need, and which of those steps end in a shown body.
        let aside = |id: &str| matches!(roles.get(id), Some(Role::Aside));
        let mut needed: BTreeSet<&str> = BTreeSet::new();
        let mut open: Vec<&str> = shown.keys().copied().filter(|id| !aside(id)).collect();
        open.extend(&shapeless);
        while let Some(id) = open.pop() {
            if !needed.insert(id) {
                continue;
            }
            match roles.get(id) {
                Some(Role::Boolean(boolean)) => open.extend(&boolean.shapes),
                // A rebuilt solid carries its resolved frame, so it reads no other body.
                Some(Role::Solid) if healthy.contains(id) => {}
                _ => open.extend(
                    inputs
                        .get(id)
                        .into_iter()
                        .flatten()
                        .copied()
                        .filter(|id| !aside(id)),
                ),
            }
        }
        let mut live: BTreeSet<&str> = BTreeSet::new();
        for id in topological.iter().rev() {
            if !healthy.contains(id) || aside(id) || !(shown.contains_key(id) || live.contains(id))
            {
                continue;
            }
            live.insert(id);
            if let Some(Role::Boolean(boolean)) = roles.get(id) {
                live.extend(&boolean.shapes);
            }
        }

        // Which compounds hold objects that may touch or overlap.
        let binder = parameters::Binder::new(design);
        let mut bounds: BTreeMap<&str, apart::Bounds> = BTreeMap::new();
        let mut unproven: BTreeSet<&str> = BTreeSet::new();
        for id in &topological {
            let Some(feature) = features.get(id) else {
                continue;
            };
            let held = match roles.get(id) {
                Some(Role::Solid) => apart::solid(feature, &binder),
                Some(Role::Boolean(boolean)) => {
                    if boolean.compound
                        && boolean.shapes.len() > 1
                        && !apart::all_apart(&boolean.shapes, &bounds)
                    {
                        unproven.insert(*id);
                    }
                    apart::combined(boolean.op, &boolean.shapes, &bounds)
                }
                _ => None,
            };
            if let Some(held) = held.and_then(|held| apart::after_placement(held, feature)) {
                bounds.insert(*id, held);
            }
        }

        // The steps that end in a shown body come first, then the rest that rebuild, then the
        // refused ones. An object without a body comes with the first step that uses it.
        let mut ranks: BTreeMap<&str, u8> = features
            .keys()
            .map(|id| {
                let rank = match (healthy.contains(id), aside(id)) {
                    (true, true) => 2,
                    (true, false) if live.contains(id) => 0,
                    (true, false) => 1,
                    (false, _) => 3,
                };
                (*id, rank)
            })
            .collect();
        for id in topological.iter().rev() {
            let Some(rank) = ranks
                .get(id)
                .copied()
                .filter(|_| aside(id) || needed.contains(id))
            else {
                continue;
            };
            for input in inputs.get(id).into_iter().flatten() {
                if aside(input) && healthy.contains(input) {
                    if let Some(held) = ranks.get_mut(input) {
                        *held = rank.min(*held);
                    }
                }
            }
        }
        let kept: Vec<&str> = members
            .iter()
            .copied()
            .filter(|id| aside(id) || needed.contains(id))
            .collect();
        let used: BTreeMap<&str, BTreeSet<&str>> = kept
            .iter()
            .map(|id| {
                let held = inputs.get(id).into_iter().flatten().copied();
                let held = held.filter(|input| aside(input) || needed.contains(input));
                // A step that rebuilds without a refused object read only its resolved frame.
                let held = held.filter(|input| !healthy.contains(id) || healthy.contains(input));
                (*id, held.collect())
            })
            .collect();
        let (mut order, looped) = sorted(&kept, &used, &ranks);
        order.extend(looped);
        set_members(&mut arranged, root, &order);

        let mut tree = Self {
            design: arranged,
            refusals: BTreeMap::new(),
            steps: BTreeMap::new(),
            outputs: BTreeMap::new(),
            results: Vec::new(),
            joined: Vec::new(),
            unproven: BTreeSet::new(),
            unused: members
                .iter()
                .filter(|id| !aside(id) && !needed.contains(*id))
                .map(|id| name_of(&features, id))
                .collect(),
        };
        let order: Vec<&str> = order
            .into_iter()
            .filter(|id| healthy.contains(id) && !aside(id))
            .collect();
        tree.write(&order, &features, &roles, &motions, &own, &shown, &unproven);
        tree.refusals = faults
            .into_iter()
            .map(|(id, reason)| (id.to_owned(), reason))
            .collect();
        Some(tree)
    }

    /// Follows each body through the history in `order`, and writes the steps.
    #[allow(clippy::too_many_arguments)]
    fn write<'a>(
        &mut self,
        order: &[&'a str],
        features: &BTreeMap<&'a str, &'a Value>,
        roles: &BTreeMap<&'a str, Role<'a>>,
        motions: &BTreeMap<&'a str, Vec<Motion>>,
        own: &BTreeMap<&'a str, Vec<&'a str>>,
        shown: &BTreeMap<&'a str, &'a str>,
        unproven: &BTreeSet<&'a str>,
    ) {
        // How often each result is still needed. A shown one is needed once more, at the end.
        let mut left: BTreeMap<&str, usize> = BTreeMap::new();
        for id in order {
            if shown.contains_key(id) {
                *left.entry(id).or_default() += 1;
            }
            if let Some(Role::Boolean(boolean)) = roles.get(id) {
                for shape in &boolean.shapes {
                    *left.entry(shape).or_default() += 1;
                }
            }
        }
        let mut bodies: Vec<Body> = Vec::new();
        let mut now: BTreeMap<&str, usize> = BTreeMap::new();
        let mut drafts: Vec<Draft<'a>> = Vec::new();
        // An object that only holds another has no row: whoever names it names that one.
        let mut stands: BTreeMap<&str, &'a str> = BTreeMap::new();
        for id in order.iter().copied() {
            let name = name_of(features, id);
            let steps = self.steps.entry(id.to_owned()).or_default();
            let body = match roles.get(id) {
                Some(Role::Boolean(boolean)) => {
                    for shape in &boolean.shapes {
                        if let Some(count) = left.get_mut(shape) {
                            *count = count.saturating_sub(1);
                        }
                    }
                    let again = |shape: &str| left.get(shape).is_some_and(|count| *count > 0);
                    // A join or an intersection may change any of its objects: one that nothing
                    // else needs saves a copy.
                    let target = if boolean.op == "cut" {
                        0
                    } else {
                        boolean
                            .shapes
                            .iter()
                            .position(|shape| !again(shape))
                            .unwrap_or(0)
                    };
                    let Some(base) = boolean.shapes.get(target).copied() else {
                        continue;
                    };
                    let Some(mut body) = now.get(base).copied() else {
                        continue;
                    };
                    if again(base) {
                        let row = format!("{id}/copy/{}", key(base));
                        bodies.push(Body {
                            local: format!("{row}/body"),
                            row: row.clone(),
                            copied: true,
                            shown: None,
                        });
                        drafts.push(Draft {
                            owner: id,
                            id: row,
                            name: format!("{} copy", name_of(features, base)),
                            uses: vec![stands.get(base).copied().unwrap_or(base)],
                            work: Work::Copy { from: body },
                        });
                        body = bodies.len().saturating_sub(1);
                    }
                    let tools: Vec<(usize, bool)> = boolean
                        .shapes
                        .iter()
                        .enumerate()
                        .filter(|(place, _)| *place != target)
                        .filter_map(|(_, shape)| Some((now.get(shape).copied()?, again(shape))))
                        .collect();
                    if tools.is_empty() {
                        steps.grouped = true;
                        stands.insert(id, stands.get(base).copied().unwrap_or(base));
                    } else {
                        let unproven = unproven.contains(id);
                        if unproven {
                            self.joined.push(name.clone());
                        }
                        drafts.push(Draft {
                            owner: id,
                            id: id.to_owned(),
                            name: name.clone(),
                            uses: boolean
                                .shapes
                                .iter()
                                .map(|shape| stands.get(shape).copied().unwrap_or(*shape))
                                .collect(),
                            work: Work::Combine {
                                target: body,
                                tools,
                                op: boolean.op,
                                unproven,
                            },
                        });
                    }
                    body
                }
                _ => {
                    bodies.push(Body {
                        local: own
                            .get(id)
                            .and_then(|held| held.first())
                            .map_or_else(|| format!("{id}/body"), |body| (*body).to_owned()),
                        row: id.to_owned(),
                        copied: false,
                        shown: None,
                    });
                    bodies.len().saturating_sub(1)
                }
            };
            for (index, motion) in motions.get(id).into_iter().flatten().enumerate() {
                drafts.push(Draft {
                    owner: id,
                    id: format!("{id}/placement/{}", index.saturating_add(1)),
                    name: format!("{name} placement"),
                    uses: vec![stands.get(id).copied().unwrap_or(id)],
                    work: Work::Move {
                        body,
                        motion: motion.clone(),
                    },
                });
            }
            now.insert(id, body);
        }
        for (id, body) in &now {
            if let (Some(last), Some(body)) = (shown.get(id), bodies.get_mut(*body)) {
                body.shown = Some((*last).to_owned());
            }
        }
        for body in &bodies {
            let made = match &body.shown {
                Some(last) => vec![last.clone()],
                None if body.copied => vec![body.local.clone()],
                None => {
                    self.results
                        .push(json!({"id": format!("design-result:{}", body.row),
                        "output_of": body.row,
                        "members": [{"kind": "body", "id": body.local}]}));
                    Vec::new()
                }
            };
            self.outputs.insert(body.row.clone(), made);
        }
        for draft in drafts {
            self.finish(draft, &bodies);
        }
    }

    /// Writes one step, now that every body's identity is known.
    fn finish(&mut self, draft: Draft<'_>, bodies: &[Body]) {
        let Draft {
            owner,
            id,
            name,
            uses,
            work,
        } = draft;
        let dependencies: Vec<String> = uses.into_iter().map(str::to_owned).collect();
        let steps = self.steps.entry(owner.to_owned()).or_default();
        match work {
            Work::Copy { from } => steps.before.push(Step {
                id,
                name,
                definition: moved(&selection(&[from], bodies), &Motion::still(), true),
                dependencies,
            }),
            Work::Move { body, motion } => steps.after.push(Step {
                id,
                name,
                definition: moved(&selection(&[body], bodies), &motion, false),
                dependencies,
            }),
            Work::Combine {
                target,
                tools,
                op,
                unproven,
            } => {
                // One step keeps all of its tools or none, and names them all in one way.
                let mut sets: BTreeMap<(bool, bool), Vec<usize>> = BTreeMap::new();
                for (tool, again) in tools {
                    let named = bodies.get(tool).is_some_and(Body::named);
                    sets.entry((again, named)).or_default().push(tool);
                }
                let last = sets.len().saturating_sub(1);
                for (index, ((again, _), tools)) in sets.into_iter().enumerate() {
                    let definition = json!({"kind": "combine", "value": {
                        "operands": {"target": selection(&[target], bodies),
                            "tools": selection(&tools, bodies)},
                        "op": op, "keep_tools": again}});
                    if unproven {
                        self.unproven.insert(if index == last {
                            id.clone()
                        } else {
                            format!("{id}/part/{}", index.saturating_add(1))
                        });
                    }
                    if index == last {
                        steps.operation = Some((definition, dependencies.clone()));
                    } else {
                        let part = index.saturating_add(1);
                        steps.before.push(Step {
                            id: format!("{id}/part/{part}"),
                            name: format!("{name} part {part}"),
                            definition,
                            dependencies: dependencies.clone(),
                        });
                    }
                }
            }
        }
    }
}

impl Body {
    /// Whether later steps name it by a body id, not by the step that made it.
    fn named(&self) -> bool {
        self.copied || self.shown.is_some()
    }
}

impl Motion {
    fn still() -> Self {
        Self {
            translation: xyz([0.0; 3]),
            rotation: None,
        }
    }
}

/// The bodies a step names. All of them are named in the same way.
fn selection(picked: &[usize], bodies: &[Body]) -> Value {
    let picked: Vec<&Body> = picked.iter().filter_map(|body| bodies.get(*body)).collect();
    if picked.iter().all(|body| body.named()) {
        let ids: Vec<&String> = picked
            .iter()
            .map(|body| body.shown.as_ref().unwrap_or(&body.local))
            .collect();
        json!({"kind": "bodies", "value": ids})
    } else {
        let made: Vec<Value> = picked
            .iter()
            .map(|body| json!({"feature": body.row, "local_id": body.local}))
            .collect();
        json!({"kind": "generated", "value": {"bodies": made}})
    }
}

fn moved(bodies: &Value, motion: &Motion, copy: bool) -> Value {
    let mut value =
        json!({"bodies": bodies, "copies": u64::from(copy), "translation": motion.translation});
    if let (Some(rotation), Some(fields)) = (&motion.rotation, value.as_object_mut()) {
        fields.insert("rotation".to_owned(), rotation.clone());
    }
    json!({"kind": "move_body", "value": value})
}

/// The members of the design's one root when it is a group of features.
fn group_members<'a>(design: &'a Value, root: &str) -> Option<Vec<&'a str>> {
    let group = rows(design, "containers").find(|row| text(payload(row), "id") == Some(root))?;
    if kind(group) != Some("unordered") || text(payload(group), "kind") != Some("group") {
        return None;
    }
    rows(payload(group), "members")
        .map(|entry| match member(entry) {
            Some(("feature", id)) => Some(id),
            _ => None,
        })
        .collect()
}

fn set_members(design: &mut Value, root: &str, order: &[&str]) {
    let group = design
        .get_mut("containers")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .filter_map(|row| row.get_mut("value"))
        .find(|group| text(group, "id") == Some(root))
        .and_then(Value::as_object_mut);
    if let Some(group) = group {
        let members: Vec<Value> = order
            .iter()
            .map(|id| json!({"kind": "feature", "value": id}))
            .collect();
        group.insert("members".to_owned(), Value::Array(members));
    }
}

fn operation(feature: &Value) -> &Value {
    feature
        .pointer("/definition/operation")
        .unwrap_or(&Value::Null)
}

fn makes_a_body(operation: &Value) -> bool {
    operation
        .pointer("/value/output/boolean/kind")
        .and_then(Value::as_str)
        == Some("new_body")
}

/// Whether the group is a tree of Part objects. Primitives alone need no order, and the objects
/// of an assembly are placed, not combined.
fn is_part_document(features: &BTreeMap<&str, &Value>) -> bool {
    let mut combines = false;
    for feature in features.values() {
        let operation = operation(feature);
        match kind(operation) {
            Some("place" | "place_set" | "joint" | "rigid_group") => return false,
            Some("combine") => combines = true,
            Some("extrude" | "revolve") => combines |= makes_a_body(operation),
            _ => {}
        }
    }
    combines
}

fn role<'a>(feature: &'a Value, members: &BTreeSet<&str>) -> Result<Role<'a>, String> {
    let operation = operation(feature);
    if timeline::independent_group_feature(feature) || kind(operation) == Some("datum") {
        return Ok(Role::Aside);
    }
    if feature.get("driven_by").is_some() {
        return Err("it states a driving feature, which is not projected yet".to_owned());
    }
    match super::suppressed(feature)? {
        Some(true) if kind(operation) == Some("combine") || makes_a_body(operation) => {
            return Err("it is suppressed in the source".to_owned())
        }
        _ => {}
    }
    if kind(operation) == Some("combine") {
        return boolean(feature, members).map(Role::Boolean);
    }
    // The design states a primitive whole but for a skew, which it has no field for.
    if kind(operation) == Some("primitive") && feature.get("unstated").is_some() {
        return Err("it is skewed, and the reader does not state a skewed solid yet".to_owned());
    }
    Ok(if makes_a_body(operation) {
        Role::Solid
    } else {
        Role::Other
    })
}

/// The objects a Boolean or a compound takes, when the design states every one of them.
fn boolean<'a>(feature: &'a Value, members: &BTreeSet<&str>) -> Result<Boolean<'a>, String> {
    let operation = operation(feature);
    let value = payload(operation);
    if feature.get("unstated").is_some() {
        return Err("the reader does not state every object it uses yet".to_owned());
    }
    ops::refuse_stated(
        value,
        &["target", "tools", "op", "tools_after"],
        &[
            ("new_component", "a component for its result"),
            ("native_options", "options of its own"),
            ("source_settings", "options of its own"),
        ],
    )?;
    if text(value, "tools_after") != Some("kept") {
        return Err("what happens to its objects is not supported yet".to_owned());
    }
    let stated = value.get("op").and_then(kind);
    let op = match stated {
        // A compound holds its objects side by side in one body, as a join of objects that do
        // not touch does. The writer compares the result with the original.
        Some("join" | "compound") => "join",
        Some("cut") => "cut",
        Some("intersect") => "intersect",
        _ => return Err("its Boolean operation is not supported yet".to_owned()),
    };
    let mut shapes = Vec::new();
    for key in ["target", "tools"] {
        if let Some(selection) = value.get(key) {
            operands(selection, members, &mut shapes)?;
        }
    }
    if op == "cut" && (value.get("target").is_none() || shapes.len() < 2) {
        return Err("its base or its tool is not stated".to_owned());
    }
    if shapes.is_empty() {
        return Err("it states no objects".to_owned());
    }
    if shapes.iter().collect::<BTreeSet<_>>().len() != shapes.len() {
        return Err("it uses one object twice, which is not supported yet".to_owned());
    }
    if op == "intersect" && shapes.len() > 2 {
        return Err(
            "the reader does not state yet whether it keeps what all of its objects share or what the first shares with any other"
                .to_owned(),
        );
    }
    Ok(Boolean {
        op,
        shapes,
        compound: stated == Some("compound"),
    })
}

fn operands<'a>(
    selection: &'a Value,
    members: &BTreeSet<&str>,
    out: &mut Vec<&'a str>,
) -> Result<(), String> {
    let refusal = "one of its objects is not stated as the result of an object in this document, which is not supported yet";
    if !matches!(
        selection.pointer("/at/kind").and_then(Value::as_str),
        Some("current" | "input")
    ) || selection.pointer("/picks/kind").and_then(Value::as_str) != Some("named")
    {
        return Err(refusal.to_owned());
    }
    for pick in rows(selection.get("picks").unwrap_or(&Value::Null), "value") {
        let shape = pick
            .get("target")
            .filter(|target| kind(target) == Some("feature_result"))
            .filter(|_| pick.as_object().is_some_and(|fields| fields.len() == 1))
            .and_then(|target| payload(target).as_str())
            .filter(|id| members.contains(id))
            .ok_or(refusal)?;
        out.push(shape);
    }
    Ok(())
}

/// The members each member names: directly, or through a sketch or a curve of one.
fn inputs<'a>(
    design: &'a Value,
    features: &BTreeMap<&'a str, &'a Value>,
) -> BTreeMap<&'a str, BTreeSet<&'a str>> {
    let mut carriers: BTreeMap<&str, &str> = BTreeMap::new();
    let mut planes: BTreeMap<&str, &Value> = BTreeMap::new();
    for sketch in rows(design, "sketches") {
        let Some(id) = text(sketch, "id") else {
            continue;
        };
        if let Some(owner) = text(sketch, "owner").filter(|owner| features.contains_key(owner)) {
            carriers.insert(id, owner);
        }
        if let Some(plane) = sketch.get("plane") {
            planes.insert(id, plane);
        }
    }
    for (id, feature) in features {
        if let Some(sketch) = super::sketch_of(feature) {
            carriers.insert(sketch, id);
        }
    }
    for entity in rows(design, "sketch_entities") {
        if let (Some(id), Some(sketch)) = (text(entity, "id"), text(entity, "sketch")) {
            if let Some(carrier) = carriers.get(sketch).copied() {
                carriers.insert(id, carrier);
            }
        }
    }
    features
        .iter()
        .map(|(id, feature)| {
            let mut named = Vec::new();
            strings(feature, &mut named);
            if let Some(plane) = super::sketch_of(feature).and_then(|sketch| planes.get(sketch)) {
                strings(plane, &mut named);
            }
            let held = named
                .into_iter()
                .filter_map(|name| {
                    features
                        .get_key_value(name)
                        .map(|(member, _)| *member)
                        .or_else(|| carriers.get(name).copied())
                })
                .filter(|input| input != id)
                .collect();
            (*id, held)
        })
        .collect()
}

/// `members` with each one after its inputs, the lowest rank first and the listed order within
/// a rank, and the members left over because their inputs form a loop.
fn sorted<'a>(
    members: &[&'a str],
    inputs: &BTreeMap<&'a str, BTreeSet<&'a str>>,
    ranks: &BTreeMap<&'a str, u8>,
) -> (Vec<&'a str>, Vec<&'a str>) {
    let place: BTreeMap<&str, (u8, usize)> = members
        .iter()
        .enumerate()
        .map(|(index, id)| (*id, (ranks.get(id).copied().unwrap_or(0), index)))
        .collect();
    let mut users: BTreeMap<&str, Vec<&'a str>> = BTreeMap::new();
    let mut waiting: BTreeMap<&str, usize> = BTreeMap::new();
    for id in members {
        for input in inputs.get(id).into_iter().flatten() {
            if place.contains_key(input) {
                users.entry(input).or_default().push(id);
                *waiting.entry(id).or_default() += 1;
            }
        }
    }
    let ready_at = |id: &'a str| place.get(id).map(|(rank, index)| (*rank, *index, id));
    let mut ready: BTreeSet<(u8, usize, &'a str)> = members
        .iter()
        .copied()
        .filter(|id| !waiting.contains_key(id))
        .filter_map(ready_at)
        .collect();
    let mut order: Vec<&'a str> = Vec::with_capacity(members.len());
    while let Some((_, _, id)) = ready.pop_first() {
        order.push(id);
        for user in users.get(id).into_iter().flatten().copied() {
            if let Some(count) = waiting.get_mut(user) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    ready.extend(ready_at(user));
                }
            }
        }
    }
    let done: BTreeSet<&str> = order.iter().copied().collect();
    let looped = members
        .iter()
        .copied()
        .filter(|id| !done.contains(id))
        .collect();
    (order, looped)
}

/// The objects the projection refuses wherever they stand, so the history can put them last.
/// Their own rows give the reason. A solid the writer cannot build gets its reason here.
fn stopped_alone<'a>(
    design: &Value,
    order: &[&'a str],
    roles: &BTreeMap<&'a str, Role<'a>>,
    faults: &mut BTreeMap<&'a str, String>,
) -> Option<BTreeSet<&'a str>> {
    let plan = Plan::new(design).ok()?;
    let sketches = sketch::Sketches::new(design);
    let binder = parameters::Binder::new(design);
    let mut stopped = BTreeSet::new();
    for id in order.iter().copied() {
        let Some(feature) = plan.features.get(id).filter(|_| !faults.contains_key(id)) else {
            continue;
        };
        let operation = operation(feature);
        let builds = match roles.get(id) {
            Some(Role::Aside) => match kind(operation) {
                Some("datum") => datum::project_in(feature, &plan).is_ok(),
                Some("sketch") => {
                    super::sketch_of(feature).is_some_and(|sketch| sketches.build(sketch).is_ok())
                }
                _ => true,
            },
            Some(Role::Solid) => {
                if let Some(reason) = part_turn(operation, &binder) {
                    faults.insert(id, reason);
                    continue;
                }
                super::unsupported_envelope(feature).is_none()
                    && ops::project(
                        &ops::without_no_effect_options(operation).0,
                        id,
                        &plan,
                        &sketches,
                        &binder,
                    )
                    .is_ok()
            }
            Some(Role::Boolean(_)) => true,
            Some(Role::Other) | None => false,
        };
        if !builds {
            stopped.insert(id);
        }
    }
    Some(stopped)
}

/// SolidCraft's cylinders and cones turn all the way around.
fn part_turn(operation: &Value, binder: &parameters::Binder<'_>) -> Option<String> {
    let shape = operation.pointer("/value/shape")?;
    let label = kind(shape).filter(|label| matches!(*label, "cylinder" | "cone"))?;
    let angle = binder.number(payload(shape).get("angle")?).ok()?;
    ((angle.abs() - std::f64::consts::TAU).abs() > RIGID)
        .then(|| format!("a {label} that turns through part of a circle is not supported yet"))
}

/// Restates a step for its place in the history: its sketch is an input, and a placement that
/// its own row cannot carry is taken off and returned as the motions after it.
fn restate(feature: &mut Value) -> Result<Vec<Motion>, String> {
    let mut motions = Vec::new();
    if let Some(operation) = feature.pointer_mut("/definition/operation") {
        let label = kind(operation).unwrap_or_default().to_owned();
        if let Some(value) = operation.get_mut("value") {
            match label.as_str() {
                "extrude" | "revolve" => {
                    read_sketches_as_inputs(value);
                    // FreeCAD fills one level of holes with this setting and fails on a deeper
                    // one, so a shape it made has the holes an alternate nesting gives.
                    if text(value, "loops") == Some("one_level") {
                        if let Some(fields) = value.as_object_mut() {
                            fields.insert("loops".to_owned(), json!("alternate"));
                        }
                    }
                }
                "primitive" if needs_a_turn(value) => {
                    if let Some(placement) = value.get("placement") {
                        motions.extend(motion(placement)?);
                    }
                    if let Some(fields) = value.as_object_mut() {
                        fields.remove("placement");
                    }
                }
                _ => {}
            }
        }
    }
    if let Some(placement) = feature.get("placement") {
        motions.extend(motion(placement)?);
        if let Some(fields) = feature.as_object_mut() {
            fields.remove("placement");
        }
    }
    Ok(motions)
}

/// The design reads a Part object's sketch in the document's current state. In the history that
/// sketch stands before the object, so the same sketch is its input.
fn read_sketches_as_inputs(value: &mut Value) {
    match value {
        Value::Array(values) => values.iter_mut().for_each(read_sketches_as_inputs),
        Value::Object(fields) => {
            let sketches = fields.get("picks").is_some_and(|picks| {
                kind(picks) == Some("named")
                    && rows(picks, "value").all(|pick| {
                        pick.pointer("/target/kind")
                            .and_then(Value::as_str)
                            .is_some_and(|kind| kind.starts_with("sketch"))
                    })
            });
            if sketches && fields.get("at").and_then(kind) == Some("current") {
                fields.insert("at".to_owned(), json!({"kind": "input"}));
                return;
            }
            fields.values_mut().for_each(read_sketches_as_inputs);
        }
        _ => {}
    }
}

/// Whether a primitive stands on axes SolidCraft does not build it on: a box off the model axes,
/// or a torus about an axis other than Z.
fn needs_a_turn(value: &Value) -> bool {
    let axis = |key: &str| {
        value
            .pointer(&format!("/placement/resolved/{key}"))
            .and_then(vector)
    };
    match value.get("shape").and_then(kind) {
        Some("box") => ["x_axis", "y_axis", "z_axis"]
            .into_iter()
            .filter_map(axis)
            .any(|axis| axis.iter().all(|part| part.abs() < ALONG_AXIS)),
        Some("torus") => axis("z_axis").is_some_and(|[_, _, z]| z.abs() < ALONG_AXIS),
        _ => false,
    }
}

/// The motion from the model axes to a stated frame, or `None` for a frame on them.
fn motion(placement: &Value) -> Result<Option<Motion>, String> {
    let refusal = "its placement is not a resolved rigid move, which is not supported yet";
    let empty = |key: &str| !placement.get(key).is_some_and(ops::stated);
    let frame = placement
        .get("resolved")
        .filter(|_| empty("inputs") && empty("resolved_in"))
        .ok_or(refusal)?;
    let part = |key: &str| {
        frame
            .get(key)
            .and_then(vector)
            .filter(|v| v.iter().all(|n| n.is_finite()))
            .ok_or(refusal)
    };
    let origin = part("origin")?;
    let (x, y, z) = (part("x_axis")?, part("y_axis")?, part("z_axis")?);
    let dot = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let ([xx, xy, xz], [yx, yy, yz], [zx, zy, zz]) = (x, y, z);
    let cross = [xy * yz - xz * yy, xz * yx - xx * yz, xx * yy - xy * yx];
    let near = |value: f64, wanted: f64| (value - wanted).abs() <= RIGID;
    if !(near(dot(x, x), 1.0)
        && near(dot(y, y), 1.0)
        && near(dot(z, z), 1.0)
        && near(dot(x, y), 0.0)
        && near(dot(cross, z), 1.0))
    {
        return Err(refusal.to_owned());
    }
    // The largest of the four quaternion parts sets the others without a loss of digits.
    let candidates = [
        (xx + yy + zz, [yz - zy, zx - xz, xy - yx]),
        (xx - yy - zz, [yz - zy, xy + yx, zx + xz]),
        (yy - xx - zz, [zx - xz, xy + yx, yz + zy]),
        (zz - xx - yy, [xy - yx, zx + xz, yz + zy]),
    ];
    let mut best = 0;
    let mut most = f64::NEG_INFINITY;
    for (index, (trace, _)) in candidates.iter().enumerate() {
        if *trace > most {
            most = *trace;
            best = index;
        }
    }
    let (_, [a, b, c]) = candidates.get(best).copied().ok_or(refusal)?;
    let lead = 1.0 + most;
    let (turn, axis) = match best {
        0 => (lead, [a, b, c]),
        1 => (a, [lead, b, c]),
        2 => (a, [b, lead, c]),
        _ => (a, [b, c, lead]),
    };
    let sign = if turn < 0.0 { -1.0 } else { 1.0 };
    let length = dot(axis, axis).sqrt();
    let angle = 2.0 * length.atan2(turn.abs());
    let rotation = (angle > 1e-12).then(|| {
        json!({"origin": xyz([0.0; 3]), "direction": xyz(axis.map(|part| sign * part / length)),
            "angle": angle})
    });
    if rotation.is_none() && origin.iter().all(|part| *part == 0.0) {
        return Ok(None);
    }
    Ok(Some(Motion {
        translation: xyz(origin),
        rotation,
    }))
}

fn name_of(features: &BTreeMap<&str, &Value>, id: &str) -> String {
    features
        .get(id)
        .and_then(|feature| text(feature, "name"))
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| key(id))
        .to_owned()
}

fn key(id: &str) -> &str {
    id.split_once('#').map_or(id, |(_, key)| key)
}

#[cfg(test)]
mod tests;
