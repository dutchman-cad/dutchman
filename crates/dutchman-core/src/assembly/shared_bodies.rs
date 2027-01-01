//! The bodies of a history that are one body in different states: they hold a record in common.
use std::collections::{BTreeSet, HashMap};

/// Groups of bodies, joined state by state. A body is in one group with every body that held
/// one of its records in any state read, directly or through other bodies.
#[derive(Default)]
pub(super) struct SharedBodies {
    numbers: HashMap<String, usize>,
    /// The next body toward the one that stands for the group; that one names itself.
    toward: Vec<usize>,
    /// The body each record was first seen in. Any later one is in its group.
    first: HashMap<String, usize>,
}

impl SharedBodies {
    /// Reads one state: its bodies, and each record with its owner, every owner before the
    /// records it owns.
    pub fn read<'a>(
        &mut self,
        bodies: impl Iterator<Item = &'a str>,
        owned: impl Iterator<Item = (&'a str, &'a str)>,
    ) {
        let bodies: HashMap<&str, usize> = bodies.map(|id| (id, self.number(id))).collect();
        let mut holder = bodies.clone();
        holder.reserve(owned.size_hint().0);
        for (record, owner) in owned {
            if bodies.contains_key(record) {
                continue;
            }
            match holder.get(owner).copied() {
                Some(body) => holder.insert(record, body),
                None => holder.remove(record),
            };
        }
        for (record, body) in holder {
            match self.first.get(record).copied() {
                Some(first) => self.join(first, body),
                None => {
                    self.first.insert(record.to_owned(), body);
                }
            }
        }
    }

    /// The bodies of `finals` in each group.
    pub fn finals<'a>(mut self, finals: &BTreeSet<&'a str>) -> Finals<'a> {
        let mut groups: HashMap<usize, BTreeSet<&'a str>> = HashMap::new();
        for id in finals {
            if let Some(&number) = self.numbers.get(*id) {
                let group = self.group(number);
                groups.entry(group).or_default().insert(*id);
            }
        }
        let group = (0..self.toward.len()).map(|n| self.group(n)).collect();
        Finals {
            numbers: self.numbers,
            group,
            groups,
        }
    }

    fn number(&mut self, id: &str) -> usize {
        if let Some(&number) = self.numbers.get(id) {
            return number;
        }
        let number = self.toward.len();
        self.numbers.insert(id.to_owned(), number);
        self.toward.push(number);
        number
    }

    fn group(&mut self, body: usize) -> usize {
        let mut at = body;
        while let Some(&next) = self.toward.get(at).filter(|&&next| next != at) {
            at = next;
        }
        self.point(body, at);
        at
    }

    fn join(&mut self, a: usize, b: usize) {
        if a != b {
            let (a, b) = (self.group(a), self.group(b));
            self.point(a, b);
        }
    }

    fn point(&mut self, body: usize, to: usize) {
        if let Some(toward) = self.toward.get_mut(body) {
            *toward = to;
        }
    }
}

/// The final bodies of each group.
pub(super) struct Finals<'a> {
    numbers: HashMap<String, usize>,
    group: Vec<usize>,
    groups: HashMap<usize, BTreeSet<&'a str>>,
}

impl Finals<'_> {
    /// The final bodies in the group of `body`, empty where it has none or was not read.
    pub fn of(&self, body: &str) -> BTreeSet<String> {
        self.numbers
            .get(body)
            .and_then(|&number| self.group.get(number))
            .and_then(|group| self.groups.get(group))
            .into_iter()
            .flatten()
            .map(|id| (*id).to_owned())
            .collect()
    }

    /// Every body in the group of `body`, itself included, final or not. Empty where it was not
    /// read.
    pub fn together(&self, body: &str) -> BTreeSet<String> {
        let group = |number: usize| self.group.get(number);
        let Some(own) = self.numbers.get(body).and_then(|&number| group(number)) else {
            return BTreeSet::new();
        };
        self.numbers
            .iter()
            .filter(|(_, &number)| group(number) == Some(own))
            .map(|(id, _)| id.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    type State = (Vec<String>, Vec<(String, String)>);

    /// The same question answered from the definition: walk from body to body over every
    /// record that two of them held.
    fn by_walking(states: &[State], finals: &BTreeSet<&str>, body: &str) -> BTreeSet<String> {
        let mut holders: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for (bodies, owned) in states {
            let owner: BTreeMap<&str, &str> = owned
                .iter()
                .map(|(record, owner)| (record.as_str(), owner.as_str()))
                .collect();
            let bodies: BTreeSet<&str> = bodies.iter().map(String::as_str).collect();
            for &record in owner.keys().chain(&bodies) {
                let mut at = record;
                loop {
                    if bodies.contains(at) {
                        holders.entry(record).or_default().insert(at);
                        break;
                    }
                    let Some(next) = owner.get(at) else { break };
                    at = next;
                }
            }
        }
        let mut seen = BTreeSet::from([body]);
        loop {
            let more: BTreeSet<&str> = holders
                .values()
                .filter(|held| !held.is_disjoint(&seen))
                .flatten()
                .copied()
                .collect();
            let before = seen.len();
            seen.extend(more);
            if seen.len() == before {
                break;
            }
        }
        seen.intersection(finals)
            .map(|id| (*id).to_owned())
            .collect()
    }

    #[test]
    fn groups_are_the_bodies_that_records_connect() {
        let mut seed = 7_u64;
        let mut next = move |below: u64| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % below
        };
        let mut connected = 0;
        for _ in 0..400 {
            let states: Vec<State> = (0..1 + next(6))
                .map(|_| {
                    let bodies: BTreeSet<String> = (0..1 + next(4))
                        .map(|_| format!("body{}", next(6)))
                        .collect();
                    let mut owned = BTreeMap::new();
                    for (level, above) in [("shell", "body"), ("face", "shell"), ("loop", "face")] {
                        for _ in 0..2 + next(6) {
                            // Some owners are not in the state.
                            let owner = format!("{above}{}", next(7));
                            owned.insert((level, format!("{level}{}", next(12))), owner);
                        }
                    }
                    let owned = ["shell", "face", "loop"]
                        .iter()
                        .flat_map(|level| owned.iter().filter(move |((at, _), _)| at == level))
                        .map(|((_, record), owner)| (record.clone(), owner.clone()))
                        .collect();
                    (bodies.into_iter().collect(), owned)
                })
                .collect();
            let finals = ["body0", "body2", "body5", "body9"];
            let finals: BTreeSet<&str> = finals.into_iter().collect();
            let mut shared = SharedBodies::default();
            for (bodies, owned) in &states {
                shared.read(
                    bodies.iter().map(String::as_str),
                    owned.iter().map(|(r, o)| (r.as_str(), o.as_str())),
                );
            }
            let found = shared.finals(&finals);
            for body in (0..9).map(|n| format!("body{n}")) {
                let want = by_walking(&states, &finals, &body);
                let read = states.iter().any(|(bodies, _)| bodies.contains(&body));
                if read {
                    connected += usize::from(want.iter().any(|id| *id != body));
                    assert_eq!(found.of(&body), want, "{body} in {states:?}");
                    let together = found.together(&body);
                    assert!(together.contains(&body));
                    let last: BTreeSet<String> = together
                        .into_iter()
                        .filter(|id| finals.contains(id.as_str()))
                        .collect();
                    assert_eq!(last, want, "{body} in {states:?}");
                } else {
                    assert!(found.of(&body).is_empty());
                }
            }
        }
        assert!(
            connected > 100,
            "the models join too few bodies: {connected}"
        );
    }
}
