//! Native dialog filters share the detection and formats-table metadata.
use std::collections::BTreeSet;

use dutchman_core::{module, Format};

/// The Formats menu shows every registry entry, including recognized-only formats.
/// Preserve that order while showing each program/format family only once.
pub(crate) fn drop_zone_formats() -> String {
    let mut families = Vec::new();
    for format in Format::ALL {
        let family = format.family();
        if !families.contains(&family) {
            families.push(family);
        }
    }
    match families.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => families.concat(),
    }
}

fn add(extensions: &mut BTreeSet<String>, extension: &str) {
    extensions.insert(extension.to_owned());
    extensions.insert(extension.to_ascii_lowercase());
    extensions.insert(extension.to_ascii_uppercase());
}

pub(crate) fn extensions(formats: impl IntoIterator<Item = Format>) -> Vec<String> {
    let mut result = BTreeSet::new();
    for format in formats {
        for extension in format.extensions() {
            add(&mut result, extension);
        }
    }
    result.into_iter().collect()
}

pub(crate) fn cad_designs() -> Vec<String> {
    let installed =
        module::find().and_then(|program| module::info(&program, &module::Limits::default()).ok());
    designs_with_module(installed.as_ref())
}

fn designs_with_module(installed: Option<&module::Info>) -> Vec<String> {
    let mut result: BTreeSet<_> = extensions(Format::ALL).into_iter().collect();
    // A ZIP may be a Gerber set read by the electronics module, or a project archive
    // unpacked by the batch reader.
    add(&mut result, "zip");
    if let Some(info) = installed {
        for extension in info.extensions.iter().chain(&info.advertised_extensions) {
            add(&mut result, extension);
            // A native dialog filters on the last extension, so `circuit.json` offers `json`;
            // the file is then checked by name and by the module's `detect`.
            if let Some((_, last)) = extension.rsplit_once('.') {
                add(&mut result, last);
            }
        }
    }
    result.into_iter().collect()
}

pub(crate) fn drawings() -> Vec<String> {
    extensions(
        Format::ALL
            .into_iter()
            .filter(|format| format.is_drawing() || *format == Format::FreeCadDocument),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_zone_names_every_registry_family_once_in_order() {
        let text = drop_zone_formats();
        let families: Vec<_> = text
            .replace(" and ", ", ")
            .split(", ")
            .map(str::to_owned)
            .collect();
        let mut expected = Vec::new();
        for format in Format::ALL {
            let family = format.family().to_owned();
            if !expected.contains(&family) {
                expected.push(family);
            }
        }
        assert_eq!(families, expected);
        for family in ["Solid Edge", "OpenSCAD", "Circuit board"] {
            assert!(families.iter().any(|name| name == family), "{family}");
        }
    }

    #[test]
    fn solid_edge_designs_are_selectable() {
        let filter = designs_with_module(None);
        for extension in ["par", "psm", "asm", "PAR", "PSM", "ASM"] {
            assert!(filter.iter().any(|found| found == extension));
        }
    }

    #[test]
    fn every_table_and_module_extension_is_selectable() {
        let info = module::Info {
            name: "electronics".into(),
            version: "1.0.0".into(),
            interface: module::INTERFACE,
            extensions: vec![
                "kicad_pcb".into(),
                "pcbdoc".into(),
                "prjpcb".into(),
                "future_board".into(),
                "circuit.json".into(),
                "tsx".into(),
            ],
            advertised_extensions: vec![
                "kicad_pcb".into(),
                "PcbDoc".into(),
                "PrjPcb".into(),
                "Future_Board".into(),
                "circuit.json".into(),
                "tsx".into(),
            ],
            read_options: None,
        };
        let filter = designs_with_module(Some(&info));
        for extension in Format::ALL
            .into_iter()
            .flat_map(Format::extensions)
            .map(|extension| extension.to_string())
            .chain(info.advertised_extensions.iter().cloned())
        {
            assert!(filter.contains(&extension), "missing {extension}");
            assert!(filter.contains(&extension.to_ascii_lowercase()));
        }
        // A native dialog sees only the last extension of `circuit.json`.
        assert!(filter.contains(&"json".to_owned()));
        assert!(designs_with_module(None).contains(&"zip".to_owned()));
    }

    #[test]
    fn drawings_include_table_drawings_and_techdraw() {
        let filter = drawings();
        for format in Format::ALL
            .into_iter()
            .filter(|f| f.is_drawing())
            .chain([Format::FreeCadDocument])
        {
            for extension in format.extensions() {
                assert!(filter.contains(&extension.to_string()));
            }
        }
        assert_eq!(
            extensions([Format::Step]),
            vec!["STEP", "STP", "step", "stp"]
        );
    }
}
