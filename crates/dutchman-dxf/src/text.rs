//! Text as DXF stores it: control codes for special characters, and lines of one text.

use std::fmt::Write;

/// A tolerance's height as a share of the number it follows.
const TOLERANCE_HEIGHT: f64 = 0.7;
/// The width of one character as a share of the text height, to leave room for a text whose
/// font is not measured.
const CHARACTER_WIDTH: f64 = 0.8;

/// From one line of a text to the next, as a share of its height.
pub(crate) const LINE_SPACING: f64 = 5.0 / 3.0;

/// One line of text in ASCII. The diameter, degree, and plus-minus signs have their own control
/// codes, which more programs read than a character's number. Any other character outside printable
/// ASCII, and any that DXF reads as a control code, is written by its number.
pub(crate) fn escaped(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '\u{2300}' => out.push_str("%%c"),
            '°' => out.push_str("%%d"),
            '±' => out.push_str("%%p"),
            '\t' => out.push(' '),
            c if c.is_control() => {}
            ' '..='~' if !matches!(c, '\\' | '%' | '{' | '}' | '^') => out.push(c),
            c => {
                let mut units = [0_u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    let _ = write!(out, "\\U+{unit:04X}");
                }
            }
        }
    }
    out
}

/// The lines of a text, without their line ends.
pub(crate) fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
}

/// Several lines as the content of one MTEXT.
pub(crate) fn paragraph(text: &str) -> String {
    lines(text).map(escaped).collect::<Vec<_>>().join("\\P")
}

/// Two deviations, one above the other, after a number.
pub(crate) fn stacked(upper: &str, lower: &str) -> String {
    format!("{{\\H{TOLERANCE_HEIGHT}x;\\S{upper}^ {lower};}}")
}

/// An estimate of the room a text takes, width and height, in the unit of `height`.
pub(crate) fn room(text: &str, height: f64) -> [f64; 2] {
    let longest = lines(text)
        .map(|line| line.chars().count())
        .max()
        .unwrap_or(0);
    let count = lines(text).count();
    [
        longest as f64 * height * CHARACTER_WIDTH,
        height * (1.0 + (count.saturating_sub(1)) as f64 * LINE_SPACING),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn special_characters_become_control_codes() {
        assert_eq!(escaped("\u{2300}14"), "%%c14");
        assert_eq!(escaped("90° ±0.5"), "90%%d %%p0.5");
        // The same letters typed in a text are no control code.
        assert_eq!(escaped("%%d"), "\\U+0025\\U+0025d");
        assert_eq!(
            escaped("a\\b{c}^5%"),
            "a\\U+005Cb\\U+007Bc\\U+007D\\U+005E5\\U+0025"
        );
        assert_eq!(escaped("a\tb\u{7}"), "a b");
        assert_eq!(escaped("𝛼"), "\\U+D835\\U+DEFC");
    }

    #[test]
    fn lines_become_one_paragraph() {
        assert_eq!(paragraph("first\r\n\nthird"), "first\\P\\Pthird");
        assert_eq!(room("abc\nabcde", 2.0), [8.0, 2.0 * (1.0 + 5.0 / 3.0)]);
    }

    #[test]
    fn deviations_are_stacked_at_a_smaller_height() {
        assert_eq!(stacked("+0.2", "-0.1"), "{\\H0.7x;\\S+0.2^ -0.1;}");
    }
}
