//! What the lines of a layer are, and how each kind is drawn.

/// The part a layer's lines play on a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Visible edges of a view.
    Visible,
    /// Edges behind a face of the model.
    Hidden,
    /// Center lines.
    Center,
    /// Lines added to a view by hand.
    Cosmetic,
    /// Circles around what a detail view enlarges.
    Detail,
    /// Dimensions.
    Dimension,
    /// Notes and other text beside the views.
    Annotation,
    /// The border of the sheet.
    Frame,
    /// The text of the title block.
    TitleBlock,
}

impl Role {
    /// The line type's name in the file.
    pub(crate) fn line_type(self) -> &'static str {
        match self {
            Self::Hidden => "HIDDEN",
            Self::Center => "CENTER",
            _ => "CONTINUOUS",
        }
    }

    /// The color number: 7 is black on white and white on black.
    pub(crate) fn color(self) -> u8 {
        match self {
            Self::Hidden => 3,
            Self::Center => 1,
            Self::Dimension => 5,
            _ => 7,
        }
    }

    /// The line width in hundredths of a millimeter: the visible edges and the border are twice
    /// as wide as the rest.
    pub(crate) fn width(self) -> u8 {
        match self {
            Self::Visible | Self::Frame => 50,
            _ => 25,
        }
    }
}

/// The line types of a file: name, description, and the lengths of its dashes and gaps.
pub(crate) const LINE_TYPES: [(&str, &str, &[f64]); 5] = [
    ("ByBlock", "", &[]),
    ("ByLayer", "", &[]),
    ("CONTINUOUS", "Solid line", &[]),
    ("HIDDEN", "Hidden lines", &[2.0, -1.0]),
    ("CENTER", "Center lines", &[8.0, -1.0, 2.0, -1.0]),
];
