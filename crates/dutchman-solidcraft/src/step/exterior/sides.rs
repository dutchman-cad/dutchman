//! On which side of a closed shell the material lies, by the directions its faces state.
//!
//! A box around a shell can't tell a cavity from a second piece of the body: a piece in the bend
//! of an angled part lies in that part's box, too. The faces of a cavity look into it, so the
//! volume they enclose is negative.

use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::ids::{BodyId, RegionId, ShellId};
use cadmpeg_ir::topology::{Body, BodyKind, Region};
use cadmpeg_ir::CadIr;
use cadmpeg_measure::reason::UnavailableReason;
use cadmpeg_measure::report::BodyMeasures;
use cadmpeg_measure::value::{Quantity, Reading};
use cadmpeg_measure::{
    state_document, MeasureInput, MeasureOptions, Measurer, Selection, WorkProfile,
};

/// What a closed shell bounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    Material,
    Cavity,
}

/// The side of each of `shells` that can be told for certain. Each is measured as the only shell
/// of a body of its own, so the order they are stored in has no part in it.
pub(super) fn sides(ir: &CadIr, shells: &[ShellId]) -> HashMap<ShellId, Side> {
    measured(ir, shells).unwrap_or_default()
}

fn measured(ir: &CadIr, shells: &[ShellId]) -> Option<HashMap<ShellId, Side>> {
    let mut records = ir.geometry.clone();
    records.bodies.clear();
    records.regions.clear();
    let mut owners = HashMap::new();
    for (at, shell) in shells.iter().enumerate() {
        let body = BodyId::compose(
            &cadmpeg_ir::identity_namespace!("cadir", "shell-sides", "body"),
            at,
        );
        let region = RegionId::compose(
            &cadmpeg_ir::identity_namespace!("cadir", "shell-sides", "region"),
            at,
        );
        records.regions.push(Region::new(
            region.clone(),
            body.clone(),
            vec![shell.clone()],
        ));
        records.bodies.push(Body {
            id: body.clone(),
            kind: BodyKind::Solid,
            transform: None,
            name: None,
            color: None,
            visible: None,
            unstated: None,
        });
        owners.insert(shell, (body, region));
    }
    for shell in &mut records.shells {
        if let Some((_, region)) = owners.get(&shell.id) {
            shell.region = region.clone();
        }
    }
    let document = state_document(ir, records);
    let arena = DecodeArena::new();
    let context = DecodeContext::for_loaded_input(&arena, &DecodePolicy::service(), 0).ok()?;
    let input = MeasureInput {
        ir: &document,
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
    let rows: HashMap<&str, &BodyMeasures> = report
        .bodies()
        .iter()
        .map(|row| (row.body().as_str(), row))
        .collect();
    Some(
        owners
            .into_iter()
            .filter_map(|(shell, (body, _))| Some((shell.clone(), side(rows.get(body.as_str())?)?)))
            .collect(),
    )
}

/// The sign of a shell's volume, when it is larger than the errors stated for it.
fn side(row: &BodyMeasures) -> Option<Side> {
    let (volume, error) = match row.volume().as_ref()? {
        Quantity::Measured(volume) => (
            volume.value().value.get(),
            volume.numeric_error().get() + volume.model_uncertainty().get(),
        ),
        // The measured body states its shell as the outer one. Where all faces agree with each
        // other, only a negative volume conflicts with that.
        Quantity::Unavailable(volume)
            if volume.reason() == UnavailableReason::VolumeOrientationConflict
                && *row.orientation().consistent() == Some(true) =>
        {
            let volume = volume
                .candidates()
                .iter()
                .find(|candidate| candidate.reading() == Reading::FaceSense)?;
            (
                volume.value().value.get(),
                volume.numeric_error().get() + volume.model_uncertainty().get(),
            )
        }
        Quantity::Unavailable(_) => return None,
    };
    if volume > error {
        Some(Side::Material)
    } else if -volume > error {
        Some(Side::Cavity)
    } else {
        None
    }
}
