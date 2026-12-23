//! The parts of an assembly, each shared until it is changed: a writer that admits placements
//! takes an unchanged part as it is instead of copying its geometry and history. Reading gives
//! `&Model` and changing gives `&mut Model`, as a `Vec<Model>` does.

use std::sync::Arc;

use crate::Model;

/// The parts of an [`Assembly`](super::Assembly), in order.
#[derive(Clone, Default)]
pub struct Parts(Vec<Arc<Model>>);

/// The parts, borrowed.
pub type Iter<'a> =
    std::iter::Map<std::slice::Iter<'a, Arc<Model>>, fn(&'a Arc<Model>) -> &'a Model>;
/// The parts, to change; a shared part is copied first.
pub type IterMut<'a> =
    std::iter::Map<std::slice::IterMut<'a, Arc<Model>>, fn(&'a mut Arc<Model>) -> &'a mut Model>;
/// The parts, by value; a shared part is copied.
pub type IntoIter = std::iter::Map<std::vec::IntoIter<Arc<Model>>, fn(Arc<Model>) -> Model>;

fn borrowed(part: &Arc<Model>) -> &Model {
    part
}

fn changed(part: &mut Arc<Model>) -> &mut Model {
    Arc::make_mut(part)
}

fn taken(part: Arc<Model>) -> Model {
    Arc::unwrap_or_clone(part)
}

impl Parts {
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> Iter<'_> {
        self.0.iter().map(borrowed)
    }

    pub fn iter_mut(&mut self) -> IterMut<'_> {
        self.0.iter_mut().map(changed)
    }

    pub fn get(&self, index: usize) -> Option<&Model> {
        self.0.get(index).map(borrowed)
    }

    pub fn get_mut(&mut self, index: usize) -> Option<&mut Model> {
        self.0.get_mut(index).map(changed)
    }

    pub fn first(&self) -> Option<&Model> {
        self.0.first().map(borrowed)
    }

    pub fn last(&self) -> Option<&Model> {
        self.0.last().map(borrowed)
    }

    pub fn push(&mut self, part: Model) {
        self.0.push(Arc::new(part));
    }

    /// Adds `from`'s part `index` without copying it; nothing when `from` has no such part.
    pub fn push_shared(&mut self, from: &Parts, index: usize) {
        self.0.extend(from.0.get(index).cloned());
    }

    /// Replaces part `index`, without copying what it replaces; nothing when there is none.
    pub fn set(&mut self, index: usize, part: Model) {
        if let Some(slot) = self.0.get_mut(index) {
            *slot = Arc::new(part);
        }
    }

    /// Inserts `part` before part `index`, as [`Vec::insert`] does.
    pub fn insert(&mut self, index: usize, part: Model) {
        self.0.insert(index, Arc::new(part));
    }

    /// Takes part `index` out, as [`Vec::remove`] does.
    pub fn remove(&mut self, index: usize) -> Model {
        taken(self.0.remove(index))
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

// Indexing panics out of range, as a `Vec`'s does.
#[allow(clippy::indexing_slicing)]
impl std::ops::Index<usize> for Parts {
    type Output = Model;

    fn index(&self, index: usize) -> &Model {
        &self.0[index]
    }
}

#[allow(clippy::indexing_slicing)]
impl std::ops::IndexMut<usize> for Parts {
    fn index_mut(&mut self, index: usize) -> &mut Model {
        Arc::make_mut(&mut self.0[index])
    }
}

impl<'a> IntoIterator for &'a Parts {
    type Item = &'a Model;
    type IntoIter = Iter<'a>;

    fn into_iter(self) -> Iter<'a> {
        self.iter()
    }
}

impl<'a> IntoIterator for &'a mut Parts {
    type Item = &'a mut Model;
    type IntoIter = IterMut<'a>;

    fn into_iter(self) -> IterMut<'a> {
        self.iter_mut()
    }
}

impl IntoIterator for Parts {
    type Item = Model;
    type IntoIter = IntoIter;

    fn into_iter(self) -> IntoIter {
        self.0.into_iter().map(taken)
    }
}

impl FromIterator<Model> for Parts {
    fn from_iter<I: IntoIterator<Item = Model>>(parts: I) -> Self {
        Self(parts.into_iter().map(Arc::new).collect())
    }
}

impl From<Vec<Model>> for Parts {
    fn from(parts: Vec<Model>) -> Self {
        parts.into_iter().collect()
    }
}

impl std::fmt::Debug for Parts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}
