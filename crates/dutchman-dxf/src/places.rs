//! Where annotations lie on their sheet.
//!
//! An annotation on a view uses two frames. Its text, its leader's path, and its line directions
//! are in millimeters of the sheet from the view's origin, and the view's own turn does not turn
//! them. Its reference points and a balloon's tip are points of the view: they take the view's
//! scale and its turn.

use std::collections::BTreeMap;

use cadmpeg_ir::drawings::{Drawing, DrawingDefinition};
use cadmpeg_ir::pmi::{Placement, PmiAnnotation, PmiDefinition};
use dutchman_core::drawing::{locate, Arena, Frame, MAX_DEPTH};

/// An annotation's place on its sheet.
pub(crate) struct Spot<'a> {
    pub sheet: &'a Drawing,
    /// The sheet, view, group, or clip it lies on.
    pub host: &'a Drawing,
    /// The point it is placed at, on the sheet.
    pub at: Option<[f64; 2]>,
    /// The turn of its text on the sheet, in radians.
    pub angle: f64,
    /// The scale of the view it lies on; 1 on anything else.
    pub scale: f64,
    /// Whether the source states a position for everything it lies on.
    pub placed: bool,
    axes: Frame,
    turned: Frame,
}

impl Spot<'_> {
    /// A point in millimeters of the sheet from the host's origin, on the sheet.
    pub(crate) fn beside(&self, at: [f64; 2]) -> [f64; 2] {
        self.axes.apply(at)
    }

    /// A point of the view, on the sheet.
    pub(crate) fn in_view(&self, [x, y]: [f64; 2]) -> [f64; 2] {
        self.turned.apply([x * self.scale, y * self.scale])
    }

    /// The turn of the axes that line directions are measured from, in radians.
    pub(crate) fn axes_angle(&self) -> f64 {
        self.axes.angle
    }
}

/// The place of a drawn annotation, or `None` for one that lies on no sheet.
pub(crate) fn spot<'a>(
    arena: &Arena<'a>,
    annotations: &BTreeMap<&'a str, &'a PmiAnnotation>,
    annotation: &'a PmiAnnotation,
) -> Option<Spot<'a>> {
    let located = locate(arena, annotations, annotation, 0)?;
    let host = host(arena, annotations, annotation)?;
    let view = matches!(host.definition, DrawingDefinition::View(_));
    let turned = located.frame;
    let own_turn = arena
        .listing(host.id.as_str())
        .and_then(|(_, placed)| placed.rotation)
        .filter(|_| view)
        .map_or(0.0, |turn| turn.get());
    let axes = Frame {
        origin: turned.origin,
        angle: turned.angle - own_turn,
    };
    Some(Spot {
        sheet: located.sheet,
        host,
        at: located.at.map(|at| axes.apply(at)),
        angle: axes.angle + located.rotation.unwrap_or(0.0),
        scale: view
            .then(|| arena.scale(host, located.sheet))
            .flatten()
            .unwrap_or(1.0),
        placed: placed(arena, host),
        axes,
        turned,
    })
}

/// The drawing record an annotation lies on, by way of the annotations it is offset from.
fn host<'a>(
    arena: &Arena<'a>,
    annotations: &BTreeMap<&'a str, &'a PmiAnnotation>,
    annotation: &'a PmiAnnotation,
) -> Option<&'a Drawing> {
    let mut current = annotation;
    for _ in 0..=MAX_DEPTH {
        let PmiDefinition::Presentation(presentation) = &current.definition else {
            return None;
        };
        match presentation.placement.as_ref()? {
            Placement::Drawing { on, .. } => return arena.by_id.get(on.as_str()).copied(),
            Placement::Annotation { on, .. } => {
                current = annotations.get(on.as_str()).copied()?;
            }
            _ => return None,
        }
    }
    None
}

/// Whether every listing from the sheet down to `drawing` states a position.
fn placed(arena: &Arena<'_>, drawing: &Drawing) -> bool {
    let mut current = drawing;
    for _ in 0..MAX_DEPTH {
        if matches!(current.definition, DrawingDefinition::Sheet(_)) {
            return true;
        }
        match arena.listing(current.id.as_str()) {
            Some((lister, placed)) if placed.position.is_some() => current = lister,
            _ => return false,
        }
    }
    false
}
