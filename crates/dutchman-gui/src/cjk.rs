//! A Chinese font from the computer's own fonts, for the Simplified Chinese catalog.
//!
//! Neither the app's fonts nor egui's defaults have Chinese characters, and a font that does is
//! larger than the rest of the download. So the font is looked for only when Chinese is chosen,
//! and without one the app stays in English rather than drawing empty boxes.

use std::collections::BTreeSet;
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
use std::io::Read as _;
use std::path::{Path, PathBuf};
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
use std::process::{Command, Stdio};
use std::sync::OnceLock;
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
use std::time::{Duration, Instant};

use ab_glyph::{Font as _, FontRef, VariableFont as _};
use eframe::egui;

use crate::i18n::{self, Locale, Text};

/// A variable font whose default weight is below this draws hairlines, because egui applies no
/// variations: such a font is used only when there is nothing else.
const LIGHTEST_READABLE_WEIGHT: f32 = 300.0;

/// A font file's contents and the face to use from it.
pub(crate) struct SystemFont {
    pub(crate) bytes: Vec<u8>,
    pub(crate) index: u32,
}

/// Which face of a font file to use.
enum Face {
    At(u32),
    /// The face of this family with the weight nearest Regular, for collections whose order
    /// differs between releases.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Family(&'static str),
}

/// How a usable font draws.
#[derive(Debug, PartialEq)]
enum Drawn {
    Well,
    Thin,
}

/// The computer's Chinese font, looked for once.
pub(crate) fn font() -> Option<&'static SystemFont> {
    static FONT: OnceLock<Option<SystemFont>> = OnceLock::new();
    FONT.get_or_init(|| {
        let found = first_usable(candidates());
        if found.is_none() {
            // A log line: English on purpose.
            log::warn!("{}", i18n::text(Locale::En, Text::NoChineseFont));
        }
        found
    })
    .as_ref()
}

/// Says why the app is in English when Chinese was chosen and no font can draw it.
pub(crate) fn notice(ui: &mut egui::Ui) {
    if i18n::chosen_locale() == Locale::ZhCn && font().is_none() {
        let colour = ui.visuals().warn_fg_color;
        // No font can draw the Chinese: English on purpose.
        ui.colored_label(colour, i18n::text(Locale::En, Text::NoChineseFont));
    }
}

/// Every Chinese character and full-width mark the Chinese catalog writes.
fn required_characters() -> BTreeSet<char> {
    i18n::ZH_CN
        .chars()
        .filter(|&character| i18n::is_wide(character) && !character.is_whitespace())
        .collect()
}

/// Whether face `index` of a font file parses and has an outline for every character the
/// catalog needs, and how it draws them. egui stops the program on a font it cannot parse, so
/// nothing else is handed to it.
fn usable(bytes: &[u8], index: u32) -> Option<Drawn> {
    let font = FontRef::try_from_slice_and_index(bytes, index).ok()?;
    let complete = required_characters().into_iter().all(|character| {
        let glyph = font.glyph_id(character);
        glyph.0 != 0 && font.outline(glyph).is_some()
    });
    if !complete {
        return None;
    }
    let thin = font
        .variations()
        .iter()
        .any(|axis| axis.tag == *b"wght" && axis.default_value < LIGHTEST_READABLE_WEIGHT);
    Some(if thin { Drawn::Thin } else { Drawn::Well })
}

/// The face of `family` in a font file whose weight is nearest Regular.
fn face_of_family(bytes: &[u8], family: &str) -> Option<u32> {
    let faces = ttf_parser::fonts_in_collection(bytes).unwrap_or(1);
    (0..faces)
        .filter_map(|index| {
            let face = ttf_parser::Face::parse(bytes, index).ok()?;
            let named = face.names().into_iter().any(|name| {
                matches!(
                    name.name_id,
                    ttf_parser::name_id::FAMILY | ttf_parser::name_id::TYPOGRAPHIC_FAMILY
                ) && name.to_string().is_some_and(|value| value == family)
            });
            named.then(|| (face.weight().to_number().abs_diff(400), index))
        })
        .min()
        .map(|(_, index)| index)
}

/// The first candidate that draws Chinese well, else the first that draws it thin: thin
/// Chinese can still be read, and English is not what was asked for.
fn first_usable(candidates: impl IntoIterator<Item = (PathBuf, Face)>) -> Option<SystemFont> {
    let mut thin = None;
    for (path, face) in candidates {
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        let index = match face {
            Face::At(index) => Some(index),
            Face::Family(family) => face_of_family(&bytes, family),
        };
        let Some(index) = index else {
            continue;
        };
        match usable(&bytes, index) {
            Some(Drawn::Well) => return Some(SystemFont { bytes, index }),
            Some(Drawn::Thin) => {
                thin.get_or_insert(SystemFont { bytes, index });
            }
            None => {}
        }
    }
    thin
}

/// Where Windows keeps a Simplified Chinese font, best first.
#[cfg(target_os = "windows")]
fn candidates() -> Vec<(PathBuf, Face)> {
    let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    let fonts = Path::new(&windows).join("Fonts");
    [
        "msyh.ttc",
        "msyh.ttf",
        "Deng.ttf",
        "simhei.ttf",
        "simsun.ttc",
    ]
    .into_iter()
    .map(|name| (fonts.join(name), Face::At(0)))
    .collect()
}

/// Where macOS keeps a Simplified Chinese font, best first. The face is found by name in the
/// collections. PingFang comes last because recent releases store it in a form egui cannot
/// draw, or not in this folder at all.
#[cfg(target_os = "macos")]
fn candidates() -> Vec<(PathBuf, Face)> {
    [
        (
            "/System/Library/Fonts/Hiragino Sans GB.ttc",
            Face::Family("Hiragino Sans GB"),
        ),
        (
            "/System/Library/Fonts/STHeiti Light.ttc",
            Face::Family("Heiti SC"),
        ),
        (
            "/System/Library/Fonts/Supplemental/Songti.ttc",
            Face::Family("Songti SC"),
        ),
        (
            "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
            Face::At(0),
        ),
        ("/Library/Fonts/Arial Unicode.ttf", Face::At(0)),
        (
            "/System/Library/Fonts/PingFang.ttc",
            Face::Family("PingFang SC"),
        ),
    ]
    .into_iter()
    .map(|(path, face)| (Path::new(path).to_path_buf(), face))
    .collect()
}

/// Fontconfig's answer first, then where common distributions put a Chinese font.
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn candidates() -> Vec<(PathBuf, Face)> {
    // Face 2 of the Noto CJK collections is Simplified Chinese.
    let known = [
        ("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc", 2),
        (
            "/usr/share/fonts/google-noto-sans-cjk-fonts/NotoSansCJK-Regular.ttc",
            2,
        ),
        (
            "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
            2,
        ),
        ("/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc", 2),
        ("/usr/share/fonts/truetype/wqy/wqy-microhei.ttc", 0),
        ("/usr/share/fonts/wqy-microhei/wqy-microhei.ttc", 0),
        ("/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc", 0),
        (
            "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
            0,
        ),
        (
            "/usr/share/fonts/google-droid-sans-fonts/DroidSansFallbackFull.ttf",
            0,
        ),
        // Thin as egui draws it, so only when nothing above is installed.
        (
            "/usr/share/fonts/google-noto-sans-cjk-vf-fonts/NotoSansCJK-VF.ttc",
            2,
        ),
    ];
    fontconfig_match()
        .into_iter()
        .chain(
            known
                .into_iter()
                .map(|(path, index)| (Path::new(path).to_path_buf(), index)),
        )
        .map(|(path, index)| (path, Face::At(index)))
        .collect()
}

/// How long `fc-match` may take before the known paths are tried without it: the first frame
/// waits for this.
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
const FONTCONFIG_LIMIT: Duration = Duration::from_secs(2);

/// The file and face fontconfig picks for Simplified Chinese, preferring Noto's.
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn fontconfig_match() -> Option<(PathBuf, u32)> {
    let mut command = dutchman_launcher::background_command("fc-match");
    command.args(["--format=%{file}\n%{index}", "Noto Sans CJK SC:lang=zh-cn"]);
    parse_match(&answer_within(&mut command, FONTCONFIG_LIMIT)?)
}

/// What a program with a short answer printed, or nothing if it failed or ran past `limit`, in
/// which case it is stopped.
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn answer_within(command: &mut Command, limit: Duration) -> Option<String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => {
                let mut answer = String::new();
                child.stdout.take()?.read_to_string(&mut answer).ok()?;
                return Some(answer);
            }
            Ok(Some(_)) => return None,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(None) | Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// `fc-match` output: the file on one line and the face on the next. The upper half of the
/// face number names a variable font's instance, such as its Regular weight. egui cannot apply
/// one, so only the face is kept, and [`usable`] judges the weight the face draws by default.
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn parse_match(output: &str) -> Option<(PathBuf, u32)> {
    let (file, index) = output.trim_end().split_once('\n')?;
    let index: u32 = index.parse().ok()?;
    Some((Path::new(file).to_path_buf(), index & 0xffff))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A table directory entry's tag and the table.
    type Table = (&'static [u8; 4], Vec<u8>);

    fn words(values: &[u16]) -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| value.to_be_bytes())
            .collect()
    }

    fn longs(values: &[u32]) -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| value.to_be_bytes())
            .collect()
    }

    /// The smallest font that names itself and draws `characters`, made here so the tests need
    /// no font file: every character is the same triangle. `variable` adds a weight axis with
    /// that default. `start` is where the font begins in its file, for a collection.
    fn test_face(
        characters: &BTreeSet<char>,
        family: &str,
        weight: u16,
        variable: Option<u16>,
        start: u32,
    ) -> Vec<u8> {
        // Version 0, whose third number is the weight.
        let mut os2 = words(&[0, 0, weight]);
        os2.resize(78, 0);

        let groups = u32::try_from(characters.len()).unwrap();
        // One encoding record (Windows, full Unicode), then a format 12 subtable.
        let mut cmap = words(&[0, 1, 3, 10]);
        cmap.extend(longs(&[12]));
        cmap.extend(words(&[12, 0]));
        cmap.extend(longs(&[16 + 12 * groups, 0, groups]));
        for &character in characters {
            cmap.extend(longs(&[u32::from(character), u32::from(character), 1]));
        }

        // Glyph 0 is empty; glyph 1 is one contour of three points on the curve.
        let mut glyf = words(&[1, 0, 0, 1000, 700, 2, 0]);
        glyf.extend([1, 1, 1]);
        glyf.extend(words(&[0, 500, 500, 0, 700, 700_u16.wrapping_neg()]));
        glyf.push(0);
        // Short offsets, which count in pairs of bytes.
        let loca = words(&[0, 0, u16::try_from(glyf.len() / 2).unwrap()]);

        let mut head = longs(&[0x0001_0000, 0x0001_0000, 0, 0x5F0F_3CF5]);
        head.extend(words(&[0, 1000]));
        head.resize(54, 0);
        let mut hhea = longs(&[0x0001_0000]);
        hhea.extend(words(&[800, 200_u16.wrapping_neg()]));
        hhea.resize(34, 0);
        hhea.extend(words(&[2]));
        let hmtx = words(&[1000, 0, 1000, 0]);
        let mut maxp = longs(&[0x0000_5000]);
        maxp.extend(words(&[2]));

        let text: Vec<u8> = family.encode_utf16().flat_map(u16::to_be_bytes).collect();
        let length = u16::try_from(text.len()).unwrap();
        let mut name = words(&[0, 1, 18, 3, 1, 0x409, 1, length, 0]);
        name.extend(text);

        // In the order of their tags, as a table directory is.
        let mut tables: Vec<Table> = vec![(b"OS/2", os2), (b"cmap", cmap)];
        if let Some(default) = variable {
            let mut fvar = longs(&[0x0001_0000]);
            fvar.extend(words(&[16, 2, 1, 20, 0, 8]));
            fvar.extend(b"wght");
            fvar.extend(longs(&[100 << 16, u32::from(default) << 16, 900 << 16]));
            fvar.extend(words(&[0, 256]));
            tables.push((b"fvar", fvar));
        }
        tables.extend([
            (b"glyf", glyf),
            (b"head", head),
            (b"hhea", hhea),
            (b"hmtx", hmtx),
            (b"loca", loca),
            (b"maxp", maxp),
            (b"name", name),
        ]);

        let count = u16::try_from(tables.len()).unwrap();
        let mut font = longs(&[0x0001_0000]);
        font.extend(words(&[count, 0, 0, 0]));
        let mut offset = start + 12 + 16 * u32::from(count);
        let mut bodies = Vec::new();
        for (tag, mut table) in tables {
            let length = u32::try_from(table.len()).unwrap();
            font.extend(tag);
            font.extend(longs(&[0, offset, length]));
            table.resize(table.len().next_multiple_of(4), 0);
            offset += u32::try_from(table.len()).unwrap();
            bodies.extend(table);
        }
        font.extend(bodies);
        font
    }

    fn test_font(characters: &BTreeSet<char>, variable: Option<u16>) -> Vec<u8> {
        test_face(characters, "Test", 400, variable, 0)
    }

    fn test_collection(faces: &[(&str, u16)]) -> Vec<u8> {
        let count = u32::try_from(faces.len()).unwrap();
        let mut start = 12 + 4 * count;
        let mut offsets = Vec::new();
        let mut bodies = Vec::new();
        for &(family, weight) in faces {
            let face = test_face(&required_characters(), family, weight, None, start);
            offsets.push(start);
            start += u32::try_from(face.len()).unwrap();
            bodies.extend(face);
        }
        let mut file = b"ttcf".to_vec();
        file.extend(longs(&[0x0001_0000, count]));
        file.extend(longs(&offsets));
        file.extend(bodies);
        file
    }

    #[test]
    fn a_font_with_every_character_of_the_catalog_is_used() {
        let all = required_characters();
        assert!(all.len() > 100);
        assert_eq!(usable(&test_font(&all, None), 0), Some(Drawn::Well));

        let mut short = all;
        short.pop_last();
        assert_eq!(usable(&test_font(&short, None), 0), None);
    }

    #[test]
    fn a_font_without_chinese_characters_is_not_used() {
        let latin = include_bytes!("../assets/fonts/IBMPlexSans-Regular.ttf");
        assert_eq!(usable(latin, 0), None);
        assert_eq!(usable(b"not a font", 0), None);
    }

    #[test]
    fn a_thin_variable_font_is_used_only_when_there_is_no_other() {
        let all = required_characters();
        let folder = tempfile::tempdir().unwrap();
        let thin = folder.path().join("thin.ttf");
        let regular = folder.path().join("regular.ttf");
        let absent = folder.path().join("absent.ttf");
        std::fs::write(&thin, test_font(&all, Some(100))).unwrap();
        std::fs::write(&regular, test_font(&all, Some(400))).unwrap();

        let pick = |paths: &[&PathBuf]| {
            first_usable(paths.iter().map(|&path| (path.clone(), Face::At(0))))
                .map(|font| font.bytes)
        };
        assert_eq!(pick(&[&thin, &regular]), std::fs::read(&regular).ok());
        assert_eq!(pick(&[&absent, &thin]), std::fs::read(&thin).ok());
        assert_eq!(pick(&[&absent]), None);
    }

    #[test]
    fn a_face_is_found_by_its_family_and_weight() {
        let file = test_collection(&[("Songti SC", 900), ("Songti TC", 400), ("Songti SC", 400)]);
        assert_eq!(face_of_family(&file, "Songti SC"), Some(2));
        assert_eq!(face_of_family(&file, "Songti TC"), Some(1));
        assert_eq!(face_of_family(&file, "Heiti SC"), None);
        assert_eq!(usable(&file, 2), Some(Drawn::Well));
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    #[test]
    fn a_program_that_does_not_answer_in_time_is_stopped() {
        let started = Instant::now();
        let mut silent = dutchman_launcher::background_command("sleep");
        silent.arg("30");
        assert_eq!(answer_within(&mut silent, Duration::from_millis(50)), None);
        assert!(started.elapsed() < Duration::from_secs(20));

        let mut quick = dutchman_launcher::background_command("echo");
        quick.arg("font");
        assert_eq!(
            answer_within(&mut quick, Duration::from_secs(20)).as_deref(),
            Some("font\n")
        );
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    #[test]
    fn fontconfig_answers_give_a_file_and_a_face() {
        assert_eq!(
            parse_match("/fonts/a b.ttc\n2"),
            Some((PathBuf::from("/fonts/a b.ttc"), 2))
        );
        assert_eq!(
            parse_match("/fonts/vf.ttc\n196610\n"),
            Some((PathBuf::from("/fonts/vf.ttc"), 2))
        );
        assert_eq!(parse_match(""), None);
        assert_eq!(parse_match("/fonts/a.ttf\nnone"), None);
    }
}
