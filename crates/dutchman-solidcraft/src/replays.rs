//! The replays of a written design, kept for the next proof that asks the same.
//!
//! The history of a design can be proven more than once, for example again after a later step was
//! refused. The steps before that one are the same bytes then, and so are the questions.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use sha2::{Digest, Sha256};

use crate::verify::Replay;

/// How many edges and faces are kept in all. More than that starts anew.
const KEPT: usize = 200_000;

/// What was asked: the design, the steps to stop after, and whether for faces and circles too.
type Question = ([u8; 32], Vec<u64>, bool, bool);

#[derive(Debug, Default)]
struct Held {
    replays: BTreeMap<Question, Vec<Result<Replay, String>>>,
    size: usize,
}

/// The replays of one written design.
#[derive(Clone, Debug, Default)]
pub(crate) struct Replays(Arc<Mutex<Held>>);

impl Replays {
    /// The kept answer to the question, or that of `ask`. A step that failed is part of the
    /// answer: SolidCraft rebuilt the design and says so, and the same design fails again.
    /// No answer, or circles that could not be measured, are asked for again.
    pub(crate) fn answer(
        &self,
        design: &[u8],
        after: &[u64],
        faces: bool,
        circles: bool,
        ask: impl FnOnce() -> Result<Vec<Result<Replay, String>>, String>,
    ) -> Result<Vec<Result<Replay, String>>, String> {
        let question = (
            Sha256::digest(design).into(),
            after.to_vec(),
            faces,
            circles,
        );
        if let Ok(held) = self.0.lock() {
            if let Some(replays) = held.replays.get(&question) {
                return Ok(replays.clone());
            }
        }
        let answer = ask()?;
        if !circles || measured(&answer) {
            let size = answer.iter().map(size).fold(0, usize::saturating_add);
            if let (Ok(mut held), true) = (self.0.lock(), size <= KEPT) {
                if held.size.saturating_add(size) > KEPT {
                    *held = Held::default();
                }
                held.size = held.size.saturating_add(size);
                held.replays.insert(question, answer.clone());
            }
        }
        Ok(answer)
    }
}

/// Whether the circles were asked for with an answer. A replay without any looks like one whose
/// measuring failed. Where every step failed there was nothing to measure.
fn measured(steps: &[Result<Replay, String>]) -> bool {
    let mut replays = steps.iter().flatten().peekable();
    replays.peek().is_none()
        || replays
            .flat_map(|replay| &replay.bodies)
            .flat_map(|(_, edges)| edges)
            .any(|edge| edge.circle.is_some())
}

fn size(step: &Result<Replay, String>) -> usize {
    let Ok(replay) = step else { return 1 };
    let edges = replay.bodies.iter().map(|(_, edges)| edges.len());
    let faces = replay.faces.iter().map(Vec::len);
    edges.chain(faces).fold(1, usize::saturating_add)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::verify::{ReplayedCircle, ReplayedEdge};

    fn replay(round: bool) -> Replay {
        let edge = ReplayedEdge {
            start: [0.0; 3],
            end: [0.0; 3],
            mid: [0.0; 3],
            length: 1.0,
            name: "side|top".to_owned(),
            index: Some(0),
            circle: round.then_some(ReplayedCircle {
                center: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                radius: 1.0,
                length: 1.0,
                whole: true,
            }),
        };
        Replay {
            bodies: vec![("Body".to_owned(), vec![edge])],
            faces: Vec::new(),
        }
    }

    #[test]
    fn the_same_question_is_asked_once_and_another_one_anew() {
        let kept = Replays::default();
        let mut asked = 0;
        let mut ask = |kept: &Replays, design: &[u8], after: &[u64], faces, circles| {
            let answer = kept.answer(design, after, faces, circles, || {
                asked += 1;
                Ok(vec![Ok(replay(circles))])
            });
            assert_eq!(answer.unwrap()[0].as_ref().unwrap().bodies.len(), 1);
            asked
        };
        assert_eq!(ask(&kept, b"a", &[1], false, false), 1);
        assert_eq!(ask(&kept, b"a", &[1], false, false), 1);
        assert_eq!(ask(&kept.clone(), b"a", &[1], false, false), 1);
        assert_eq!(ask(&kept, b"b", &[1], false, false), 2);
        assert_eq!(ask(&kept, b"a", &[2], false, false), 3);
        assert_eq!(ask(&kept, b"a", &[1], true, false), 4);
        assert_eq!(ask(&kept, b"a", &[1], false, true), 5);
        assert_eq!(ask(&kept, b"a", &[1], false, true), 5);
        assert_eq!(ask(&Replays::default(), b"a", &[1], false, false), 6);
    }

    #[test]
    fn a_failed_step_is_kept_with_its_answer() {
        let kept = Replays::default();
        let mut asked = 0;
        for _ in 0..2 {
            for circles in [false, true] {
                let answer = kept.answer(b"a", &[1, 2], false, circles, || {
                    asked += 1;
                    Ok(vec![Ok(replay(circles)), Err("a step failed".to_owned())])
                });
                let answer = answer.unwrap();
                assert_eq!(answer[0].as_ref().unwrap().bodies.len(), 1);
                assert_eq!(answer[1].as_ref().unwrap_err(), "a step failed");
            }
            let _ = kept.answer(b"b", &[1], false, true, || {
                asked += 1;
                Ok(vec![Err("a step failed".to_owned())])
            });
        }
        assert_eq!(asked, 3);
    }

    #[test]
    fn a_missing_answer_or_missing_circles_are_not_kept() {
        let kept = Replays::default();
        let mut asked = 0;
        for _ in 0..2 {
            let _ = kept.answer(b"a", &[1], false, false, || {
                asked += 1;
                Err("no answer in time".to_owned())
            });
            let _ = kept.answer(b"a", &[1], false, true, || {
                asked += 1;
                Ok(vec![Ok(replay(false)), Err("a step failed".to_owned())])
            });
        }
        assert_eq!(asked, 4);
    }
}
