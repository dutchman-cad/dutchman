//! A complete ASCII DXF R2000 file: header, tables, blocks, entities, and objects.

use std::collections::BTreeMap;

use dutchman_core::Error;

use crate::entities::{Entity, Place, DIMENSION_TEXT, MAX_ITEMS, STYLE};
use crate::roles::{Role, LINE_TYPES};
use crate::tags::{number, point, point3, positive, tag, Handles};

/// The most layers of one page.
const MAX_LAYERS: usize = 10_000;
/// The most bytes of one page.
const MAX_BYTES: usize = 64 * 1024 * 1024;
/// The page shown when a file opens and the source states no sheet size: an A4 sheet.
const DEFAULT_SHEET: [f64; 2] = [210.0, 297.0];

/// A bounded page with explicit layers, including those whose geometry is unavailable.
#[derive(Default)]
pub struct Document {
    pub layers: BTreeMap<String, Role>,
    pub sheet: Option<[f64; 2]>,
    pub entities: Vec<(String, Entity)>,
}

/// A block and what it holds.
struct Block<'a> {
    name: String,
    record: String,
    drawing: &'a [Entity],
}

impl Document {
    pub fn encode(&self) -> Result<Vec<u8>, Error> {
        if self.entities.len() > MAX_ITEMS || self.layers.len() > MAX_LAYERS {
            return Err(Error::Encode(
                "DXF page exceeds 100,000 entities or 10,000 layers".into(),
            ));
        }
        let mut handles = Handles::new();
        let mut blocks = vec![
            Block {
                name: "*Model_Space".into(),
                record: handles.fresh(),
                drawing: &[],
            },
            Block {
                name: "*Paper_Space".into(),
                record: handles.fresh(),
                drawing: &[],
            },
        ];
        let page = blocks
            .first()
            .map(|block| block.record.clone())
            .unwrap_or_default();
        for (_, entity) in &self.entities {
            if let Entity::Dimension(dimension) = entity {
                blocks.push(Block {
                    name: format!("*D{}", blocks.len() - 1),
                    record: handles.fresh(),
                    drawing: &dimension.drawing,
                });
            }
        }

        let mut body = String::from("0\nSECTION\n2\nCLASSES\n0\nENDSEC\n");
        self.write_tables(&mut body, &blocks, &mut handles)?;
        section(&mut body, "BLOCKS");
        for block in &blocks {
            write_block(&mut body, block, &mut handles)?;
            fits(&body)?;
        }
        tag(&mut body, 0, "ENDSEC");
        section(&mut body, "ENTITIES");
        let mut dimension_blocks = blocks.iter().skip(2);
        for (layer, entity) in &self.entities {
            if !self.layers.contains_key(layer) {
                return Err(Error::Encode(
                    "DXF entity refers to an undeclared layer".into(),
                ));
            }
            let place = Place {
                layer,
                owner: &page,
                block: matches!(entity, Entity::Dimension(_))
                    .then(|| dimension_blocks.next())
                    .flatten()
                    .map(|block| block.name.as_str()),
            };
            entity.write(&mut body, &place, &mut handles)?;
            fits(&body)?;
        }
        tag(&mut body, 0, "ENDSEC");
        write_objects(&mut body, &mut handles);
        tag(&mut body, 0, "EOF");

        // The header names the first handle still free, so it is written last.
        let mut out = String::new();
        self.write_header(&mut out, &handles.fresh())?;
        out.push_str(&body);
        fits(&out)?;
        Ok(out.into_bytes())
    }

    fn write_header(&self, out: &mut String, free_handle: &str) -> Result<(), Error> {
        section(out, "HEADER");
        for (name, code, value) in [
            ("$ACADVER", 1, "AC1015"),
            ("$DWGCODEPAGE", 3, "ANSI_1252"),
            ("$HANDSEED", 5, free_handle),
            // Millimeters, metric line types, and line widths shown.
            ("$INSUNITS", 70, "4"),
            ("$MEASUREMENT", 70, "1"),
            ("$LWDISPLAY", 290, "1"),
        ] {
            tag(out, 9, name);
            tag(out, code, value);
        }
        if let Some([width, height]) = self.sheet {
            positive(width)?;
            positive(height)?;
            tag(out, 9, "$LIMMIN");
            point(out, 10, [0.0, 0.0])?;
            tag(out, 9, "$LIMMAX");
            point(out, 10, [width, height])?;
        }
        tag(out, 0, "ENDSEC");
        Ok(())
    }

    fn write_tables(
        &self,
        out: &mut String,
        blocks: &[Block<'_>],
        handles: &mut Handles,
    ) -> Result<(), Error> {
        section(out, "TABLES");

        let table = begin_table(out, "VPORT", 1, handles);
        begin_record(out, "VPORT", 5, &handles.fresh(), &table);
        tag(out, 100, "AcDbViewportTableRecord");
        write_view_of_page(out, self.sheet.unwrap_or(DEFAULT_SHEET))?;
        tag(out, 0, "ENDTAB");

        let table = begin_table(out, "LTYPE", LINE_TYPES.len(), handles);
        for (name, description, pattern) in LINE_TYPES {
            begin_record(out, "LTYPE", 5, &handles.fresh(), &table);
            tag(out, 100, "AcDbLinetypeTableRecord");
            tag(out, 2, name);
            tag(out, 70, 0);
            tag(out, 3, description);
            tag(out, 72, 65);
            tag(out, 73, pattern.len());
            number(out, 40, pattern.iter().map(|v| v.abs()).sum())?;
            for length in pattern {
                number(out, 49, *length)?;
                tag(out, 74, 0);
            }
        }
        tag(out, 0, "ENDTAB");

        let own_zero = self.layers.contains_key("0");
        let count = self.layers.len() + usize::from(!own_zero);
        let table = begin_table(out, "LAYER", count, handles);
        let zero = (!own_zero).then_some(("0", Role::Annotation));
        let layers = self
            .layers
            .iter()
            .map(|(name, role)| (name.as_str(), *role));
        for (name, role) in zero.into_iter().chain(layers) {
            if !valid_layer(name) {
                return Err(Error::Encode("DXF layer name is not supported yet".into()));
            }
            begin_record(out, "LAYER", 5, &handles.fresh(), &table);
            tag(out, 100, "AcDbLayerTableRecord");
            tag(out, 2, name);
            tag(out, 70, 0);
            tag(out, 62, role.color());
            tag(out, 6, role.line_type());
            tag(out, 370, role.width());
        }
        tag(out, 0, "ENDTAB");

        let table = begin_table(out, "STYLE", 1, handles);
        let text_style = handles.fresh();
        begin_record(out, "STYLE", 5, &text_style, &table);
        tag(out, 100, "AcDbTextStyleTableRecord");
        tag(out, 2, STYLE);
        for (code, value) in [
            (70, "0"),
            (40, "0"),
            (41, "1"),
            (50, "0"),
            (71, "0"),
            (42, "2.5"),
            (3, "arial.ttf"),
            (4, ""),
        ] {
            tag(out, code, value);
        }
        tag(out, 0, "ENDTAB");

        for name in ["VIEW", "UCS"] {
            begin_table(out, name, 0, handles);
            tag(out, 0, "ENDTAB");
        }

        let table = begin_table(out, "APPID", 1, handles);
        begin_record(out, "APPID", 5, &handles.fresh(), &table);
        tag(out, 100, "AcDbRegAppTableRecord");
        tag(out, 2, "ACAD");
        tag(out, 70, 0);
        tag(out, 0, "ENDTAB");

        let table = begin_table(out, "DIMSTYLE", 1, handles);
        tag(out, 100, "AcDbDimStyleTable");
        tag(out, 71, 1);
        // A dimension style's own handle has a code of its own.
        begin_record(out, "DIMSTYLE", 105, &handles.fresh(), &table);
        write_dimension_style(out, &text_style)?;
        tag(out, 0, "ENDTAB");

        let table = begin_table(out, "BLOCK_RECORD", blocks.len(), handles);
        for block in blocks {
            begin_record(out, "BLOCK_RECORD", 5, &block.record, &table);
            tag(out, 100, "AcDbBlockTableRecord");
            tag(out, 2, &block.name);
        }
        tag(out, 0, "ENDTAB");
        tag(out, 0, "ENDSEC");
        Ok(())
    }
}

fn section(out: &mut String, name: &str) {
    tag(out, 0, "SECTION");
    tag(out, 2, name);
}

fn fits(out: &str) -> Result<(), Error> {
    if out.len() > MAX_BYTES {
        return Err(Error::Encode("DXF page exceeds 64 MiB".into()));
    }
    Ok(())
}

/// Starts a table and returns its handle.
fn begin_table(out: &mut String, name: &str, count: usize, handles: &mut Handles) -> String {
    let handle = handles.fresh();
    tag(out, 0, "TABLE");
    tag(out, 2, name);
    tag(out, 5, &handle);
    tag(out, 330, 0);
    tag(out, 100, "AcDbSymbolTable");
    tag(out, 70, count);
    handle
}

fn begin_record(out: &mut String, name: &str, handle_code: u16, handle: &str, table: &str) {
    tag(out, 0, name);
    tag(out, handle_code, handle);
    tag(out, 330, table);
    tag(out, 100, "AcDbSymbolTableRecord");
}

/// The view a program opens the file with: the whole sheet, seen from above.
fn write_view_of_page(out: &mut String, [width, height]: [f64; 2]) -> Result<(), Error> {
    const ASPECT: f64 = 1.5;
    tag(out, 2, "*ACTIVE");
    tag(out, 70, 0);
    point(out, 10, [0.0, 0.0])?;
    point(out, 11, [1.0, 1.0])?;
    point(out, 12, [width / 2.0, height / 2.0])?;
    point(out, 13, [0.0, 0.0])?;
    point(out, 14, [10.0, 10.0])?;
    point(out, 15, [10.0, 10.0])?;
    point(out, 16, [0.0, 0.0])?;
    tag(out, 36, 1);
    point3(out, 17, [0.0, 0.0])?;
    number(out, 40, height.max(width / ASPECT) * 1.05)?;
    number(out, 41, ASPECT)?;
    number(out, 42, 50.0)?;
    for (code, value) in [
        (43, 0),
        (44, 0),
        (50, 0),
        (51, 0),
        (71, 0),
        (72, 1000),
        (73, 1),
        (74, 3),
        (75, 0),
        (76, 0),
        (77, 0),
        (78, 0),
    ] {
        tag(out, code, value);
    }
    Ok(())
}

/// The dimension style the blocks are drawn in, so a program that draws a dimension again
/// arrives at the same picture.
fn write_dimension_style(out: &mut String, text_style: &str) -> Result<(), Error> {
    use crate::dimensions::{ARROW, EXTENSION_PAST, GAP};
    tag(out, 100, "AcDbDimStyleTableRecord");
    tag(out, 2, STYLE);
    tag(out, 70, 0);
    for (code, value) in [
        (40, 1.0),
        (41, ARROW),
        (42, GAP),
        (43, 3.75),
        (44, EXTENSION_PAST),
        (140, DIMENSION_TEXT),
        (141, 0.0),
        (144, 1.0),
        (147, GAP),
    ] {
        number(out, code, value)?;
    }
    // Level text in a gap of the line, a decimal point, and no trailing zeros.
    for (code, value) in [
        (71, 0),
        (72, 0),
        (73, 1),
        (74, 1),
        (77, 0),
        (78, 8),
        (271, 4),
        (272, 4),
        (277, 2),
        (278, 46),
    ] {
        tag(out, code, value);
    }
    tag(out, 340, text_style);
    Ok(())
}

fn write_block(out: &mut String, block: &Block<'_>, handles: &mut Handles) -> Result<(), Error> {
    tag(out, 0, "BLOCK");
    tag(out, 5, handles.fresh());
    tag(out, 330, &block.record);
    tag(out, 100, "AcDbEntity");
    tag(out, 8, "0");
    tag(out, 100, "AcDbBlockBegin");
    tag(out, 2, &block.name);
    // 1 is a block without a name of its own, as a dimension's is.
    tag(out, 70, u8::from(block.name.starts_with("*D")));
    point3(out, 10, [0.0, 0.0])?;
    tag(out, 3, &block.name);
    tag(out, 1, "");
    let place = Place {
        layer: "0",
        owner: &block.record,
        block: None,
    };
    for entity in block.drawing {
        entity.write(out, &place, handles)?;
    }
    tag(out, 0, "ENDBLK");
    tag(out, 5, handles.fresh());
    tag(out, 330, &block.record);
    tag(out, 100, "AcDbEntity");
    tag(out, 8, "0");
    tag(out, 100, "AcDbBlockEnd");
    Ok(())
}

fn write_objects(out: &mut String, handles: &mut Handles) {
    let root = handles.fresh();
    let groups = handles.fresh();
    section(out, "OBJECTS");
    for (handle, owner, entry) in [(&root, "0", Some(&groups)), (&groups, root.as_str(), None)] {
        tag(out, 0, "DICTIONARY");
        tag(out, 5, handle);
        tag(out, 330, owner);
        tag(out, 100, "AcDbDictionary");
        tag(out, 281, 1);
        if let Some(entry) = entry {
            tag(out, 3, "ACAD_GROUP");
            tag(out, 350, entry);
        }
    }
    tag(out, 0, "ENDSEC");
}

fn valid_layer(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-".contains(c))
}
