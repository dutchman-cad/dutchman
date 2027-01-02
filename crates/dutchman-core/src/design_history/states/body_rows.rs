//! The records of one geometry by identity, to compare single bodies of two geometries.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{DecodeArena, DecodeContext};
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::schema::EntitySchema;

macro_rules! arenas {
    ($($arena:ident)*) => {
        /// The arena of a record.
        #[derive(Clone, Copy, PartialEq, Eq)]
        #[allow(non_camel_case_types)]
        enum Arena { $($arena,)* }

        /// Every record of `topology` by its identity.
        fn places(topology: &Topology) -> HashMap<&str, (Arena, usize)> {
            // Sized first: growing it hashes every identity of a large state several times.
            let count = [$(topology.$arena.len(),)*].into_iter().fold(0, usize::saturating_add);
            let mut places = HashMap::with_capacity(count);
            $(for (at, row) in topology.$arena.iter().enumerate() {
                places.insert(row.identity(), (Arena::$arena, at));
            })*
            places
        }

        /// Whether two records of one arena are equal.
        fn same_row(arena: Arena, one: (&Topology, usize), other: (&Topology, usize)) -> bool {
            match arena {
                $(Arena::$arena => one.0.$arena.get(one.1) == other.0.$arena.get(other.1),)*
            }
        }

        /// Calls `found` with the identity of each record the row at `at` names. `None` when its
        /// references do not read.
        fn references(
            ctx: &DecodeContext<'_>,
            topology: &Topology,
            (arena, at): (Arena, usize),
            found: &mut dyn FnMut(&str),
        ) -> Option<()> {
            let mut visit = |id: &str| {
                found(id);
                Ok(())
            };
            match arena {
                $(Arena::$arena => topology.$arena.get(at)?.visit_references(ctx, &mut visit),)*
            }
            .ok()
        }
    };
}

arenas! {
    bodies regions shells faces loops coedges edges vertices points surfaces curves subds pcurves
    procedural_surfaces procedural_curves
}

/// The records of a geometry, and what lies in each body, region, shell, face, and loop.
pub(super) struct Rows<'a> {
    topology: &'a Topology,
    places: HashMap<&'a str, (Arena, usize)>,
    children: HashMap<&'a str, Vec<&'a str>>,
}

impl<'a> Rows<'a> {
    pub(super) fn new(topology: &'a Topology) -> Self {
        // Every parent is a record of one of these.
        let parents = [
            topology.bodies.len(),
            topology.regions.len(),
            topology.shells.len(),
            topology.faces.len(),
            topology.loops.len(),
        ];
        let parents = parents.into_iter().fold(0, usize::saturating_add);
        let mut children: HashMap<&str, Vec<&str>> = HashMap::with_capacity(parents);
        let mut add = |parent: &'a str, id: &'a str| children.entry(parent).or_default().push(id);
        for row in &topology.regions {
            add(row.body.as_str(), row.id.as_str());
        }
        for row in &topology.shells {
            add(row.region.as_str(), row.id.as_str());
        }
        for row in &topology.faces {
            add(row.shell.as_str(), row.id.as_str());
        }
        for row in &topology.loops {
            add(row.face.as_str(), row.id.as_str());
        }
        for row in &topology.coedges {
            add(row.owner_loop.as_str(), row.id.as_str());
        }
        Self {
            topology,
            places: places(topology),
            children,
        }
    }

    pub(super) fn holds(&self, id: &str) -> bool {
        self.places.contains_key(id)
    }

    /// Every record that belongs to `body` or that one of them names, itself included. `None`
    /// when the geometry does not hold it or references do not read.
    pub(super) fn reached(&self, body: &str) -> Option<HashSet<String>> {
        let arena = DecodeArena::new();
        let policy = crate::decode::policy();
        let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).ok()?;
        let mut seen: HashSet<String> = HashSet::new();
        let mut queue = vec![body.to_owned()];
        while let Some(id) = queue.pop() {
            if seen.contains(&id) {
                continue;
            }
            let place = *self.places.get(id.as_str())?;
            let inside = self.children.get(id.as_str()).into_iter().flatten();
            queue.extend(inside.map(|child| (*child).to_owned()));
            references(&ctx, self.topology, place, &mut |target| {
                // A record outside the geometry has no row here.
                if self.holds(target) {
                    queue.push(target.to_owned());
                }
            })?;
            seen.insert(id);
        }
        Some(seen)
    }

    /// Whether `other` holds `body` in the same shape: every record that belongs to it or that
    /// one of them names is equal. `None` when references do not read.
    pub(super) fn same_body(&self, other: &Rows<'_>, body: &str) -> Option<bool> {
        let arena = DecodeArena::new();
        let policy = crate::decode::policy();
        let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).ok()?;
        let mut seen: HashSet<String> = HashSet::new();
        let mut queue = vec![body.to_owned()];
        while let Some(id) = queue.pop() {
            if seen.contains(&id) {
                continue;
            }
            let (Some(&(arena, one)), Some(&(kind, two))) =
                (self.places.get(id.as_str()), other.places.get(id.as_str()))
            else {
                return Some(false);
            };
            let inside = self.children.get(id.as_str());
            let there = other.children.get(id.as_str());
            if arena != kind
                || !same_row(arena, (self.topology, one), (other.topology, two))
                || !same_children(inside, there)
            {
                return Some(false);
            }
            queue.extend(
                inside
                    .into_iter()
                    .flatten()
                    .map(|child| (*child).to_owned()),
            );
            let mut same = true;
            references(&ctx, self.topology, (arena, one), &mut |target| {
                // A record outside the geometry has nothing to compare.
                match (self.holds(target), other.holds(target)) {
                    (true, true) => queue.push(target.to_owned()),
                    (false, false) => {}
                    _ => same = false,
                }
            })?;
            if !same {
                return Some(false);
            }
            seen.insert(id);
        }
        Some(true)
    }
}

/// Whether both lists name the same records. Their order is the order of the arenas, which says
/// nothing of the shape.
fn same_children(one: Option<&Vec<&str>>, other: Option<&Vec<&str>>) -> bool {
    if one == other {
        return true;
    }
    let (Some(one), Some(other)) = (one, other) else {
        return false;
    };
    one.len() == other.len() && {
        let mut sorted = [one.clone(), other.clone()];
        sorted.iter_mut().for_each(|ids| ids.sort_unstable());
        let [one, other] = sorted;
        one == other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_body_is_the_same_only_with_every_record_it_reaches() {
        let one = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
        let body = one.bodies[0].id.as_str().to_owned();
        let same = |other: &Topology| Rows::new(&one).same_body(&Rows::new(other), &body);
        assert_eq!(same(&one.clone()), Some(true));

        let mut moved = one.clone();
        moved.surfaces[0].geometry = moved.surfaces[1].geometry.clone();
        assert_eq!(same(&moved), Some(false));

        let mut fewer = one.clone();
        fewer.faces.pop();
        assert_eq!(same(&fewer), Some(false));

        let mut reordered = one.clone();
        reordered.faces.reverse();
        reordered.coedges.reverse();
        assert_eq!(same(&reordered), Some(true));

        let mut gone = one.clone();
        gone.bodies.clear();
        assert_eq!(same(&gone), Some(false));
    }

    #[test]
    fn a_body_reaches_its_own_records_and_none_of_another_body() {
        let one = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
        let text = serde_json::to_string(&one).unwrap();
        let other: Topology =
            serde_json::from_str(&text.replace("synthetic:cube:", "synthetic:other:")).unwrap();
        let mut both = one.clone();
        crate::ir_retain::overlay(&mut both, other.clone());
        let rows = Rows::new(&both);
        for (body, alone) in [(&one.bodies[0], &one), (&other.bodies[0], &other)] {
            let found: std::collections::BTreeSet<String> = rows
                .reached(body.id.as_str())
                .unwrap()
                .into_iter()
                .collect();
            let all: std::collections::BTreeSet<String> = crate::ir_retain::identities(alone)
                .into_iter()
                .map(str::to_owned)
                .collect();
            assert_eq!(found, all);
            let stated = super::super::body_records(&both).unwrap();
            assert!(found.iter().eq(stated[body.id.as_str()].keys()));
        }
        assert!(rows.reached("synthetic:cube:body#missing").is_none());
    }
}
