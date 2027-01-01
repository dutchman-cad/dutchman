//! `dutchman-readable`: a complete module that writes a design as a text a person can read.
//!
//! It shows the parts a writer usually needs: sizes with their parameters, the boundary of a
//! profile in model coordinates, picked edges, instances over all levels of an assembly, and a
//! report on every step. A step it has no words for is dropped, and the report says so. What it
//! leaves out of the steps it does have words for is in a note.
//!
//! ```sh
//! cargo build -p dutchman-module --example dutchman-readable
//! dutchman module write part.FCStd --with ./target/debug/examples/dutchman-readable --out part.txt
//! ```

use std::fmt::Write;
use std::path::Path;
use std::process::ExitCode;

use dutchman_module::assembly::{Assembly, JointSide, Placement};
use dutchman_module::contract::{Kept, Severity};
use dutchman_module::geometry::{walk, Role};
use dutchman_module::history::{
    Blend, BlendSize, BodySet, ChainStart, Effect, EffectResult, Extrude, ExtrudeEnd, ExtrudeStart,
    ExtrudeUntil, FaceAndOffset, History, Hole, HoleBottom, HoleEnd, HoleHead, Known, Operation,
    ParameterValue, Pick, Profile, Revolve, Sketch, Step, Turn, VariableRadius,
};
use dutchman_module::{Dimension, Error, Handover, Info, Module, Report, Unit, Vec3};

/// The module. It is `pub` for its test, `tests/readable.rs`.
pub struct Readable;

fn main() -> ExitCode {
    dutchman_module::main(&Readable)
}

impl Module for Readable {
    fn info(&self) -> Info {
        Info::new("readable", env!("CARGO_PKG_VERSION"))
            .display_name("Readable text")
            .writes(&["txt"])
            .takes_assemblies()
    }

    fn write(&self, design: &Handover, out: &Path, report: &mut Report) -> Result<(), Error> {
        let mut text = String::new();
        let history = design.history();
        writeln!(text, "{}", design.manifest().name)?;
        writeln!(text, "Read from {}.", history.source.format)?;
        writeln!(text, "Lengths are in mm and angles in degrees.")?;
        if let Some(reason) = &history.reason {
            writeln!(text, "There are no steps: {reason}")?;
        }
        parameters(&mut text, history)?;
        steps(&mut text, history, report)?;
        bodies(&mut text, history)?;
        instances(&mut text, design, report)?;
        notes(&mut text, history)?;
        report.note(
            Severity::Dropped,
            "This text describes the design and holds no shape. Of a sketch it has the number of \
             curves, and of a boundary where each curve begins. Colors, the source's own options, \
             and the details of threads are left out.",
        );
        // Every step can have its line, and the text still isn't the whole history.
        report.keeps_at_most(Kept::Partly);
        std::fs::write(out, text).map_err(|err| Error::from(err).at(out.display()))
    }
}

fn parameters(text: &mut String, history: &History) -> Result<(), Error> {
    if history.parameters.is_empty() {
        return Ok(());
    }
    writeln!(text, "\nParameters")?;
    for parameter in &history.parameters {
        let name = parameter.name.as_deref().unwrap_or(&parameter.id);
        let value = match &parameter.value {
            ParameterValue::Number(value) => number(*value, parameter.unit.as_ref()),
            ParameterValue::Boolean(value) => value.to_string(),
            ParameterValue::Text(value) => format!("{value:?}"),
            ParameterValue::NotStated => "not stated".to_owned(),
            ParameterValue::Unknown(value) => value.to_string(),
        };
        write!(text, "  {name} = {value}")?;
        if let Some(expression) = &parameter.expression {
            write!(text, ", from {expression}")?;
        }
        writeln!(text)?;
    }
    Ok(())
}

fn steps(text: &mut String, history: &History, report: &mut Report) -> Result<(), Error> {
    writeln!(text, "\nSteps")?;
    for (number, step) in history.steps.iter().enumerate() {
        write!(text, "  {}. {}", number + 1, step.name)?;
        if step.suppressed == Some(true) {
            write!(text, " (suppressed)")?;
        }
        if step.rolled_back {
            write!(text, " (rolled back)")?;
        }
        // The details are written apart, so a step that fails halfway leaves nothing behind.
        match describe(history, step) {
            Ok(Some(details)) => {
                writeln!(text, ": {details}")?;
                report.mapped(&step.id);
            }
            Ok(None) => {
                let kind = step.operation.kind().replace('_', " ");
                writeln!(text, ": {kind}, not described here")?;
                report.dropped(
                    &step.id,
                    format!("This module has no words for this kind of step yet ({kind})."),
                );
            }
            Err(why) => {
                writeln!(text, ": not read. {why}")?;
                report.dropped(&step.id, why.to_string());
            }
        }
    }
    Ok(())
}

/// What a step does, in words. `None`: this example has no words for it.
fn describe(history: &History, step: &Step) -> Result<Option<String>, Error> {
    // Ask this first. It covers the steps Dutchman could not read and the kinds that are newer
    // than this module.
    if let Some(why) = step.operation.unread_reason() {
        return Err(why.into());
    }
    Ok(Some(match &step.operation {
        Operation::Sketch(whole) => {
            let sketch = sketch(history, &whole.sketch)?;
            format!(
                "sketch with {} curves and {} constraints",
                sketch.curves.len(),
                sketch.constraints.len()
            )
        }
        Operation::Extrude(extrude) => describe_extrude(history, extrude)?,
        Operation::Revolve(revolve) => describe_revolve(history, revolve)?,
        Operation::Fillet(blend) | Operation::VariableFillet(blend) => {
            describe_blend("round", blend)?
        }
        Operation::Chamfer(blend) => describe_blend("bevel", blend)?,
        Operation::Hole(hole) => describe_hole(hole)?,
        Operation::Plane(plane) => format!("plane through {}", point(plane.plane.origin)),
        Operation::Axis(axis) => format!(
            "axis through {} along {}",
            point(axis.axis.through),
            point(axis.axis.direction)
        ),
        Operation::Point(at) => format!("point at {}", point(at.at)),
        Operation::StoredShape => "a shape without steps".to_owned(),
        Operation::NoShape(step) => format!("changes no shape ({})", step.source_kind),
        Operation::ThinExtrudeTwoWalls(_) => return Ok(None), // Leaves out thin extrude two walls.
        Operation::DraftSets(_) => return Ok(None), // Leaves out draft sets.
        Operation::HoleWithExit(_) => return Ok(None), // Leaves out hole with exit.
        Operation::HoleBothSides(_) => return Ok(None), // Leaves out hole both sides.
        Operation::SheetFromSolid(_) => return Ok(None), // Leaves out sheet from solid.
        Operation::SheetPartialFlange(_) => return Ok(None), // Leaves out sheet partial flange.
        Operation::SheetMiteredFlange(_) => return Ok(None), // Leaves out sheet mitered flange.
        Operation::SheetProfileFlange(_) => return Ok(None), // Leaves out sheet profile flange.
        Operation::SheetFold(_) => return Ok(None), // Leaves out sheet fold.
        Operation::SheetRip(_) => return Ok(None), // Leaves out sheet rip.
        Operation::SheetCornerSeam(_) => return Ok(None), // Leaves out sheet corner seam.
        Operation::SplitAndKeep(_) => return Ok(None), // Leaves out split and keep.
        Operation::MoveBodiesInOrder(_) => return Ok(None), // Leaves out move bodies in order.
        Operation::ScaleBodies(_) => return Ok(None), // Leaves out scale bodies.
        Operation::ConicalCoil(_) => return Ok(None), // Leaves out conical coil.
        Operation::SpiralCoil(_) => return Ok(None), // Leaves out spiral coil.
        Operation::ConicalHelicalSweep(_) => return Ok(None), // Leaves out conical helical sweep.
        Operation::SpiralSweep(_) => return Ok(None), // Leaves out spiral sweep.
        _ => return Ok(None),
    }))
}

fn describe_extrude(history: &History, extrude: &Extrude) -> Result<String, Error> {
    let mut text = format!(
        "{} {}",
        effect_word(&extrude.effect.result),
        end_words(&extrude.first)?
    );
    if extrude.symmetric {
        text.push_str(" to both sides alike");
    }
    if let Some(second) = &extrude.second {
        write!(text, ", and {} the other way", end_words(second)?)?;
    }
    match extrude.direction {
        Some(direction) => write!(text, ", along {}", point(direction))?,
        // The profile is a face, and the extrusion goes the way that face looks.
        None => text.push_str(", the way its face looks"),
    }
    match &extrude.start {
        ExtrudeStart::Profile => {}
        ExtrudeStart::Offset(start) => {
            write!(
                text,
                ", starting {} from the profile",
                size(&start.distance)
            )?;
        }
        ExtrudeStart::Face(at) => write!(text, ", starting at {}", face_words(at))?,
        ExtrudeStart::Plane(plane) => {
            write!(
                text,
                ", starting at the plane at {}",
                point(plane.plane.origin)
            )?;
        }
        ExtrudeStart::Unknown(other) => return Err(newer(&other.kind)),
    }
    if extrude.solid == Some(false) {
        text.push_str(", as a surface");
    }
    match extrude.holes_taper_with_outside {
        Some(true) => text.push_str(", with holes that taper like the outside"),
        Some(false) => text.push_str(", with holes that do not taper like the outside"),
        None => {}
    }
    text.push_str(&body_words(&extrude.effect));
    text.push_str(&profile_words(history, &extrude.profile)?);
    Ok(text)
}

fn end_words(end: &ExtrudeEnd) -> Result<String, Error> {
    let mut text = match &end.until {
        ExtrudeUntil::Distance(end) => format!("by {}", size(&end.distance)),
        ExtrudeUntil::ThroughAll => "through everything".to_owned(),
        ExtrudeUntil::Next => "up to the next face".to_owned(),
        ExtrudeUntil::Face(at) => format!("up to {}", face_words(at)),
        ExtrudeUntil::Plane(plane) => format!("up to the plane at {}", point(plane.plane.origin)),
        ExtrudeUntil::Point(at) => format!("up to {}", point(at.at)),
        ExtrudeUntil::Unknown(other) => return Err(newer(&other.kind)),
    };
    if let Some(taper) = &end.taper {
        write!(text, " with a taper of {}", size(taper))?;
    }
    Ok(text)
}

fn describe_revolve(history: &History, revolve: &Revolve) -> Result<String, Error> {
    let mut text = format!(
        "{} by turning {}",
        effect_word(&revolve.effect.result),
        turn_words(&revolve.first)?
    );
    if revolve.symmetric {
        text.push_str(" to both sides alike");
    }
    if let Some(second) = &revolve.second {
        write!(text, ", and {} the other way", turn_words(second)?)?;
    }
    if revolve.solid == Some(false) {
        text.push_str(", as a surface,");
    }
    write!(
        text,
        " about the axis through {} along {}",
        point(revolve.axis.through),
        point(revolve.axis.direction)
    )?;
    text.push_str(&body_words(&revolve.effect));
    text.push_str(&profile_words(history, &revolve.profile)?);
    Ok(text)
}

fn turn_words(turn: &Turn) -> Result<String, Error> {
    match turn {
        Turn::Angle(turn) => Ok(size(&turn.angle)),
        Turn::Next => Ok("up to the next face".to_owned()),
        Turn::Unknown(other) => Err(newer(&other.kind)),
    }
}

fn describe_blend(verb: &str, blend: &Blend) -> Result<String, Error> {
    let mut text = String::new();
    for set in &blend.sets {
        let amount = match &set.size {
            BlendSize::Radius(size_of) => format!("radius {}", size(&size_of.radius)),
            BlendSize::Chord(size_of) => format!("chord {}", size(&size_of.length)),
            BlendSize::Distance(size_of) => size(&size_of.distance),
            BlendSize::TwoDistances(size_of) => {
                format!("{} and {}", size(&size_of.first), size(&size_of.second))
            }
            BlendSize::DistanceAndAngle(size_of) => {
                format!("{} at {}", size(&size_of.distance), size(&size_of.angle))
            }
            BlendSize::Variable(size_of) => variable_words(size_of)?,
            BlendSize::Unknown(other) => return Err(newer(&other.kind)),
        };
        if !text.is_empty() {
            text.push_str("; ");
        }
        write!(text, "{verb} {} edges with {amount}", set.edges.len())?;
        if set.flipped == Some(true) {
            text.push_str(", with its two sides swapped");
        }
        if set.along_tangent_edges {
            text.push_str(", and every edge that continues them smoothly");
        }
        for edge in &set.edges {
            write!(text, "\n       {}", edge_words(edge))?;
        }
    }
    Ok(text)
}

/// The radii along a chain of edges, and where the chain starts.
fn variable_words(size_of: &VariableRadius) -> Result<String, Error> {
    let mut text = format!("a radius that changes ({})", size_of.between);
    match &size_of.start {
        ChainStart::FirstEdgeStart => {}
        ChainStart::Vertex(at) => write!(text, " from {}", point(at.at))?,
        ChainStart::Unknown(other) => return Err(newer(&other.kind)),
    }
    for station in &size_of.stations {
        let along = match &station.at.edge {
            Some(edge) => edge_words(edge),
            None => station.at.along.to_string(),
        };
        let (radius, at) = (size(&station.radius), short(station.at.fraction));
        write!(text, ", {radius} at {at} of the {along}")?;
    }
    Ok(text)
}

fn edge_words(pick: &Pick) -> String {
    // A pick that isn't stored can still say something about itself.
    let ends = pick.edge.as_ref().and_then(|edge| edge.ends());
    let place = match ends {
        Some((start, end)) => format!("edge from {} to {}", point(start), point(end)),
        None => "edge we don't know the place of".to_owned(),
    };
    match (&pick.known, &pick.reason) {
        (Known::Stored, _) | (_, None) => place,
        (_, Some(reason)) => format!("{place} ({reason})"),
    }
}

/// The faces something starts or ends at, and how far from them.
fn face_words(at: &FaceAndOffset) -> String {
    let faces = picked_faces(&at.faces);
    match &at.offset {
        Some(offset) => format!("{} from {faces}", size(offset)),
        None => faces,
    }
}

fn picked_faces(faces: &[Pick]) -> String {
    let each: Vec<String> = faces.iter().map(picked_face).collect();
    if each.is_empty() {
        return "a face that is not stated".to_owned();
    }
    each.join(" and ")
}

fn picked_face(pick: &Pick) -> String {
    let place = match pick.face.as_ref().and_then(|face| face.point) {
        Some(at) => format!("the face at {}", point(at)),
        None => "a face we don't know the place of".to_owned(),
    };
    match (&pick.known, &pick.reason) {
        (Known::Stored, _) | (_, None) => place,
        (_, Some(reason)) => format!("{place} ({reason})"),
    }
}

fn describe_hole(hole: &Hole) -> Result<String, Error> {
    let end = match &hole.end {
        HoleEnd::Distance(end) => format!("{} deep", size(&end.distance)),
        HoleEnd::ThroughAll => "through everything".to_owned(),
        HoleEnd::Next => "up to the next face".to_owned(),
        HoleEnd::Unknown(other) => return Err(newer(&other.kind)),
    };
    let wide = match &hole.diameter {
        Some(diameter) => size(diameter),
        None => "a diameter that is not stated".to_owned(),
    };
    let mut text = format!("{} holes, {wide}, {end}", hole.places.len());
    match &hole.head {
        None => {}
        Some(HoleHead::Counterbore(head)) => write!(
            text,
            ", with a counterbore {} wide and {} deep",
            size(&head.diameter),
            size(&head.depth)
        )?,
        Some(HoleHead::Countersink(head)) => write!(
            text,
            ", with a countersink {} wide at {}",
            size(&head.diameter),
            size(&head.angle)
        )?,
        Some(HoleHead::Unknown(other)) => return Err(newer(&other.kind)),
    }
    match &hole.bottom {
        None => {}
        Some(HoleBottom::Flat) => text.push_str(", with a flat bottom"),
        Some(HoleBottom::Cone(cone)) => {
            text.push_str(", with a cone at its bottom");
            if let Some(angle) = &cone.angle {
                write!(text, " of {}", size(angle))?;
            }
            match cone.depth_includes_cone {
                Some(true) => text.push_str(" inside the depth"),
                Some(false) => text.push_str(" below the depth"),
                None => {}
            }
        }
        Some(HoleBottom::Unknown(other)) => return Err(newer(&other.kind)),
    }
    if hole.has_thread() {
        text.push_str(", threaded");
    }
    if let Some(faces) = &hole.start_faces {
        write!(text, ", starting on {}", picked_faces(faces))?;
    }
    text.push_str(&body_words(&hole.effect));
    for place in &hole.places {
        let (at, direction) = (point(place.at), point(place.direction));
        write!(text, "\n       at {at} along {direction}")?;
    }
    Ok(text)
}

/// The boundaries of a profile, each with its corners in the model.
fn profile_words(history: &History, profile: &Profile) -> Result<String, Error> {
    match profile {
        Profile::Areas(_) | Profile::Boundaries(_) => {}
        Profile::Curves(open) => {
            return Ok(format!(", from {} curves of a sketch", open.curves.len()));
        }
        Profile::Curves3d(open) => {
            return Ok(format!(", from {} curves of a 3D sketch", open.curves.len()));
        }
        Profile::Faces(picked) => {
            return Ok(format!(", from {}", picked_faces(&picked.faces)));
        }
        Profile::Unknown(other) => return Err(newer(&other.kind)),
    }
    let rings = profile.rings().unwrap_or_default();
    let sketch = sketch(history, profile.sketch().unwrap_or_default())?;
    let mut text = String::new();
    for ring in rings {
        let what = match ring.role {
            Role::Outer => "outside",
            Role::Hole => "hole",
            Role::EvenOdd => "boundary",
        };
        write!(text, "\n       {what}:")?;
        // `walk` checks the pieces, and gives them in order with their points.
        for piece in walk(sketch, ring.pieces)? {
            let start = match &sketch.plane {
                Some(plane) => point(plane.to_model(piece.start)),
                None => format!("sketch {:?}", piece.start),
            };
            write!(text, " {} from {start};", piece.curve.shape.kind())?;
        }
    }
    Ok(text)
}

fn bodies(text: &mut String, history: &History) -> Result<(), Error> {
    if history.bodies.is_empty() {
        return Ok(());
    }
    writeln!(text, "\nBodies")?;
    for body in &history.bodies {
        let name = body.name.as_deref().unwrap_or(&body.id);
        write!(text, "  {name}: {}", body.kind.kind())?;
        let material = body.material.as_ref().and_then(|of| of.name.as_deref());
        if let Some(material) = material {
            write!(text, " of {material}")?;
        }
        writeln!(text)?;
    }
    Ok(())
}

/// Every instance of an assembly, over all levels, with its place in the top one, and then what
/// holds them together.
fn instances(text: &mut String, design: &Handover, report: &mut Report) -> Result<(), Error> {
    let Some(assembly) = design.assembly() else {
        return Ok(());
    };
    writeln!(text, "\nInstances")?;
    let mut lost = 0;
    for instance in design.placed_instances()? {
        let indent = "  ".repeat(instance.path.len());
        let id = instance.path.last().map_or("", String::as_str);
        write!(text, "{indent}{}", instance.name.as_deref().unwrap_or(id))?;
        if instance.visible == Some(false) {
            write!(text, " (hidden)")?;
        }
        match (instance.placement, instance.unplaced) {
            (Some(place), _) => text.push_str(&place_words(&place)),
            (None, why) => {
                lost += 1;
                write!(text, ", no place: {}", why.unwrap_or_default())?;
            }
        }
        if let Some(why) = instance.part.and_then(|part| part.reason) {
            write!(text, ", part not read: {why}")?;
        }
        writeln!(text)?;
    }
    if lost > 0 {
        report.note(
            Severity::Dropped,
            format!("{lost} instances have no place. The text says why."),
        );
    }
    joints(text, assembly)?;
    report.note(
        Severity::Dropped,
        "The steps and joints inside the parts of this assembly are not in the text. Of its own \
         joints, the positions and limits are left out.",
    );
    Ok(())
}

fn place_words(place: &Placement) -> String {
    let mut text = format!(" at {}", point(place.origin));
    let level = Placement::IDENTITY;
    if (place.x_axis, place.y_axis, place.z_axis) != (level.x_axis, level.y_axis, level.z_axis) {
        let [x, y, z] = [place.x_axis, place.y_axis, place.z_axis].map(point);
        text.push_str(&format!(", with its axes along {x}, {y}, and {z}"));
    }
    text
}

/// What holds the instances of the assembly itself together.
fn joints(text: &mut String, assembly: &Assembly) -> Result<(), Error> {
    if let Some(id) = &assembly.own_part {
        let name = assembly.part(id).map_or(id, |part| &part.name);
        writeln!(text, "  The assembly's own bodies are in {name}.")?;
    }
    for path in &assembly.held {
        writeln!(text, "  {} is held where it is.", path_words(path))?;
    }
    let left_out = assembly
        .held_in_source
        .unwrap_or_default()
        .saturating_sub(assembly.held.len() as u64);
    if left_out > 0 {
        writeln!(text, "  {left_out} more are held, not known which.")?;
    }
    for path in &assembly.grounded {
        writeln!(text, "  {} is fixed to the ground.", path_words(path))?;
    }
    writeln!(text, "\nJoints")?;
    if assembly.joint_list.is_empty() {
        writeln!(text, "  None were found. The file can still have some.")?;
    }
    for joint in &assembly.joint_list {
        let name = joint.name.as_deref().unwrap_or(&joint.id);
        let kind = joint.joint_type.as_ref().map_or("unknown", |one| one.as_str());
        write!(text, "  {name}: {}", kind.replace('_', " "))?;
        if let (Some(first), Some(second)) = (&joint.first, &joint.second) {
            write!(text, " from {} to {}", side_words(first), side_words(second))?;
        }
        if joint.suppressed == Some(true) {
            write!(text, " (suppressed)")?;
        }
        if let Some(why) = &joint.reason {
            write!(text, ", not read: {why}")?;
        }
        writeln!(text)?;
    }
    Ok(())
}

fn side_words(side: &JointSide) -> String {
    let instance = path_words(&side.instance);
    match &side.frame {
        Some(frame) => format!(
            "{instance} at {} along {}",
            point(frame.origin),
            point(frame.axis)
        ),
        None => instance,
    }
}

/// An empty path is the assembly itself.
fn path_words(path: &[String]) -> String {
    if path.is_empty() {
        return "the assembly".to_owned();
    }
    path.join("/")
}

fn notes(text: &mut String, history: &History) -> Result<(), Error> {
    if history.notes.is_empty() {
        return Ok(());
    }
    writeln!(text, "\nNotes from reading the file")?;
    for note in &history.notes {
        writeln!(text, "  {}: {}", note.severity, note.message)?;
    }
    Ok(())
}

fn sketch<'a>(history: &'a History, id: &str) -> Result<&'a Sketch, Error> {
    history
        .sketch(id)
        .ok_or_else(|| format!("The sketch {id:?} is not in the history.").into())
}

fn newer(kind: &str) -> Error {
    Error::new(format!("This module does not know {kind:?} yet."))
}

fn effect_word(result: &EffectResult) -> &str {
    match result {
        EffectResult::NewBody => "make a body",
        EffectResult::Join => "add",
        EffectResult::Cut => "cut",
        EffectResult::Intersect => "keep what is shared",
        // The source doesn't say, so this doesn't either.
        EffectResult::NotStated | EffectResult::Unknown(_) => "add or cut (not stated which)",
    }
}

/// Which bodies a step acts on. A new body has none.
fn body_words(effect: &Effect) -> String {
    match &effect.bodies {
        _ if effect.result == EffectResult::NewBody => String::new(),
        Some(BodySet::All) => ", on every body".to_owned(),
        Some(BodySet::Listed(bodies)) => format!(", on the bodies {}", bodies.ids.join(", ")),
        // Something is stated here, and nobody can say what. The text says so.
        Some(BodySet::Unread | BodySet::Unknown(_)) => {
            ", on bodies that could not be read".to_owned()
        }
        Some(BodySet::No) | None => ", on bodies the file does not state".to_owned(),
    }
}

fn size(size: &Dimension) -> String {
    number(size.value, Some(&size.unit))
}

fn number(value: f64, unit: Option<&Unit>) -> String {
    match unit {
        Some(Unit::Millimeters) => format!("{} mm", short(value)),
        Some(Unit::Radians) => format!("{}°", short(value.to_degrees())),
        Some(Unit::None) | None => short(value),
        Some(Unit::Unknown(unit)) => format!("{} {unit}", short(value)),
    }
}

/// Up to four decimals, and never `-0`.
fn short(value: f64) -> String {
    let rounded = (value * 10_000.0).round() / 10_000.0;
    format!("{}", rounded + 0.0)
}

fn point([x, y, z]: Vec3) -> String {
    format!("({}, {}, {})", short(x), short(y), short(z))
}
