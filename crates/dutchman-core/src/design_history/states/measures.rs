//! Plain measures of the bodies a Fusion design stores after each feature: their boxes, face
//! counts and volumes, for a writer that compares its own replay with the source step by step.
//!
//! A state describes the whole design, so a component's part reads the design it was sliced from
//! and keeps the bodies its own definition owns. Everything is in the space of the owner's own
//! records, with each body's transform applied: occurrence placements and the state's poses move
//! no body here.
//!
//! Only Fusion's states are measured. What other formats store at a step has not been compared
//! with their files yet.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceLimits};
use cadmpeg_core::parallelism::serially;
use cadmpeg_ir::design::edit::state_view::ResolvedState;
use cadmpeg_ir::design::evaluation::{Evaluation, EvaluationStatus, StateBase, StateDelta};
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::refs::RecordRef;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::index::FastBuildHasher;
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::CadIr;
use cadmpeg_measure::value::{BoxKind, BoxValue, Quantity, Reading};
use cadmpeg_measure::{MeasureInput, MeasureOptions, Measurer, Selection, WorkProfile};
use serde_json::Value;

use super::qualified::{history_of, Assumed, At as AssumedAt, Qualifiers};
use super::StateIndex;
use crate::assembly::part_losses::PartLosses;
use crate::design_history::moved_body::{self, Moved};
use crate::placement::Placement3x4;
use crate::{Loss, Model, Report};

/// Ceilings against a hostile file, for a whole design: the records one state may hold, the
/// records all states may hold together, and the faces measured over all of them. Past them a
/// state is unknown. They are not measured costs.
#[derive(Clone, Copy, Debug)]
struct Limits {
    state_records: usize,
    records: usize,
    faces: usize,
    /// The records kept aside for bodies nobody has asked for yet. Past them a body is measured
    /// at once, which changes no answer.
    waiting: usize,
}

const LIMITS: Limits = Limits {
    state_records: 1_000_000,
    records: 20_000_000,
    faces: 200_000,
    waiting: 200_000,
};

/// The faces from which on one pass is measured on several threads.
const LARGE_PASS: usize = 64;

/// How far apart (mm, and in each component of a unit direction) two carriers of one surface may
/// be stored for the faces on them to count as one.
const SAME_SURFACE: f64 = 1e-6;

/// The lowest and the highest corner of a box, in millimeters.
pub type Corners = ([f64; 3], [f64; 3]);

/// The box of a stored body, as closely as it is known.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StoredBox {
    /// A box that contains the body.
    pub outer: Corners,
    /// A box the body reaches on every side, when one is known. The same box as `outer` when
    /// that one is tight.
    pub inner: Option<Corners>,
}

/// The area of a stored body. cadmpeg gives one also where it can't confirm which side of a
/// face's edges the face lies on, and then gives the body no volume. The error it states is left
/// out: it is a bound, and no area is taken to agree because of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StoredArea {
    /// In square millimeters.
    pub value: f64,
    /// It rests on a face as the file states it, which nothing confirms. Such an area can show
    /// that a body is the same, never that it is another.
    pub declared: bool,
    /// The body's box as cadmpeg gives it with that area, declared as well where the area is.
    pub bounds: Option<Corners>,
    /// The number of its faces as in [`MeasuredBody::faces`], known also for a body with tori.
    pub faces: Option<(u64, u64)>,
}

/// A solid or sheet body of a stored state. A measure that isn't known is `None`.
#[derive(Clone, Debug, PartialEq)]
pub struct MeasuredBody {
    /// The body's id in the state.
    pub id: String,
    pub bounds: Option<StoredBox>,
    /// The number of its faces with adjacent pieces of one surface counted once, and as stored.
    /// Known only for a body with nothing but planes, cylinders, cones and spheres.
    pub faces: Option<(u64, u64)>,
    /// The volume of a solid and the error stated for it, in cubic millimeters.
    pub volume: Option<(f64, f64)>,
    /// The center of mass of a solid and the error stated for it, in millimeters.
    pub centroid: Option<([f64; 3], f64)>,
    pub area: Option<StoredArea>,
    /// The number of separate pieces the body has.
    pub pieces: usize,
    /// The design ends with this body exactly as it is here: no later step changes it.
    pub as_it_ends: bool,
}

/// The bodies a design stores after one step.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StoredStep {
    pub bodies: Vec<MeasuredBody>,
    /// Whether the number of `bodies` is evidence. Not when the reader left bodies out of the
    /// states, or put some in on an assumption.
    pub counted: bool,
    /// Whether `bodies` is certain to hold every body the component has here. A step can't be
    /// confirmed without that: the body it makes may be the one left out.
    pub complete: bool,
    /// The state may lack the step's last changes, and nothing in the file says so: Fusion can
    /// store a state for each instance of a pattern and each body of an import, and name one of
    /// the earlier ones as the step's.
    pub may_be_short: bool,
}

/// The stored states of one design, read together the first time any of them is asked for and
/// shared by all its components. A body is measured once a step it is stored after is asked for:
/// a history often stops early, and the later states of its component are never looked at.
pub struct DesignStates<'a> {
    design: &'a Model,
    /// What the reader reported, by the part it is about.
    losses: Arc<PartLosses>,
    qualifiers: Qualifiers,
    limits: Limits,
    measured: OnceLock<Measured>,
}

/// What is stored after each step.
#[derive(Debug, Default)]
struct Measured {
    /// By the feature the state comes after.
    steps: BTreeMap<String, Step>,
}

#[derive(Debug)]
struct Step {
    rank: usize,
    scope: String,
    counted: bool,
    /// The state is the design as it ends, standing for the step.
    as_current: bool,
    /// Which component a body belonged to here may not be its owner now.
    owners_unsure: bool,
    may_be_short: bool,
    bodies: Vec<Held>,
}

/// A body of a state.
#[derive(Debug)]
struct Held {
    id: String,
    /// The definition that owns it, now.
    owner: String,
    /// The feature after which it first exists, when that is certain.
    born: Option<String>,
    /// See [`MeasuredBody::as_it_ends`].
    as_it_ends: bool,
    measures: Arc<Lazy>,
}

impl Held {
    /// The body with its measures. `None` when measuring it failed altogether.
    fn body(&self, ir: &CadIr) -> Option<MeasuredBody> {
        let mut body = self.measures.of(ir)?.get(&self.id)?.clone();
        body.as_it_ends = self.as_it_ends;
        Some(body)
    }
}

/// Bodies one component got or changed in one state, measured when the first of them is asked
/// for.
#[derive(Debug)]
struct Lazy {
    /// Their records, until they are measured.
    records: Mutex<Option<Topology>>,
    measured: OnceLock<Option<BTreeMap<String, MeasuredBody>>>,
}

impl Lazy {
    fn new(records: Topology) -> Self {
        Self {
            records: Mutex::new(Some(records)),
            measured: OnceLock::new(),
        }
    }

    fn of(&self, ir: &CadIr) -> Option<&BTreeMap<String, MeasuredBody>> {
        self.measured
            .get_or_init(|| {
                let records = self
                    .records
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .take()?;
                // Measuring is third-party code on file-controlled geometry, as decoding is.
                let measured = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    // The passes are many and most are short: worker threads would keep the
                    // memory each one frees. One over many faces takes seconds, and its faces
                    // don't depend on each other.
                    if records.faces.len() < LARGE_PASS {
                        serially(|| measure(ir, records))
                    } else {
                        measure(ir, records)
                    }
                }))
                .ok()?;
                Some(
                    measured
                        .into_iter()
                        .map(|body| (body.id.clone(), body))
                        .collect(),
                )
            })
            .as_ref()
    }
}

/// Whose bodies of a state to keep.
enum Owner {
    /// The part is the whole design: every body, as long as one definition owns them all.
    Whole,
    /// The product definition with this id.
    Definition(String),
    /// The definition whose history the state belongs to.
    Scope,
}

impl<'a> DesignStates<'a> {
    /// The states of `design`, qualified by what the reader reported in `losses`. `top` when it
    /// is the converted design itself, not a file one refers to. [`Self::losses_of`] gives nothing
    /// for states made here, whatever `top` is; only [`Self::of_report`] sorts the losses.
    pub fn new(design: &'a Model, losses: &[Loss], top: bool) -> Self {
        Self {
            design,
            losses: Arc::default(),
            qualifiers: Qualifiers::read(losses, &design.ir, &design.name, top),
            limits: LIMITS,
            measured: OnceLock::new(),
        }
    }

    /// The states of `design`, the converted design itself, with what `report` says was reported
    /// while it was read.
    pub fn of_report(design: &'a Model, report: &Report) -> Self {
        Self {
            losses: report.part_losses(design),
            ..Self::new(design, report.losses(), true)
        }
    }

    /// The losses the reader reported about `part`, a slice of the design: those that name one of
    /// its steps or sketches, and those that can be about no other part. None for a part read
    /// from a file of its own, or cut from one.
    pub fn losses_of(&self, part: &Model) -> Vec<Loss> {
        self.losses.of(part)
    }

    /// The bodies of `part` the source stores after `feature`. `part` is the design or a slice
    /// of it. `None` when nothing usable is stored there, which is unknown, not "no bodies".
    pub fn after(&self, part: &Model, feature: &str) -> Option<StoredStep> {
        let owner = self.owner(part)?;
        let step = self.measured().steps.get(feature)?;
        let wanted = match &owner {
            Owner::Definition(id) => Some(id.as_str()),
            Owner::Scope => Some(step.scope.as_str()),
            Owner::Whole => {
                let owners: BTreeSet<&str> =
                    step.bodies.iter().map(|held| held.owner.as_str()).collect();
                if owners.len() > 1 {
                    return None;
                }
                None
            }
        };
        // The bodies the part builds before a move brings them in. The states before the move give
        // them to the component they came from.
        let moves: Vec<(&str, Moved)> = part
            .ir
            .design
            .features
            .iter()
            .filter_map(|step| Some((step.id.as_str(), moved_body::moved(step)?)))
            .collect();
        let moved: BTreeSet<&str> = moves
            .iter()
            .flat_map(|(_, moved)| moved.all.iter().map(String::as_str))
            .collect();
        // What takes such a body into the part's coordinates here. A state after the move holds
        // it in them.
        let mut carried: BTreeMap<&str, Placement3x4> = BTreeMap::new();
        if moves.iter().any(|(_, moved)| moved.elsewhere()) {
            let histories = crate::design_history::histories(&part.ir.design)?;
            let place = |id: &str| {
                histories.iter().enumerate().find_map(|(at, history)| {
                    let member = history.members.iter().position(|member| member == id)?;
                    Some((at, member))
                })
            };
            let here = place(feature)?;
            for (paste, moved) in moves.iter().filter(|(_, moved)| moved.elsewhere()) {
                let there = place(paste)?;
                if there.0 != here.0 {
                    return None;
                }
                if here.1 < there.1 {
                    carried.extend(moved.all.iter().map(|body| (body.as_str(), moved.by)));
                }
            }
        }
        // A body whose steps went to another part with it. This component builds it no more.
        let kept = self.design.ir.step_bodies();
        let given_away = |held: &Held| {
            wanted.is_some_and(|wanted| {
                held.owner == wanted
                    && kept
                        .as_ref()
                        .and_then(|kept| kept.given.get(&held.id))
                        .is_some_and(|part| part != wanted)
            })
        };
        // A state gives each body its owner now. One that came into the component later was not
        // built by the component's own features, so its history can't be expected to hold it.
        let built = |held: &Held| {
            held.born.as_deref().is_some_and(|born| {
                let mut features = part.ir.design.features.iter();
                features.any(|feature| feature.id.as_str() == born)
            })
        };
        // Where owners aren't certain, a body left out may have been the component's here: its own
        // one that nothing says the part built, or another's that the part may have built.
        let doubtful = |held: &Held| {
            wanted.is_some_and(|wanted| {
                if moved.contains(held.id.as_str()) || given_away(held) {
                    false
                } else if held.owner == wanted {
                    !built(held)
                } else {
                    held.born.is_none() || built(held)
                }
            })
        };
        let complete = step.counted && !(step.owners_unsure && step.bodies.iter().any(doubtful));
        Some(StoredStep {
            bodies: step
                .bodies
                .iter()
                .filter(|held| {
                    wanted.is_none_or(|wanted| {
                        moved.contains(held.id.as_str())
                            || held.owner == wanted
                                && !given_away(held)
                                && (!step.owners_unsure || built(held))
                    })
                })
                .map(|held| {
                    let body = held.body(&self.design.ir)?;
                    Some(match carried.get(held.id.as_str()) {
                        Some(by) => placed(&body, by),
                        None => body,
                    })
                })
                .collect::<Option<_>>()?,
            counted: step.counted,
            complete,
            may_be_short: step.may_be_short,
        })
    }

    /// The records of the state the source stores after `feature`, only where [`Self::after`]
    /// takes that state as evidence and counts all of it: nothing about it inferred, nothing it
    /// is stated from stale, and no second state at its position. `fits` sees the records
    /// before they are copied.
    pub fn result_records(
        &self,
        part: &Model,
        feature: &str,
        fits: impl Fn(&Topology) -> bool,
    ) -> Option<Rc<Topology>> {
        let step = self.after(part, feature)?;
        if !step.counted || step.may_be_short {
            return None;
        }
        let index = StateIndex::new(&part.ir);
        let place = index.outputs.places.get(feature)?;
        let evaluation = index.pinned_evaluations.get(&place.after).copied()??;
        if !fits(index.resolve(evaluation)?.state.records()) {
            return None;
        }
        index.records(evaluation.id.as_str())
    }

    fn measured(&self) -> &Measured {
        self.measured.get_or_init(|| {
            let ir = &self.design.ir;
            let fusion = ir
                .source
                .as_ref()
                .is_some_and(|source| source.format() == "f3d");
            if !fusion || ir.fragment || ir.design.evaluations.is_empty() {
                return Measured::default();
            }
            // Resolving a state is third-party code on file-controlled geometry, as decoding is.
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                read_all(ir, &self.qualifiers, self.limits)
            }))
            .unwrap_or_default()
        })
    }

    /// Whose bodies `part` holds. A slice keeps its scope's body list but not the geometry of
    /// other components, so its own document can't resolve a state.
    fn owner(&self, part: &Model) -> Option<Owner> {
        if !part.ir.fragment {
            return std::ptr::eq(part, self.design).then_some(Owner::Whole);
        }
        // A part read from another file has ids of its own, which mean nothing in this design.
        if self.design.source_file != part.source_file {
            return None;
        }
        let mut owners = part.ir.geometry.bodies.iter().map(|body| {
            self.design
                .ir
                .model
                .product_definitions
                .iter()
                .find(|definition| definition.bodies.contains(&body.id))
                .map(|definition| definition.id.as_str())
        });
        let owner = owners.next()?;
        if owners.any(|other| other != owner) {
            return None;
        }
        Some(owner.map_or(Owner::Scope, |id| Owner::Definition(id.to_owned())))
    }
}

/// `body` where the rigid placement `by` takes it.
fn placed(body: &MeasuredBody, by: &Placement3x4) -> MeasuredBody {
    // A box stays the tight one only when its sides stay along the axes.
    let aligned = by.iter().all(|[a, b, c, _]| {
        [a, b, c]
            .into_iter()
            .all(|v| v.abs() < 1e-9 || (v.abs() - 1.0).abs() < 1e-9)
    });
    let boxed = |(low, high): Corners| -> Corners {
        let side = |pick: fn(f64, f64) -> f64| {
            by.map(|[a, b, c, t]| {
                [a, b, c]
                    .into_iter()
                    .zip(low)
                    .zip(high)
                    .fold(t, |sum, ((v, low), high)| sum + pick(v * low, v * high))
            })
        };
        (side(f64::min), side(f64::max))
    };
    MeasuredBody {
        bounds: body.bounds.map(|bounds| StoredBox {
            outer: boxed(bounds.outer),
            inner: bounds.inner.filter(|_| aligned).map(boxed),
        }),
        centroid: body.centroid.map(|([x, y, z], error)| {
            let at = by.map(|[a, b, c, t]| a * x + b * y + c * z + t);
            (at, error)
        }),
        // The design ends with it at another place.
        as_it_ends: false,
        ..body.clone()
    }
}

/// The state the walk stands at, and what is known of its bodies.
struct At<'a> {
    evaluation: &'a Evaluation,
    state: ResolvedState,
    /// The measures of its bodies, made or waiting.
    known: BTreeMap<String, Arc<Lazy>>,
    /// The bodies that are here as the design ends with them.
    ends: BTreeSet<String>,
    /// Who holds the records here that the next state to be read changes, by their ids.
    next: HashMap<&'a str, Option<String>>,
}

/// Reads every stored state of `ir`, from the last step back. Fusion states each state as a
/// change of the next later one, so each is one change away from the state just resolved, and
/// only the bodies the change touches need measuring.
fn read_all(ir: &CadIr, qualifiers: &Qualifiers, limits: Limits) -> Measured {
    let index = StateIndex::new(ir);
    let mut steps: Vec<(usize, &str, &Evaluation)> = index
        .outputs
        .places
        .iter()
        .filter_map(|(feature, place)| {
            // `None` as well when two states claim this position.
            let evaluation = index.pinned_evaluations.get(&place.after).copied()??;
            let rank = *index.outputs.positions.get(&place.after)?;
            (evaluation.scope == place.scope.definition).then_some((
                rank,
                feature.as_str(),
                evaluation,
            ))
        })
        .collect();
    steps.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(b.1)));
    let chain_limits = ResourceLimits::default();
    let mut resolver = ir.evaluation_resolver().with_max_cached_states(0);
    let mut sizes: HashMap<&str, usize> = HashMap::new();
    let mut current: HashMap<&str, bool> = HashMap::new();
    let mut held: BTreeSet<String> = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.as_str().to_owned())
        .collect();
    let mut records_left = limits.records;
    let mut room = Room {
        faces: limits.faces,
        waiting: limits.waiting,
    };
    let mut out = Measured::default();
    // The bodies each resolved state holds, whether or not it turns out to be evidence.
    let mut present: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut at: Option<At<'_>> = None;
    let finished: OnceCell<Holders<'_>> = OnceCell::new();
    let mut steps = steps.into_iter().peekable();
    while let Some((rank, feature, evaluation)) = steps.next() {
        // Decided on the stated sizes: resolving a state copies all of its records.
        let size = stated_size(&index, evaluation, &mut sizes);
        let fits = size <= limits.state_records && size <= records_left;
        records_left = records_left.saturating_sub(size.max(1));
        if !fits {
            at = None;
            continue;
        }
        if !is_current(&index, evaluation, &mut current) {
            at = None;
            continue;
        }
        let resolved = serially(|| match &at {
            Some(at) => resolver.resolve_with_parent(
                &at.evaluation.id,
                &at.state,
                &evaluation.id,
                &chain_limits,
            ),
            None => resolver.resolve(&evaluation.id, &chain_limits),
        });
        let Ok(state) = resolved else {
            at = None;
            continue;
        };
        sizes.insert(
            evaluation.id.as_str(),
            crate::ir_retain::identities(state.records()).len(),
        );
        let holders = holders(state.records());
        let (mut known, ends) = carried(ir, &finished, at.take(), evaluation, &state, &holders);
        let here: BTreeSet<String> = state
            .records()
            .bodies
            .iter()
            .map(|body| body.id.as_str().to_owned())
            .collect();
        held.extend(here.iter().cloned());
        present.insert(feature.to_owned(), here);
        // A body whose own new-body feature runs later can't be part of this state.
        let early = state.records().bodies.iter().any(|body| {
            index
                .outputs
                .new_body_births
                .get(body.id.as_str())
                .is_some_and(|(scope, birth)| scope == evaluation.scope.as_str() && *birth > rank)
        });
        if !early {
            let left_out: BTreeSet<&str> = state
                .instance_bodies()
                .values()
                .flatten()
                .map(|body| body.as_str())
                .collect();
            if let Some(bodies) = step(
                ir, &state, &holders, &left_out, &ends, &mut known, &mut room,
            ) {
                out.steps.insert(
                    feature.to_owned(),
                    Step {
                        rank,
                        scope: evaluation.scope.as_str().to_owned(),
                        counted: true,
                        as_current: evaluation.content.as_ref().is_some_and(|content| {
                            matches!(content.base, StateBase::Current(_))
                                && content.delta == StateDelta::default()
                        }),
                        owners_unsure: qualifiers.owners_unsure,
                        may_be_short: false,
                        bodies,
                    },
                );
            }
        }
        let next = steps
            .peek()
            .and_then(|(.., next)| next.content.as_ref())
            .filter(|content| {
                matches!(&content.base, StateBase::Evaluation(base) if *base == evaluation.id)
            })
            .map(|content| {
                changed(&content.delta)
                    .into_iter()
                    .filter_map(|id| Some((id, holders.get(id)?.map(str::to_owned))))
                    .collect()
            })
            .unwrap_or_default();
        drop(holders);
        at = Some(At {
            evaluation,
            state,
            known,
            ends,
            next,
        });
    }
    // Last, because a loss may name any body some state holds.
    let mut timelines = BTreeMap::new();
    let rolled_back = if qualifiers.marker_open() {
        rolled_back(ir)
    } else {
        HashMap::new()
    };
    out.steps.retain(|feature, step| {
        let (assumed, timeline) = timelines.entry(step.scope.clone()).or_insert_with(|| {
            (
                qualifiers.of(&step.scope, |body| held.contains(body)),
                Timeline::read(&index, &step.scope, &present, &rolled_back),
            )
        });
        assumed
            .as_ref()
            .is_some_and(|assumed| timeline.settle(ir, feature, step, assumed))
    });
    out
}

/// What the timeline of a scope itself says about its states.
#[derive(Debug, Default)]
struct Timeline {
    ranks: BTreeMap<String, usize>,
    /// The feature after which each body first exists, when that is certain.
    born: BTreeMap<String, Option<String>>,
    /// Where the first feature stands that may change bodies and has no state.
    first_gap: Option<usize>,
    /// Where the last feature stands that may move a body to another component.
    last_giver: Option<usize>,
    /// The features at which a body that a stored-geometry feature brought in is still missing.
    late: BTreeSet<String>,
    /// The features that can store several states and name an earlier one ([`stores_several`]).
    several: BTreeSet<String>,
    /// The stored histories the ids of the bodies name.
    histories: BTreeSet<String>,
    /// Where the last item stands that the file says is built, when no built item follows one it
    /// says is rolled back.
    built_through: Option<usize>,
}

/// Whether the file says each feature is rolled back, by the feature's native record. cadmpeg
/// states where the marker stands in the timeline, but not which items' flags it read.
fn rolled_back(ir: &CadIr) -> HashMap<&str, bool> {
    let Some(native) = ir.native.namespace("f3d") else {
        return HashMap::new();
    };
    native
        .arenas()
        .iter()
        .filter(|(name, _)| name.as_str() == "design_parameter_scopes")
        .flat_map(|(_, records)| records)
        .filter_map(|record| {
            let fields = record.fields().ok()?;
            let flag = fields.get("tail_flags")?.get("rolled_back")?.as_bool()?;
            Some((record.id(), flag))
        })
        .collect()
}

impl Timeline {
    fn read(
        index: &StateIndex<'_>,
        scope: &str,
        present: &BTreeMap<String, BTreeSet<String>>,
        rolled_back: &HashMap<&str, bool>,
    ) -> Self {
        let features: HashMap<&str, &Feature> = index
            .ir
            .design
            .features
            .iter()
            .map(|feature| (feature.id.as_str(), feature))
            .collect();
        let mut order: Vec<(usize, &Feature, &super::Place<'_>)> = index
            .outputs
            .places
            .iter()
            .filter(|(_, place)| place.scope.definition.as_str() == scope)
            .filter_map(|(id, place)| {
                let rank = *index.outputs.positions.get(&place.after)?;
                Some((rank, *features.get(id.as_str())?, place))
            })
            .collect();
        order.sort_by_key(|(rank, ..)| *rank);
        let mut timeline = Self {
            histories: present
                .values()
                .flatten()
                .filter_map(|body| history_of(body))
                .map(str::to_owned)
                .collect(),
            ..Self::default()
        };
        // Bodies stored-geometry features brought in, until one state holds them all: cadmpeg
        // 0.7.11 can show some of them one state too late.
        let mut awaited: BTreeSet<&str> = BTreeSet::new();
        let mut gap = false;
        let mut past_marker = false;
        for (rank, feature, place) in order {
            let id = feature.id.as_str();
            timeline.ranks.insert(id.to_owned(), rank);
            let flag = feature.native_ref.as_ref();
            match flag.and_then(|record| rolled_back.get(record.as_str())) {
                Some(true) => past_marker = true,
                // The two contradict each other, so neither says where the marker stands.
                Some(false) if past_marker => timeline.built_through = None,
                Some(false) => timeline.built_through = Some(rank),
                None => {}
            }
            let operation = &feature.definition.operation;
            let configuration = place.scope.active_configuration.as_ref();
            // Suppressed, or of a kind that changes no state.
            let stateless = index
                .ir
                .is_stateless(&feature.id, configuration)
                .unwrap_or(false);
            if !stateless {
                if let FeatureOperation::Stored {
                    bodies: Some(bodies),
                    ..
                } = operation
                {
                    awaited.extend(bodies.iter().map(|body| body.as_str()));
                }
                if gives_bodies(operation) {
                    timeline.last_giver = Some(rank);
                }
                if stores_several(operation) {
                    timeline.several.insert(id.to_owned());
                }
            }
            if let Some(here) = present.get(id) {
                if awaited.iter().all(|body| here.contains(*body)) {
                    awaited.clear();
                } else {
                    timeline.late.insert(id.to_owned());
                }
                for body in here {
                    timeline
                        .born
                        .entry(body.clone())
                        .or_insert_with(|| (!gap).then(|| id.to_owned()));
                }
                gap = false;
            } else if !stateless
                && !index.outputs.bodyless.contains(id)
                && !only_occurrences(operation)
            {
                gap = true;
                timeline.first_gap.get_or_insert(rank);
            }
        }
        timeline
    }

    /// Takes from `step`, the state after `feature`, what isn't evidence. False when nothing in
    /// it is.
    fn settle(&self, ir: &CadIr, feature: &str, step: &mut Step, assumed: &Assumed) -> bool {
        if self.late.contains(feature) {
            return false;
        }
        if assumed.marker_open && self.built_through.is_none_or(|last| step.rank > last) {
            return false;
        }
        // cadmpeg inferred which state of a history stands after the feature.
        let inferred: Vec<&AssumedAt> = assumed
            .inferred
            .iter()
            .filter(|(at, _)| at == feature)
            .collect();
        // Before such a feature, a state holds bodies of its history that may not exist yet.
        let unborn: Vec<&AssumedAt> = assumed
            .unborn
            .iter()
            .filter(|(later, _)| self.ranks.get(later).is_none_or(|later| step.rank < *later))
            .collect();
        // The state of such a feature may lack its history's last changes, and so may one that
        // only stands for the end.
        let short: Vec<&AssumedAt> = assumed
            .short
            .iter()
            .filter(|(short, _)| short == feature || step.as_current)
            .collect();
        // Every state after such a feature holds that history as the short state left it. A body
        // it shares with the finished design was not touched by the changes it lacks.
        let after_short: Vec<&AssumedAt> = assumed
            .short
            .iter()
            .filter(|(short, _)| self.ranks.get(short).is_none_or(|short| step.rank > *short))
            .collect();
        // A feature without a state may have deleted a body that the later states still hold.
        // One the design ends with was not.
        let after_gap = assumed.missing && self.first_gap.is_none_or(|gap| step.rank > gap);
        step.counted = !assumed.too_few
            && assumed.bodies.is_empty()
            && !after_gap
            && inferred.is_empty()
            && unborn.is_empty()
            && short.is_empty()
            && after_short.is_empty();
        step.may_be_short = self.several.contains(feature);
        step.owners_unsure |= self.last_giver.is_some_and(|giver| step.rank < giver);
        step.bodies.retain_mut(|held| {
            let id = held.id.as_str();
            held.born = self.born.get(id).cloned().flatten();
            let ends = || ir.geometry.bodies.iter().any(|body| body.id.as_str() == id);
            !assumed.bodies.contains(id)
                && !inferred
                    .iter()
                    .chain(&unborn)
                    .chain(&short)
                    .any(|at| self.concerns(at, id))
                && (!after_gap || ends())
                && (held.as_it_ends || !after_short.iter().any(|at| self.concerns(at, id)))
        });
        !step.bodies.is_empty() || inferred.is_empty() && unborn.is_empty() && short.is_empty()
    }

    /// Whether a loss about one history may be about `body`: it is of that history, or one of
    /// the two can't be told.
    fn concerns(&self, (_, history): &AssumedAt, body: &str) -> bool {
        match (history, history_of(body)) {
            (Some(history), Some(own)) => history == own || !self.histories.contains(history),
            _ => true,
        }
    }
}

/// The kinds of a native timeline item that create, place, join or display occurrences, as
/// cadmpeg names them. `CutPaste` and `CopyPaste` transfer occurrences; their relatives for
/// bodies have kinds of their own.
pub(crate) const OCCURRENCE_ITEMS: [&str; 9] = [
    "f3d:NewComponent",
    "f3d:DerivedComponent",
    "f3d:Ground",
    "f3d:MotionLink",
    "f3d:Canvas",
    "f3d:Position",
    "f3d:GeometricRelationship",
    "f3d:CopyPaste",
    "f3d:CutPaste",
];

/// The kinds of a native item that change or copy bodies where they are.
const BODY_ITEMS: [&str; 4] = [
    "f3d:Align",
    "f3d:OffsetFaces",
    "f3d:ReverseNormal",
    "f3d:CopyPasteBodies",
];

/// Whether an operation touches occurrences only: it leaves every body and its owner alone.
pub(crate) fn only_occurrences(operation: &FeatureOperation) -> bool {
    match operation {
        FeatureOperation::Joint(_)
        | FeatureOperation::Place(_)
        | FeatureOperation::PlaceSet(_)
        | FeatureOperation::ComponentPattern(_)
        | FeatureOperation::MirrorComponents(_)
        | FeatureOperation::RigidGroup(_)
        | FeatureOperation::Decal(_) => true,
        FeatureOperation::Unresolved { family, .. } => matches!(
            family,
            OperationFamily::Joint
                | OperationFamily::Place
                | OperationFamily::PlaceSet
                | OperationFamily::ComponentPattern
                | OperationFamily::MirrorComponents
                | OperationFamily::RigidGroup
        ),
        FeatureOperation::Native { kind, .. } => OCCURRENCE_ITEMS.contains(&kind.as_str()),
        _ => false,
    }
}

/// Whether an operation may move an existing body to another component. Such an item stores no
/// state of its own, and cadmpeg then gives the body its final owner at every earlier step
/// without saying so. Only native items can: a body-to-component item, or one whose kind isn't
/// known to do something else.
pub(crate) fn gives_bodies(operation: &FeatureOperation) -> bool {
    match operation {
        FeatureOperation::Native { kind, .. } => {
            !OCCURRENCE_ITEMS.contains(&kind.as_str()) && !BODY_ITEMS.contains(&kind.as_str())
        }
        _ => false,
    }
}

/// Whether an operation can store a state for each thing it makes and name an earlier one as its
/// own: a pattern or mirror, which Fusion both states as patterns, and an import of several
/// bodies.
fn stores_several(operation: &FeatureOperation) -> bool {
    match operation {
        FeatureOperation::Pattern(_)
        | FeatureOperation::Unresolved {
            family: OperationFamily::Pattern,
            ..
        } => true,
        FeatureOperation::Stored {
            bodies: Some(bodies),
            ..
        } => bodies.len() > 1,
        _ => false,
    }
}

/// The measures and the final bodies of the state before that still hold in `state`: those of
/// every body its change doesn't touch.
fn carried<'a>(
    ir: &'a CadIr,
    finished: &OnceCell<Holders<'a>>,
    before: Option<At<'_>>,
    evaluation: &Evaluation,
    state: &ResolvedState,
    holders: &Holders<'_>,
) -> (BTreeMap<String, Arc<Lazy>>, BTreeSet<String>) {
    let nothing = (BTreeMap::new(), BTreeSet::new());
    let Some(content) = &evaluation.content else {
        return nothing;
    };
    match (&content.base, before) {
        (StateBase::Evaluation(base), Some(before)) if *base == before.evaluation.id => {
            let At {
                mut known,
                mut ends,
                next,
                ..
            } = before;
            let there = |id: &str| next.get(id).map(Option::as_deref);
            match touched(&content.delta, holders, there) {
                Some(touched) => {
                    known.retain(|body, _| !touched.contains(body.as_str()));
                    ends.retain(|body| !touched.contains(body.as_str()));
                    (known, ends)
                }
                None => nothing,
            }
        }
        // The design as it ends, with the change: what it doesn't touch is as it ends.
        (StateBase::Current(_), _) => {
            // A record only the finished design has is one the change takes away.
            let finished = finished.get_or_init(|| self::holders(&ir.geometry));
            let there = |id: &str| finished.get(id).copied();
            let Some(touched) = touched(&content.delta, holders, there) else {
                return nothing;
            };
            let ends = state
                .records()
                .bodies
                .iter()
                .map(|body| body.id.as_str())
                .filter(|body| !touched.contains(body))
                .map(str::to_owned)
                .collect();
            (BTreeMap::new(), ends)
        }
        _ => nothing,
    }
}

/// What is left of the ceilings of a whole design.
struct Room {
    faces: usize,
    waiting: usize,
}

/// The bodies of `state` with their owners, setting those not `known` yet aside to be measured.
/// `None` when that would pass the limit on faces.
fn step(
    ir: &CadIr,
    state: &ResolvedState,
    holders: &Holders<'_>,
    left_out: &BTreeSet<&str>,
    ends: &BTreeSet<String>,
    known: &mut BTreeMap<String, Arc<Lazy>>,
    room: &mut Room,
) -> Option<Vec<Held>> {
    let records = state.records();
    let owners = state.owners();
    let kept: Vec<&cadmpeg_ir::topology::Body> = records
        .bodies
        .iter()
        .filter(|body| body.kind != BodyKind::Wire && !left_out.contains(body.id.as_str()))
        .collect();
    let mut unknown: BTreeMap<Option<&str>, BTreeSet<&str>> = BTreeMap::new();
    for body in &kept {
        if !known.contains_key(body.id.as_str()) {
            let owner = owners.get(&body.id).map(|owner| owner.as_str());
            unknown.entry(owner).or_default().insert(body.id.as_str());
        }
    }
    let unknown: Vec<BTreeSet<&str>> = unknown.into_values().collect();
    for groups in unknown.chunks(AT_ONCE) {
        let groups: Vec<&BTreeSet<&str>> = groups.iter().collect();
        for (fresh, bodies) in alone(records, holders, &groups).into_iter().zip(groups) {
            room.faces = room.faces.checked_sub(fresh.faces.len())?;
            let size = crate::ir_retain::identities(&fresh).len();
            let lazy = Arc::new(Lazy::new(fresh));
            match room.waiting.checked_sub(size) {
                Some(left) => room.waiting = left,
                None => {
                    lazy.of(ir);
                }
            }
            for body in bodies {
                known.insert((*body).to_owned(), Arc::clone(&lazy));
            }
        }
    }
    Some(
        kept.into_iter()
            .filter_map(|body| {
                let id = body.id.as_str();
                Some(Held {
                    id: id.to_owned(),
                    owner: owners.get(&body.id)?.as_str().to_owned(),
                    born: None,
                    as_it_ends: ends.contains(id),
                    measures: Arc::clone(known.get(id)?),
                })
            })
            .collect(),
    )
}

/// The groups of bodies whose records are taken out of a state in one pass.
const AT_ONCE: usize = 32;

/// For each group of bodies, the records they are made of. A state holds the whole design, of
/// which most steps change one body, so the others are not copied. Only a record that certainly
/// belongs to a body outside the group is left out: one that several bodies share, or that no
/// body holds directly, goes to every group.
fn alone(records: &Topology, held: &Holders<'_>, groups: &[&BTreeSet<&str>]) -> Vec<Topology> {
    let mut group_of: HashMap<&str, usize> = HashMap::new();
    for (group, bodies) in groups.iter().enumerate() {
        group_of.extend(bodies.iter().map(|body| (*body, group)));
    }
    // A construction, or a curve put together from others, can be made from a curve or a surface
    // that another body's records hold.
    let mut made: HashMap<&str, Made<'_>> = HashMap::new();
    for surface in &records.surfaces {
        if let Some(by) = surface.geometry.procedural_construction() {
            made.entry(surface.id.as_str()).or_default().by = Some(by.as_str());
        }
    }
    for curve in &records.curves {
        if let Some(by) = curve.geometry.procedural_construction() {
            made.entry(curve.id.as_str()).or_default().by = Some(by.as_str());
        }
        let joined = matches!(
            curve.geometry.solved(),
            Some(SolvedCurveGeometry::Composite { .. } | SolvedCurveGeometry::Transformed(_))
        );
        if joined {
            made.entry(curve.id.as_str()).or_default().row = Some(Source::Curve(curve));
        }
    }
    for row in &records.procedural_surfaces {
        made.entry(row.id.as_str()).or_default().row = Some(Source::ProceduralSurface(row));
    }
    for row in &records.procedural_curves {
        made.entry(row.id.as_str()).or_default().row = Some(Source::ProceduralCurve(row));
    }
    let mut starts: Vec<Vec<&str>> = vec![Vec::new(); groups.len()];
    let mut shared: Vec<&str> = Vec::new();
    for id in made.keys() {
        match held.get(id) {
            Some(Some(body)) => {
                if let Some(start) = group_of.get(body).and_then(|at| starts.get_mut(*at)) {
                    start.push(id);
                }
            }
            _ => shared.push(id),
        }
    }
    let mut read: HashMap<&str, Vec<String>> = HashMap::new();
    let common = reached(shared, held, &made, &mut read);
    let mut named: HashMap<&str, Vec<usize>> = HashMap::new();
    for (group, start) in starts.into_iter().enumerate() {
        let own = reached(start, held, &made, &mut read);
        for id in own.union(&common) {
            // Its own records come anyway.
            let owner = held.get(id).copied().flatten();
            if owner.and_then(|body| group_of.get(body)) != Some(&group) {
                named.entry(id).or_default().push(group);
            }
        }
    }
    let mut dealt = crate::ir_retain::deal(records, groups.len(), &|id, to| {
        match held.get(id) {
            Some(Some(body)) => to.extend(group_of.get(body)),
            _ => to.extend(0..groups.len()),
        }
        if let (false, Some(others)) = (named.is_empty(), named.get(id)) {
            to.extend(others);
        }
    });
    for (kept, bodies) in dealt.iter_mut().zip(groups) {
        kept.bodies.retain(|body| bodies.contains(body.id.as_str()));
        crate::ir_retain::drop_unowned_shells(kept);
    }
    dealt
}

/// What a curve, a surface or a construction is made from.
#[derive(Default)]
struct Made<'t> {
    /// The construction that makes it.
    by: Option<&'t str>,
    /// The row that names the others it is made from.
    row: Option<Source<'t>>,
}

enum Source<'t> {
    Curve(&'t cadmpeg_ir::geometry::Curve),
    ProceduralSurface(&'t cadmpeg_ir::geometry::ProceduralSurface),
    ProceduralCurve(&'t cadmpeg_ir::geometry::ProceduralCurve),
}

/// The records of single bodies that the records `from` are made from, however many steps away.
/// `read` keeps what each row names, so that no row is written out twice.
fn reached<'t>(
    from: Vec<&'t str>,
    held: &Holders<'t>,
    made: &HashMap<&'t str, Made<'t>>,
    read: &mut HashMap<&'t str, Vec<String>>,
) -> BTreeSet<&'t str> {
    let mut found = BTreeSet::new();
    let mut seen: BTreeSet<&'t str> = from.iter().copied().collect();
    let mut queue = from;
    while let Some(id) = queue.pop() {
        let Some((id, made)) = made.get_key_value(id) else {
            continue;
        };
        if let Some(row) = &made.row {
            let names = read.entry(id).or_insert_with(|| {
                let value = match row {
                    Source::Curve(row) => serde_json::to_value(row),
                    Source::ProceduralSurface(row) => serde_json::to_value(row),
                    Source::ProceduralCurve(row) => serde_json::to_value(row),
                };
                let mut names = Vec::new();
                if let Ok(value) = value {
                    crate::ir_retain::texts(value, &mut names);
                }
                names.retain(|name| matches!(held.get(name.as_str()), Some(Some(_))));
                names
            });
            for name in &*names {
                if let Some((name, _)) = held.get_key_value(name.as_str()) {
                    found.insert(*name);
                    if seen.insert(name) {
                        queue.push(name);
                    }
                }
            }
        }
        if let Some(by) = made.by {
            if matches!(held.get(by), Some(Some(_))) {
                found.insert(by);
            }
            if seen.insert(by) {
                queue.push(by);
            }
        }
    }
    found
}

/// The most records `evaluation` can hold: those of the state it is stated from, and its own.
fn stated_size<'a>(
    index: &StateIndex<'a>,
    evaluation: &'a Evaluation,
    sizes: &mut HashMap<&'a str, usize>,
) -> usize {
    let mut path = Vec::new();
    let mut at = Some(evaluation);
    let mut size = 0usize;
    while let Some(evaluation) = at.take() {
        if let Some(found) = sizes.get(evaluation.id.as_str()) {
            size = *found;
            break;
        }
        // A cycle of bases ends here too. It resolves to nothing.
        sizes.insert(evaluation.id.as_str(), 0);
        let Some(content) = &evaluation.content else {
            break;
        };
        path.push((
            evaluation.id.as_str(),
            crate::ir_retain::identities(&content.delta.records).len(),
        ));
        match &content.base {
            StateBase::Evaluation(base) => {
                at = index.evaluations.ids.get(base.as_str()).copied();
            }
            StateBase::Current(_) => {
                size = crate::ir_retain::identities(&index.ir.geometry).len();
            }
            StateBase::Empty => {}
        }
    }
    for (id, own) in path.into_iter().rev() {
        size = size.saturating_add(own);
        sizes.insert(id, size);
    }
    size
}

/// Whether the source holds the evaluation, and every state it is stated from, to be up to date.
fn is_current<'a>(
    index: &StateIndex<'a>,
    evaluation: &'a Evaluation,
    known: &mut HashMap<&'a str, bool>,
) -> bool {
    let mut path = Vec::new();
    let mut at = Some(evaluation);
    let mut answer = true;
    while let Some(evaluation) = at {
        if let Some(found) = known.get(evaluation.id.as_str()) {
            answer = *found;
            break;
        }
        // Until the walk ends, so that a cycle of bases stops here as not current.
        known.insert(evaluation.id.as_str(), false);
        path.push(evaluation.id.as_str());
        if evaluation.status != EvaluationStatus::Current {
            answer = false;
            break;
        }
        at = match evaluation.content.as_ref().map(|content| &content.base) {
            Some(StateBase::Evaluation(base)) => {
                let base = index.evaluations.ids.get(base.as_str()).copied();
                answer = base.is_some();
                base
            }
            _ => None,
        };
    }
    for id in path {
        known.insert(id, answer);
    }
    answer
}

/// The body that holds each record, by the record's id. `None` for a record several share.
type Holders<'t> = HashMap<&'t str, Option<&'t str>, FastBuildHasher>;

fn holders(records: &Topology) -> Holders<'_> {
    let mut held: Holders<'_> = HashMap::default();
    /// `id` is held by whatever holds `by`.
    fn hold<'t>(held: &mut Holders<'t>, id: &'t str, by: &str) {
        let Some(body) = held.get(by).copied() else {
            return;
        };
        held.entry(id)
            .and_modify(|before| {
                if *before != body {
                    *before = None;
                }
            })
            .or_insert(body);
    }
    for body in &records.bodies {
        held.insert(body.id.as_str(), Some(body.id.as_str()));
    }
    for region in &records.regions {
        hold(&mut held, region.id.as_str(), region.body.as_str());
    }
    for shell in &records.shells {
        hold(&mut held, shell.id.as_str(), shell.region.as_str());
    }
    for face in &records.faces {
        hold(&mut held, face.id.as_str(), face.shell.as_str());
        hold(&mut held, face.surface.as_str(), face.shell.as_str());
    }
    for boundary in &records.loops {
        hold(&mut held, boundary.id.as_str(), boundary.face.as_str());
    }
    for coedge in &records.coedges {
        let by = coedge.owner_loop.as_str();
        hold(&mut held, coedge.id.as_str(), by);
        hold(&mut held, coedge.edge.as_str(), by);
        for used in &coedge.pcurves {
            hold(&mut held, used.pcurve.as_str(), by);
        }
        if let Some(own) = &coedge.use_curve {
            hold(&mut held, own.curve.as_str(), by);
        }
    }
    for edge in &records.edges {
        if let Some(curve) = edge.curve() {
            hold(&mut held, curve.as_str(), edge.id.as_str());
        }
        for vertex in edge.vertices() {
            hold(&mut held, vertex.as_str(), edge.id.as_str());
        }
    }
    for vertex in &records.vertices {
        hold(&mut held, vertex.point.as_str(), vertex.id.as_str());
    }
    for surface in &records.surfaces {
        if let Some(made) = surface.geometry.procedural_construction() {
            hold(&mut held, made.as_str(), surface.id.as_str());
        }
    }
    for curve in &records.curves {
        if let Some(made) = curve.geometry.procedural_construction() {
            hold(&mut held, made.as_str(), curve.id.as_str());
        }
    }
    held
}

/// The ids of the records `delta` writes or takes away.
fn changed(delta: &StateDelta) -> Vec<&str> {
    let mut ids = crate::ir_retain::identities(&delta.records);
    ids.extend(delta.removed.iter().map(record_id));
    ids
}

/// The bodies `delta` changes, going by who holds its records `here` and in the state it is a
/// change of. `None` when a record is shared or held by no body directly: then any body may have
/// changed.
fn touched<'t>(
    delta: &StateDelta,
    here: &'t Holders<'_>,
    there: impl Fn(&str) -> Option<Option<&'t str>>,
) -> Option<BTreeSet<&'t str>> {
    let mut bodies = BTreeSet::new();
    for id in changed(delta) {
        let held = [here.get(id).copied(), there(id)];
        if held.iter().all(Option::is_none) {
            return None;
        }
        for body in held.into_iter().flatten() {
            bodies.insert(body?);
        }
    }
    Some(bodies)
}

fn record_id(record: &RecordRef) -> &str {
    match record {
        RecordRef::Body(id) => id.as_str(),
        RecordRef::Region(id) => id.as_str(),
        RecordRef::Shell(id) => id.as_str(),
        RecordRef::Face(id) => id.as_str(),
        RecordRef::Loop(id) => id.as_str(),
        RecordRef::Coedge(id) => id.as_str(),
        RecordRef::Edge(id) => id.as_str(),
        RecordRef::Vertex(id) => id.as_str(),
        RecordRef::Point(id) => id.as_str(),
        RecordRef::Surface(id) => id.as_str(),
        RecordRef::Curve(id) => id.as_str(),
        RecordRef::Subd(id) => id.as_str(),
        RecordRef::Pcurve(id) => id.as_str(),
        RecordRef::ProceduralSurface(id) => id.as_str(),
        RecordRef::ProceduralCurve(id) => id.as_str(),
    }
}

/// The state's records as a document of their own, under the design's tolerances.
/// cadmpeg-measure has the same as `state_document` from cadmpeg #4146 on: use that once the
/// pin includes it.
fn state_document(ir: &CadIr, records: Topology) -> CadIr {
    let mut document = CadIr::empty();
    document.tolerances = ir.tolerances;
    document.geometry = records;
    document
}

/// The measures of every body of `records`; each is unknown when cadmpeg can't make the pass.
fn measure(ir: &CadIr, records: Topology) -> Vec<MeasuredBody> {
    let faces = face_counts(&records);
    let tori = with_tori(&records);
    let whole = fully_stated(&records);
    let mut pieces: BTreeMap<String, usize> = BTreeMap::new();
    for region in &records.regions {
        let count = pieces.entry(region.body.as_str().to_owned()).or_default();
        *count = count.saturating_add(1);
    }
    let document = state_document(ir, records);
    let mut found = passed(&document).unwrap_or_default();
    document
        .geometry
        .bodies
        .iter()
        .map(|body| {
            let id = body.id.as_str();
            let known = body.kind != BodyKind::General && whole.contains(id);
            let row = found.remove(id).filter(|_| known).unwrap_or_default();
            let solid = body.kind == BodyKind::Solid;
            let faces = faces.get(id).copied().filter(|_| known);
            MeasuredBody {
                id: id.to_owned(),
                bounds: row.bounds,
                // SolidCraft counts a torus among the free-form faces.
                faces: faces.filter(|_| !tori.contains(id)),
                volume: row.volume.filter(|_| solid),
                centroid: row.centroid.filter(|_| solid),
                area: row.area.map(|area| StoredArea { faces, ..area }),
                pieces: pieces.get(id).copied().unwrap_or(0),
                as_it_ends: false,
            }
        })
        .collect()
}

/// The box and volume of each body of `records`.
pub(super) fn shapes(ir: &CadIr, records: Topology) -> super::Shapes {
    measure(ir, records)
        .into_iter()
        .map(|body| {
            let shape = super::Shape {
                bounds: body.bounds,
                volume: body.volume,
            };
            (body.id, shape)
        })
        .collect()
}

/// A body's box, and its volume, center of mass and area with the errors stated for them.
#[derive(Default)]
struct Row {
    bounds: Option<StoredBox>,
    volume: Option<(f64, f64)>,
    centroid: Option<([f64; 3], f64)>,
    /// Without its faces, which cadmpeg doesn't count as SolidCraft does.
    area: Option<StoredArea>,
}

fn passed(document: &CadIr) -> Option<BTreeMap<String, Row>> {
    let arena = DecodeArena::new();
    let context = DecodeContext::for_loaded_input(&arena, &DecodePolicy::service(), 0).ok()?;
    let input = MeasureInput {
        ir: document,
        fidelity: None,
        geometry_transferred: true,
    };
    let options = MeasureOptions {
        work: WorkProfile::Service,
        ..MeasureOptions::default()
    };
    let report = Measurer::new(input, options)
        .measure(&context, &Selection::default())
        .ok()?;
    Some(
        report
            .bodies()
            .iter()
            .map(|row| {
                let volume = row
                    .volume()
                    .as_ref()
                    .and_then(Quantity::measured)
                    .filter(|volume| volume.reading() != Some(Reading::Declared))
                    .map(|volume| {
                        (
                            volume.value().value.get(),
                            volume.numeric_error().get() + volume.model_uncertainty().get(),
                        )
                    });
                let centroid = row
                    .centroid()
                    .as_ref()
                    .and_then(Quantity::measured)
                    .filter(|at| at.reading() != Some(Reading::Declared))
                    .map(|at| {
                        let point = at.value().value.get();
                        (
                            [point.x, point.y, point.z],
                            at.numeric_error().get() + at.model_uncertainty().get(),
                        )
                    });
                // The sum over the faces, and unavailable when one of them has none.
                let area = row
                    .area()
                    .as_ref()
                    .and_then(Quantity::measured)
                    .map(|area| StoredArea {
                        value: area.value().value.get(),
                        declared: area.reading() == Some(Reading::Declared),
                        bounds: row.bbox().measured().map(|bounds| corners(bounds.value())),
                        faces: None,
                    });
                let bounds = stored_box(row.bbox());
                (
                    row.body().clone(),
                    Row {
                        bounds,
                        volume,
                        centroid,
                        area,
                    },
                )
            })
            .collect(),
    )
}

fn corners(value: &BoxValue) -> Corners {
    let corner = |point: FinitePoint3| {
        let point = point.get();
        [point.x, point.y, point.z]
    };
    (corner(value.min), corner(value.max))
}

/// The box as far as it is known; `None` when it rests on a face orientation nothing confirms,
/// because the body can then reach outside it.
fn stored_box(quantity: &Quantity<BoxValue>) -> Option<StoredBox> {
    let measured = quantity.measured()?;
    if measured.reading() == Some(Reading::Declared) {
        return None;
    }
    let value = measured.value();
    let corner = |point: FinitePoint3| {
        let point = point.get();
        [point.x, point.y, point.z]
    };
    let outer = corners(value);
    let inner = match value.kind {
        BoxKind::Tight => Some(outer),
        BoxKind::Conservative => value
            .boundary
            .map(|boundary| (corner(boundary.min), corner(boundary.max))),
    };
    Some(StoredBox { outer, inner })
}

/// The bodies the source states with all their regions and shells.
fn fully_stated(records: &Topology) -> BTreeSet<String> {
    let shells: BTreeSet<&str> = records
        .shells
        .iter()
        .filter(|shell| shell.unstated.is_some())
        .map(|shell| shell.region.as_str())
        .collect();
    let partial: BTreeSet<&str> = records
        .regions
        .iter()
        .filter(|region| region.unstated.is_some() || shells.contains(region.id.as_str()))
        .map(|region| region.body.as_str())
        .collect();
    records
        .bodies
        .iter()
        .filter(|body| body.unstated.is_none() && !partial.contains(body.id.as_str()))
        .map(|body| body.id.as_str().to_owned())
        .collect()
}

/// A surface as numbers that are the same for every way of storing the same carrier.
#[derive(Clone, Debug)]
enum Carrier {
    /// A unit normal and the plane's distance from the origin along it.
    Plane([f64; 3], f64),
    /// An axis direction, the axis point nearest the origin, and the radius.
    Cylinder([f64; 3], [f64; 3], f64),
    /// The axis direction toward the opening, the apex and the half-angle.
    Cone([f64; 3], [f64; 3], f64),
    /// A center and a radius.
    Sphere([f64; 3], f64),
    /// An axis direction, the center, and the radii of the ring and of the tube.
    Torus([f64; 3], [f64; 3], f64, f64),
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// `point` moved by `by` along `direction`.
fn along(point: [f64; 3], direction: [f64; 3], by: f64) -> [f64; 3] {
    let ([x, y, z], [dx, dy, dz]) = (point, direction);
    [x + dx * by, y + dy * by, z + dz * by]
}

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= SAME_SURFACE)
}

impl Carrier {
    /// `None` for a free-form or other surface, whose pieces SolidCraft counts in its own way.
    fn of(geometry: &SolvedSurfaceGeometry) -> Option<Self> {
        if !matches!(
            geometry,
            SolvedSurfaceGeometry::Plane(_)
                | SolvedSurfaceGeometry::Cylinder(_)
                | SolvedSurfaceGeometry::Cone(_)
                | SolvedSurfaceGeometry::Sphere(_)
                | SolvedSurfaceGeometry::Torus(_)
        ) {
            return None;
        }
        let row = serde_json::to_value(geometry).ok()?;
        let triple = |key: &str| -> Option<[f64; 3]> {
            let value = row.get(key)?;
            Some([
                value.get("x")?.as_f64()?,
                value.get("y")?.as_f64()?,
                value.get("z")?.as_f64()?,
            ])
        };
        let number = |key: &str| row.get(key).and_then(Value::as_f64);
        Some(match geometry {
            SolvedSurfaceGeometry::Plane(_) => {
                let normal = triple("normal")?;
                Self::Plane(normal, dot(triple("origin")?, normal))
            }
            SolvedSurfaceGeometry::Cylinder(_) => {
                let (origin, axis) = (triple("origin")?, triple("axis")?);
                Self::Cylinder(
                    axis,
                    along(origin, axis, -dot(origin, axis)),
                    number("radius")?,
                )
            }
            SolvedSurfaceGeometry::Cone(_) => {
                let (origin, axis) = (triple("origin")?, triple("axis")?);
                let (radius, angle) = (number("radius")?, number("half_angle")?);
                if (number("ratio")? - 1.0).abs() > SAME_SURFACE || angle.tan().abs() < 1e-9 {
                    return None;
                }
                let apex = along(origin, axis, -radius / angle.tan());
                let opening = if angle < 0.0 { axis.map(|v| -v) } else { axis };
                Self::Cone(opening, apex, angle.abs())
            }
            SolvedSurfaceGeometry::Sphere(_) => {
                Self::Sphere(triple("center")?, number("radius")?.abs())
            }
            SolvedSurfaceGeometry::Torus(_) => Self::Torus(
                triple("axis")?,
                triple("center")?,
                number("major_radius")?,
                number("minor_radius")?.abs(),
            ),
            _ => return None,
        })
    }

    fn same(&self, other: &Self) -> bool {
        let close = |a: f64, b: f64| (a - b).abs() <= SAME_SURFACE;
        match (self, other) {
            (Self::Plane(a, at), Self::Plane(b, to)) => {
                near(*a, *b) && close(*at, *to) || near(*a, b.map(|v| -v)) && close(*at, -to)
            }
            (Self::Cylinder(a, at, r), Self::Cylinder(b, to, s)) => {
                (near(*a, *b) || near(*a, b.map(|v| -v))) && near(*at, *to) && close(*r, *s)
            }
            (Self::Cone(a, at, angle), Self::Cone(b, to, other)) => {
                near(*a, *b) && near(*at, *to) && close(*angle, *other)
            }
            (Self::Sphere(at, r), Self::Sphere(to, s)) => near(*at, *to) && close(*r, *s),
            (Self::Torus(a, at, ring, tube), Self::Torus(b, to, other, second)) => {
                (near(*a, *b) || near(*a, b.map(|v| -v)))
                    && near(*at, *to)
                    && close(*ring, *other)
                    && close(*tube, *second)
            }
            _ => false,
        }
    }
}

/// The bodies with a face on a torus.
fn with_tori(records: &Topology) -> BTreeSet<String> {
    let surfaces: BTreeSet<&str> = records
        .surfaces
        .iter()
        .filter(|surface| {
            matches!(
                surface.geometry.solved(),
                Some(SolvedSurfaceGeometry::Torus(_))
            )
        })
        .map(|surface| surface.id.as_str())
        .collect();
    let shells: BTreeSet<&str> = records
        .faces
        .iter()
        .filter(|face| surfaces.contains(face.surface.as_str()))
        .map(|face| face.shell.as_str())
        .collect();
    let regions: BTreeSet<&str> = records
        .shells
        .iter()
        .filter(|shell| shells.contains(shell.id.as_str()))
        .map(|shell| shell.region.as_str())
        .collect();
    records
        .regions
        .iter()
        .filter(|region| regions.contains(region.id.as_str()))
        .map(|region| region.body.as_str().to_owned())
        .collect()
}

/// Each body's face count, with adjacent faces of one surface counted once, and as stored. A
/// body with any surface [`Carrier::of`] doesn't read has none.
fn face_counts(records: &Topology) -> BTreeMap<String, (u64, u64)> {
    let regions: BTreeMap<&str, &str> = records
        .regions
        .iter()
        .map(|region| (region.id.as_str(), region.body.as_str()))
        .collect();
    let shells: BTreeMap<&str, &str> = records
        .shells
        .iter()
        .filter_map(|shell| Some((shell.id.as_str(), *regions.get(shell.region.as_str())?)))
        .collect();
    let surfaces: BTreeMap<&str, &SolvedSurfaceGeometry> = records
        .surfaces
        .iter()
        .filter_map(|surface| Some((surface.id.as_str(), surface.geometry.solved()?)))
        .collect();
    let rows: Vec<(&str, Option<Carrier>)> = records
        .faces
        .iter()
        .map(|face| {
            (
                shells.get(face.shell.as_str()).copied().unwrap_or(""),
                surfaces
                    .get(face.surface.as_str())
                    .and_then(|geometry| Carrier::of(geometry)),
            )
        })
        .collect();
    let slots: BTreeMap<&str, usize> = records
        .faces
        .iter()
        .enumerate()
        .map(|(slot, face)| (face.id.as_str(), slot))
        .collect();
    let loops: BTreeMap<&str, usize> = records
        .loops
        .iter()
        .filter_map(|row| Some((row.id.as_str(), *slots.get(row.face.as_str())?)))
        .collect();
    let mut edges: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for coedge in &records.coedges {
        if let Some(slot) = loops.get(coedge.owner_loop.as_str()) {
            edges.entry(coedge.edge.as_str()).or_default().push(*slot);
        }
    }
    // Union of the faces that meet at an edge on one surface.
    let mut parent: Vec<usize> = (0..rows.len()).collect();
    // Each look shortens its path by half, so a long chain of faces stays cheap.
    fn root(parent: &mut [usize], mut at: usize) -> usize {
        while let Some(up) = parent.get(at).copied().filter(|up| *up != at) {
            let above = parent.get(up).copied().unwrap_or(up);
            if let Some(entry) = parent.get_mut(at) {
                *entry = above;
            }
            at = above;
        }
        at
    }
    for slots in edges.values() {
        for pair in slots.windows(2) {
            let [a, b] = pair else { continue };
            let one = match (rows.get(*a), rows.get(*b)) {
                (Some((body, Some(first))), Some((other, Some(second)))) => {
                    body == other && first.same(second)
                }
                _ => false,
            };
            if one {
                let (a, b) = (root(&mut parent, *a), root(&mut parent, *b));
                // The lower slot leads, so a chain never loops.
                if let Some(up) = parent.get_mut(a.max(b)) {
                    *up = a.min(b);
                }
            }
        }
    }
    let mut counts: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    let mut unread: BTreeSet<&str> = BTreeSet::new();
    for (slot, (body, carrier)) in rows.iter().enumerate() {
        if carrier.is_none() {
            unread.insert(*body);
        }
        let count = counts.entry((*body).to_owned()).or_default();
        count.1 = count.1.saturating_add(1);
        if parent.get(slot) == Some(&slot) {
            count.0 = count.0.saturating_add(1);
        }
    }
    counts.retain(|body, _| !unread.contains(body.as_str()));
    counts
}

#[cfg(test)]
mod tests;
