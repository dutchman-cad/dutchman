//! SolidCraft's design container: a zip holding `document.json`, `container.json` and
//! content-addressed payloads under `blobs/`, laid out as SolidCraft writes it.

use std::io::{Cursor, Write};

use dutchman_core::Error;
use serde_json::Value;
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// The container version SolidCraft writes and reads.
const VERSION: &str = "solidcraft-container/1";

/// A container being written: payloads first, then the document that refers to them.
pub(crate) struct Container {
    zip: ZipWriter<Cursor<Vec<u8>>>,
    step_blob: String,
    /// Blob paths already written, so an identical payload is stored once.
    blobs: Vec<String>,
}

impl Container {
    /// Starts a container holding `step` as its one STEP payload.
    pub(crate) fn new(step: &[u8]) -> Result<Self, Error> {
        let mut container = Container::empty();
        container.step_blob = container.add_step(step)?;
        Ok(container)
    }

    /// Starts a container with no payloads yet.
    pub(crate) fn empty() -> Self {
        Container {
            zip: ZipWriter::new(Cursor::new(Vec::new())),
            step_blob: String::new(),
            blobs: Vec::new(),
        }
    }

    /// Adds another STEP payload, stored once by its content, and returns its blob path.
    pub(crate) fn add_step(&mut self, step: &[u8]) -> Result<String, Error> {
        let neutral = neutral_product_ids(step);
        let step = neutral.as_slice();
        validate_step_numbers(step)?;
        let name = format!("blobs/{}.step", hex(&Sha256::digest(step)));
        if !self.blobs.contains(&name) {
            self.part(&name, step, CompressionMethod::Deflated)?;
            self.blobs.push(name.clone());
        }
        Ok(name)
    }

    /// Adds a payload under the blob path `name` (`blobs/<sha256>.<extension>`), once.
    pub(crate) fn add_blob(&mut self, name: &str, bytes: &[u8]) -> Result<(), Error> {
        if !self.blobs.iter().any(|known| known == name) {
            self.part(name, bytes, CompressionMethod::Deflated)?;
            self.blobs.push(name.to_owned());
        }
        Ok(())
    }

    /// Retains a linked design so file conversion can publish it beside the main file.
    pub(crate) fn add_companion(&mut self, name: &str, bytes: &[u8]) -> Result<(), Error> {
        let path = format!("companions/{name}");
        if !self.blobs.contains(&path) {
            self.part(&path, bytes, CompressionMethod::Deflated)?;
            self.blobs.push(path);
        }
        Ok(())
    }

    /// The container path of the STEP payload, as the document refers to it.
    pub(crate) fn step_blob(&self) -> &str {
        &self.step_blob
    }

    /// Adds `document` and the container stamp, and returns the finished container.
    pub(crate) fn finish(mut self, document: &Value) -> Result<Vec<u8>, Error> {
        validate_numbers(document, "document", "")?;
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .compression_level(Some(1));
        self.zip
            .start_file("document.json", options)
            .map_err(encode)?;
        serde_json::to_writer(&mut self.zip, document).map_err(encode)?;
        let stamp =
            serde_json::to_vec(&serde_json::json!({ "format": VERSION })).map_err(encode)?;
        self.part("container.json", &stamp, CompressionMethod::Stored)?;
        Ok(self.zip.finish().map_err(encode)?.into_inner())
    }

    fn part(&mut self, name: &str, bytes: &[u8], method: CompressionMethod) -> Result<(), Error> {
        let level = (method == CompressionMethod::Deflated).then_some(1);
        let options = SimpleFileOptions::default()
            .compression_method(method)
            .compression_level(level);
        self.zip.start_file(name, options).map_err(encode)?;
        self.zip.write_all(bytes).map_err(encode)
    }
}

/// Rewrite only PRODUCT's id string, leaving every other byte intact. The source root
/// marker wins over file order; writers without that marker use the first product.
fn neutral_product_ids(step: &[u8]) -> Vec<u8> {
    let mut cursor = 0;
    let mut ids = Vec::new();
    while let Some(token) = step_token(step, &mut cursor) {
        if token != b"#" {
            continue;
        }
        let mut probe = cursor;
        let Some(number) = step_token(step, &mut probe) else {
            continue;
        };
        if number.is_empty()
            || !number.iter().all(u8::is_ascii_digit)
            || step_token(step, &mut probe) != Some(b"=")
            || step_token(step, &mut probe) != Some(b"PRODUCT")
            || step_token(step, &mut probe) != Some(b"(")
        {
            continue;
        }
        let Some(id) = step_token(step, &mut probe) else {
            continue;
        };
        if !id.starts_with(b"'")
            || !id.ends_with(b"'")
            || step_token(step, &mut probe) != Some(b",")
        {
            continue;
        }
        // Tokens borrow the original buffer, so their offsets locate exactly the id.
        let start = id.as_ptr() as usize - step.as_ptr() as usize;
        ids.push((
            start,
            start + id.len(),
            id.ends_with(b"#root'") || id == b"'root'",
        ));
        cursor = probe;
    }
    let root = ids
        .iter()
        .position(|(_, _, root)| *root)
        .unwrap_or_default();
    let mut output = Vec::with_capacity(step.len());
    let mut copied = 0;
    for (index, (start, end, _)) in ids.into_iter().enumerate() {
        if let Some(bytes) = step.get(copied..start) {
            output.extend_from_slice(bytes);
        }
        if index == root {
            output.extend_from_slice(b"'root'");
        } else {
            output.extend_from_slice(format!("'product-{index}'").as_bytes());
        }
        copied = end;
    }
    if let Some(bytes) = step.get(copied..) {
        output.extend_from_slice(bytes);
    }
    output
}

/// STEP tokens, respecting quoted strings (including doubled quotes) and comments.
fn step_token<'a>(bytes: &'a [u8], cursor: &mut usize) -> Option<&'a [u8]> {
    loop {
        let byte = *bytes.get(*cursor)?;
        if byte.is_ascii_whitespace() {
            *cursor += 1;
        } else if bytes.get(*cursor..)?.starts_with(b"/*") {
            *cursor += 2;
            while !bytes.get(*cursor..)?.starts_with(b"*/") {
                *cursor += 1;
            }
            *cursor += 2;
        } else {
            break;
        }
    }
    let start = *cursor;
    let first = *bytes.get(start)?;
    *cursor += 1;
    if first == b'\'' {
        loop {
            let byte = *bytes.get(*cursor)?;
            *cursor += 1;
            if byte == b'\'' {
                if bytes.get(*cursor) == Some(&b'\'') {
                    *cursor += 1;
                } else {
                    break;
                }
            }
        }
    } else if first.is_ascii_alphanumeric() || first == b'_' {
        while bytes
            .get(*cursor)
            .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
        {
            *cursor += 1;
        }
    }
    bytes.get(start..*cursor)
}

#[cfg(test)]
mod neutral_tests {
    use super::neutral_product_ids;

    #[test]
    fn unmarked_products_use_file_order_and_unique_ids() {
        assert_eq!(
            neutral_product_ids(b"#1=PRODUCT('same','A','',());#2=PRODUCT('same','B','',());"),
            b"#1=PRODUCT('root','A','',());#2=PRODUCT('product-1','B','',());"
        );
    }

    #[test]
    fn product_ids_are_neutral_and_other_bytes_are_unchanged() {
        let input = b"DATA;\n#1=PRODUCT('f3d:child','Child''s name','',());\n#2 = PRODUCT ( 'f3d:model:product-definition#root', 'Root', '', ());\n#3=PRODUCT_DEFINITION('f3d:child',#1);\n/* #4=PRODUCT('fake','comment','',()); */\n#5=OTHER('PRODUCT(''fake'')');\nENDSEC;";
        let expected = b"DATA;\n#1=PRODUCT('product-0','Child''s name','',());\n#2 = PRODUCT ( 'root', 'Root', '', ());\n#3=PRODUCT_DEFINITION('f3d:child',#1);\n/* #4=PRODUCT('fake','comment','',()); */\n#5=OTHER('PRODUCT(''fake'')');\nENDSEC;";
        assert_eq!(neutral_product_ids(input), expected);
        assert_eq!(neutral_product_ids(expected), expected);
    }
}

/// Lower-case hex, as SolidCraft names its blobs.
pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn encode(err: impl std::fmt::Display) -> Error {
    Error::Encode(format!("cannot build the design container: {err}"))
}

// Bounds are deliberately generous: millimetres (1,000 km), degrees/radians,
// repeat counts, and otherwise scalar values. IDs retain their full integer range.
pub(crate) fn validate_numbers(value: &Value, path: &str, kind: &str) -> Result<(), Error> {
    let bound = match kind {
        "angle" | "sweep" | "rotation" => 1e6,
        "count" | "instances" | "degree" => 1e6,
        _ => 1e9,
    };
    let reject = || {
        Error::Encode(format!(
        "cannot save the design: numeric-range guard at {path}; use finite values within the supported numeric range"
    ))
    };
    match value {
        Value::Number(n) => {
            let is_id = matches!(
                kind,
                "id" | "next_id" | "component" | "parent" | "occurrence"
            );
            if !is_id && n.as_f64().is_none_or(|n| !n.is_finite() || n.abs() > bound) {
                return Err(reject());
            }
        }
        // serde_json turns non-finite floating point values into null. Numeric
        // slots must therefore reject null as well as out-of-range numbers. A sketch
        // constraint's slots name geometry (or nothing), so null there means "not set".
        Value::Null
            if !path.contains("/constraints/")
                && matches!(
                    kind,
                    "x" | "y"
                        | "z"
                        | "u"
                        | "v"
                        | "origin"
                        | "position"
                        | "start"
                        | "end"
                        | "center"
                        | "transform"
                        | "x_dir"
                        | "y_dir"
                        | "normal"
                        | "radius"
                        | "distance"
                        | "length"
                        | "angle"
                        | "count"
                        | "points"
                        | "knots"
                        | "weights"
                ) =>
        {
            return Err(reject())
        }
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                validate_numbers(item, &format!("{path}/{i}"), kind)?;
            }
        }
        Value::Object(fields) => {
            for (key, item) in fields {
                validate_numbers(item, &format!("{path}/{key}"), key)?;
            }
        }
        Value::String(expr) if kind == "expr" => {
            // Check numeric literals, including scientific notation, without
            // treating digits in parameter names as numbers.
            let mut chars = expr.chars().peekable();
            while let Some(c) = chars.next() {
                if c.is_alphabetic() || c == '_' {
                    while chars
                        .peek()
                        .is_some_and(|c| c.is_alphanumeric() || *c == '_')
                    {
                        chars.next();
                    }
                } else if c.is_ascii_digit() || c == '.' {
                    let mut token = String::from(c);
                    while let Some(&next) = chars.peek() {
                        let exponent_sign =
                            matches!(next, '+' | '-') && token.ends_with(['e', 'E']);
                        if next.is_ascii_digit() || matches!(next, '.' | 'e' | 'E') || exponent_sign
                        {
                            token.push(next);
                            chars.next();
                        } else {
                            break;
                        }
                    }
                    if token
                        .parse::<f64>()
                        .is_ok_and(|n| !n.is_finite() || n.abs() > bound)
                    {
                        return Err(reject());
                    }
                }
            }
        }
        _ => {}
    }
    Ok(())
}

// STEP strings and entity references are not measurements. Check the remaining
// numeric tokens before embedding a payload from the geometry encoder.
fn validate_step_numbers(bytes: &[u8]) -> Result<(), Error> {
    let text = std::str::from_utf8(bytes).map_err(encode)?;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\'' {
            while let Some(c) = chars.next() {
                if c == '\'' {
                    if chars.peek() == Some(&'\'') {
                        chars.next();
                    } else {
                        break;
                    }
                }
            }
        } else if c == '#' || c.is_alphabetic() || c == '_' {
            while chars
                .peek()
                .is_some_and(|c| c.is_alphanumeric() || *c == '_')
            {
                chars.next();
            }
        } else if c.is_ascii_digit() || c == '.' || c == '-' || c == '+' {
            let mut token = String::from(c);
            while chars
                .peek()
                .is_some_and(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-'))
            {
                if let Some(c) = chars.next() {
                    token.push(c);
                }
            }
            if token
                .parse::<f64>()
                .is_ok_and(|n| !n.is_finite() || n.abs() > 1e9)
            {
                return Err(Error::Encode("cannot save the design: numeric-range guard in STEP geometry; reduce the geometry to supported finite lengths".to_owned()));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod numeric_tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use serde_json::json;

    #[test]
    fn numeric_step_guard_checks_measurements_but_skips_labels_and_references() {
        assert!(
            validate_step_numbers(b"#999999999999=CARTESIAN_POINT('1e170',(1.,2.,3.));").is_ok()
        );
        assert!(validate_step_numbers(b"#1=CARTESIAN_POINT('',(1.E170,2.,3.));").is_err());
    }

    #[test]
    fn refuses_extreme_decoded_parameter_and_nan_coordinate_before_saving() {
        let decoded = 1e170_f64;
        let parameter = json!({"params": [{"expr": format!("{decoded} mm")}]});
        let coordinate = json!({"features": [{"plane": {"origin": [f64::NAN, 0.0, 0.0]}}]});
        for doc in [parameter, coordinate, json!({"radius": 1e170})] {
            let error = Container::empty().finish(&doc).unwrap_err().to_string();
            assert!(error.contains("numeric-range guard"));
        }
    }

    #[test]
    fn refuses_extreme_nested_custom_sketch_plane_coordinates() {
        for coordinate in [1e80, -1e80, f64::INFINITY, f64::NAN] {
            let doc = json!({"features": [{"plane": {"type": "custom", "plane": {
                "origin": [coordinate, 0.0, 0.0],
                "x_dir": [1.0, 0.0, 0.0], "y_dir": [0.0, 1.0, 0.0]
            }}}]});
            assert!(Container::empty().finish(&doc).is_err());
        }
    }

    #[test]
    fn keeps_normal_values_and_parameter_names() {
        let doc = json!({"params": [{"expr": "d1234567890123 + 2.5e-3 mm"}],
            "origin": [10.0, -20.0, 0.0], "count": 12, "angle": 360.0});
        assert!(Container::empty().finish(&doc).is_ok());
        assert!(Container::empty()
            .finish(&json!({"count": 1000001}))
            .is_err());
        assert!(Container::empty().finish(&json!({"angle": 1e7})).is_err());
    }
}
