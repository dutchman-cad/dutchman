//! Name the SolidWorks assemblies that hold bodies of their own beside their parts.
//!
//! A cut or hole made in an assembly leaves the file of the part as it is. The assembly then
//! holds the part with the cut as a body of its own, and cadmpeg does not say which part that is.
use crate::report::MissingGeometry;
use crate::Report;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::products::ProductDefinitionKind;
use cadmpeg_ir::topology::BodyKind;

/// Records each assembly in `ir` that places components and holds bodies itself as incomplete:
/// those bodies and the whole parts are both there. Loose curves are no part with a cut.
pub(crate) fn record(ir: &CadIr, report: &mut Report) {
    for definition in &ir.model.product_definitions {
        if definition.kind != Some(ProductDefinitionKind::Assembly)
            || definition.occurrences.is_empty()
        {
            continue;
        }
        let held = ir
            .geometry
            .bodies
            .iter()
            .filter(|body| body.kind != BodyKind::Wire && definition.bodies.contains(&body.id))
            .count();
        if held == 0 {
            continue;
        }
        report.record_missing_geometry(MissingGeometry {
            name: definition
                .source_name
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_default(),
            assembly_bodies: u64::try_from(held).unwrap_or(u64::MAX),
            ..MissingGeometry::default()
        });
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::hidden::tests::two_cubes;
    use serde_json::json;

    /// An assembly file with two cubes, `own` of them its own, and the places of its parts.
    fn assembly(own: usize, parts: usize) -> CadIr {
        let model = two_cubes(None);
        let mut wire = crate::ir_wire::to_value(&model.ir).unwrap();
        let bodies = wire["geometry"]["bodies"].as_array().unwrap();
        let ids: Vec<_> = bodies.iter().map(|body| body["id"].clone()).collect();
        let places: Vec<_> = (0..parts)
            .map(|at| format!("sldprt:assembly:occurrence#{at}"))
            .collect();
        wire["model"]["occurrences"] = places
            .iter()
            .enumerate()
            .map(|(at, id)| {
                json!({"id": id, "ordinal": at, "name": format!("Plate-{at}"),
                    "parent": {"kind": "root"}, "scale": [1, 1, 1],
                    "prototype": {"kind": "external", "object": "Default",
                        "document": {"kind": "path", "path": "Plate.SLDPRT"}},
                    "transform": [[1, 0, 0, 30 * at], [0, 1, 0, 0], [0, 0, 1, 0]]})
            })
            .collect();
        wire["model"]["product_definitions"] = json!([
            {"id": "sldprt:assembly:model#2", "kind": "assembly", "source_name": "Drilled",
                "bodies": ids[..own], "occurrences": places, "bom_properties": {}},
            // A part that is saved inside the assembly.
            {"id": "sldprt:assembly:model#3", "kind": "part", "source_name": "Pin",
                "bodies": ids[own..], "bom_properties": {}},
        ]);
        crate::test_products::read(&wire)
    }

    fn said(own: usize, parts: usize) -> Option<String> {
        let mut report = Report::default();
        record(&assembly(own, parts), &mut report);
        report.incomplete_message()
    }

    #[test]
    fn loose_curves_of_the_assembly_are_no_parts() {
        let mut ir = assembly(2, 2);
        for (at, held) in [(0, Some("holds 1 body itself")), (1, None)] {
            ir.geometry.bodies[at].kind = BodyKind::Wire;
            let mut report = Report::default();
            record(&ir, &mut report);
            let said = report.incomplete_message();
            assert_eq!(said.is_some(), held.is_some(), "{said:?}");
            assert!(held.is_none_or(|held| said.unwrap().contains(held)));
        }
    }

    #[test]
    fn an_assembly_with_parts_and_bodies_of_its_own_is_named() {
        let one = said(1, 2).unwrap();
        assert!(
            one.contains("the assembly \"Drilled\" holds 1 body itself"),
            "{one}"
        );
        assert!(
            one.contains("the part without the cut is then here too"),
            "{one}"
        );
        let two = said(2, 1).unwrap();
        assert!(two.contains("holds 2 bodies itself"), "{two}");
        assert!(
            two.contains("the parts without the cut are then here too"),
            "{two}"
        );
    }

    #[test]
    fn a_part_saved_in_the_assembly_or_bodies_without_parts_are_not() {
        assert_eq!(said(0, 2), None);
        assert_eq!(said(2, 0), None);
    }
}
