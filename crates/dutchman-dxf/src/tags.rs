//! Writing DXF group codes and values.

use std::fmt::Write;

use dutchman_core::Error;

pub(crate) fn tag(out: &mut String, code: u16, value: impl std::fmt::Display) {
    let _ = writeln!(out, "{code}\n{value}");
}

pub(crate) fn number(out: &mut String, code: u16, value: f64) -> Result<(), Error> {
    if !value.is_finite() || value.abs() > 1e12 {
        return Err(Error::Encode(
            "DXF coordinate is outside the supported finite range".into(),
        ));
    }
    tag(out, code, value);
    Ok(())
}

pub(crate) fn point(out: &mut String, code: u16, [x, y]: [f64; 2]) -> Result<(), Error> {
    number(out, code, x)?;
    number(out, code + 10, y)
}

/// A point of the page with its height above it, which is always zero.
pub(crate) fn point3(out: &mut String, code: u16, at: [f64; 2]) -> Result<(), Error> {
    point(out, code, at)?;
    tag(out, code + 20, 0);
    Ok(())
}

pub(crate) fn positive(value: f64) -> Result<(), Error> {
    if value > 0.0 && value.is_finite() {
        Ok(())
    } else {
        Err(Error::Encode(
            "DXF radius or height must be positive and finite".into(),
        ))
    }
}

/// The handles of one file, each given out once.
pub(crate) struct Handles(u64);

impl Handles {
    pub(crate) fn new() -> Self {
        Self(1)
    }

    /// The next handle, as the file writes it.
    pub(crate) fn fresh(&mut self) -> String {
        let handle = format!("{:X}", self.0);
        self.0 += 1;
        handle
    }
}
