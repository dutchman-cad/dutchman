//! Bodies whose edges lie off their faces in the written design.

use crate::Report;

/// How many bodies a message names before it counts the rest.
const NAMED: usize = 3;

/// One body whose edges lie off its faces' surfaces, as measured on the written design.
#[derive(Clone, Debug, PartialEq)]
pub struct EdgeGap {
    /// The body's name.
    pub name: String,
    /// How many of its edges lie off their faces.
    pub edges: u64,
    /// The largest distance, in millimeters.
    pub largest_mm: f64,
    /// The distance is large enough that the result is partial.
    pub needs_a_look: bool,
}

impl EdgeGap {
    /// Says it, for the person who converted the file.
    pub fn message(&self) -> String {
        let name = if self.name.trim().is_empty() {
            "the part".to_owned()
        } else {
            format!("\"{}\"", self.name)
        };
        let distance = if self.largest_mm < 0.1 {
            format!("{:.3}", self.largest_mm)
        } else {
            format!("{:.2}", self.largest_mm)
        };
        let (edges, lie) = if self.edges == 1 {
            ("An edge", "lies up to")
        } else {
            ("Some edges", "lie up to")
        };
        let their = if self.edges == 1 { "its" } else { "their" };
        format!(
            "{edges} of {name} {lie} {distance} mm off {their} faces, so its surfaces may be \
             slightly wrong there."
        )
    }
}

impl Report {
    /// Records the written design's edges off their faces, replacing an earlier measurement.
    pub fn record_edge_gaps(&mut self, gaps: Vec<EdgeGap>) {
        for gap in &gaps {
            self.saw(&gap.name);
        }
        self.edge_gaps = gaps;
        self.refresh_check();
    }

    /// The bodies whose edges lie off their faces, noted and partial ones alike.
    pub fn edge_gaps(&self) -> &[EdgeGap] {
        &self.edge_gaps
    }

    /// The sentences for the bodies that need a look, when any does.
    pub fn edge_gap_message(&self) -> Option<String> {
        let large: Vec<&EdgeGap> = self.edge_gaps.iter().filter(|g| g.needs_a_look).collect();
        let mut said: Vec<String> = large.iter().take(NAMED).map(|g| g.message()).collect();
        match large.len().saturating_sub(NAMED) {
            0 => {}
            1 => said.push("1 more body has such edges.".to_owned()),
            n => said.push(format!("{n} more bodies have such edges.")),
        }
        (!said.is_empty()).then(|| said.join(" "))
    }
}
