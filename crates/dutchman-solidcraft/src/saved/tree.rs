//! How the components of a design sit in each other, for a writer that builds each component
//! once and places it.

use std::collections::HashSet;

use dutchman_core::placement::Placement3x4;
use dutchman_core::Error;
use serde_json::Value;

use super::components::{places_components, Components};
use super::{container, format_of, left_out, list, text, unreadable, upgrade};

/// The most occurrences a tree may hold.
const MAX_OCCURRENCES: usize = 10_000;

/// The components that put the asked parts in a design.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SavedTree {
    /// Each component before any component it holds. The design itself (0) is not listed.
    pub components: Vec<SavedComponent>,
}

/// One component and every place it stands.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedComponent {
    /// The component's id in the design.
    pub id: u64,
    pub name: String,
    pub occurrences: Vec<SavedOccurrence>,
}

/// One place a component stands in the component that holds it.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedOccurrence {
    /// The holding component's id; 0 is the design itself.
    pub parent: u64,
    /// Takes the component's coordinates to its parent's: rows of a rotation and a
    /// translation in millimeters.
    pub transform: Placement3x4,
}

/// Reads how the components named by `parts` sit in the design. A component that is not
/// placed is left out.
pub fn tree(bytes: &[u8], parts: &[u64]) -> Result<SavedTree, Error> {
    let mut document = container::document(bytes)?;
    let format = format_of(&document)?;
    upgrade::apply(&mut document, format, &mut Vec::new());
    let marker = document
        .get("marker")
        .and_then(Value::as_u64)
        .map(|marker| usize::try_from(marker).unwrap_or(usize::MAX));
    let hidden: HashSet<u64> = list(&document, "features")
        .iter()
        .enumerate()
        .filter(|(index, row)| places_components(row) && left_out(row, *index, marker).is_some())
        .flat_map(|(_, row)| list(row, "occurrences").iter().filter_map(Value::as_u64))
        .collect();
    let links = Components::of(&document, hidden)
        .links(parts)
        .map_err(unreadable)?;
    if links.iter().map(|(_, places)| places.len()).sum::<usize>() > MAX_OCCURRENCES {
        return Err(unreadable(
            "more than 10000 occurrences are not supported yet",
        ));
    }
    let name = |id: u64| {
        list(&document, "components")
            .iter()
            .find(|c| c.get("id").and_then(Value::as_u64) == Some(id))
            .and_then(|c| text(c, "name"))
            .map_or_else(|| format!("Component {id}"), str::to_owned)
    };
    Ok(SavedTree {
        components: links
            .into_iter()
            .map(|(id, places)| SavedComponent {
                id,
                name: name(id),
                occurrences: places
                    .into_iter()
                    .map(|(parent, transform)| SavedOccurrence { parent, transform })
                    .collect(),
            })
            .collect(),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use dutchman_core::placement::{compose, IDENTITY};

    use super::*;

    /// A quarter turn about Z, then a move, as SolidCraft saves it: by columns.
    const TURNED: &str = "[[0,1,0,0],[-1,0,0,0],[0,0,1,0],[10,0,0,1]]";
    const MOVED: &str = "[[1,0,0,0],[0,1,0,0],[0,0,1,0],[0,5,0,1]]";

    #[test]
    fn a_nested_tree_composes_to_the_readers_placements() {
        let design = format!(
            r#"{{"format": "solidcraft/98", "name": "Two", "features": [
            {{"id": 1, "name": "B", "type": "sphere", "component": 2, "center": [0, 0, 0],
              "radius": "2 mm"}}],
            "components": [{{"id": 2, "name": "Knob", "parent": 3}},
                           {{"id": 3, "name": "Frame", "parent": 0}}],
            "occurrences": [
              {{"id": 1, "component": 2, "parent": 3, "name": "Knob:1", "transform": {MOVED}}},
              {{"id": 2, "component": 3, "parent": 0, "name": "Frame:1", "transform": {TURNED}}},
              {{"id": 3, "component": 3, "parent": 0, "name": "Frame:2"}}]}}"#
        );
        let found = tree(design.as_bytes(), &[2]).unwrap();
        let ids: Vec<u64> = found.components.iter().map(|c| c.id).collect();
        assert_eq!(ids, [3, 2]);
        let part = &super::super::read(design.as_bytes()).unwrap().parts[0];
        let own = found.components[1].occurrences[0].transform;
        let composed: Vec<Placement3x4> = found.components[0]
            .occurrences
            .iter()
            .map(|above| compose(&above.transform, &own))
            .collect();
        let read: Vec<Placement3x4> = part.placements.iter().map(|p| p.transform).collect();
        assert_eq!(composed, read);
        assert_eq!(found.components[0].occurrences[1].transform, IDENTITY);
    }
}
