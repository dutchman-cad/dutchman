//! Reading the folder that Dutchman hands to a module.
//!
//! [`Handover::open`] reads `manifest.json`, `history.json`, and, for an assembly,
//! `assembly.json`. It reads nothing outside the folder: a name in a document that leads out of
//! it, also through a link, is refused. Files over the [`Limits`] are refused too.
//!
//! `shape.step` is not read. [`Handover::shape`] says where it is.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

use serde::de::DeserializeOwned;
use serde::Deserialize;

use crate::assembly::{Assembly, Instance, Part, PartKind, Placement};
use crate::history::History;
use crate::manifest::{self, Manifest};
use crate::{Error, Id, Units};

/// The file every folder begins with.
///
/// ```
/// assert_eq!(dutchman_module::folder::MANIFEST, "manifest.json");
/// ```
pub const MANIFEST: &str = "manifest.json";

const MIB: u64 = 1024 * 1024;

/// How much [`Handover::open_with`] reads at most.
///
/// ```
/// use dutchman_module::folder::Limits;
/// let small = Limits { history_bytes: 1024 * 1024, ..Limits::default() };
/// assert_eq!(small.depth, 32);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The size of a `manifest.json`, in bytes. 1 MiB by default.
    pub manifest_bytes: u64,
    /// The size of a `history.json`, in bytes. 256 MiB by default.
    pub history_bytes: u64,
    /// The size of an `assembly.json`, in bytes. 256 MiB by default.
    pub assembly_bytes: u64,
    /// How many levels of assemblies one can be nested in. 32 by default, as in Dutchman.
    pub depth: usize,
    /// How many instances [`Handover::placed_instances`] lists, over all levels. 1,000,000 by
    /// default.
    pub instances: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            manifest_bytes: MIB,
            history_bytes: 256 * MIB,
            assembly_bytes: 256 * MIB,
            depth: 32,
            instances: 1_000_000,
        }
    }
}

/// Reads one JSON document. It looks at the schema first, so a newer version gets a message that
/// says so, and not one about a field.
pub(crate) fn document<T: DeserializeOwned>(bytes: &[u8], schema: &str) -> Result<T, Error> {
    #[derive(Deserialize)]
    struct Head {
        schema: Option<String>,
    }
    let head: Head = serde_json::from_slice(bytes)
        .map_err(|err| format!("we could not read this as a {schema} document: {err}"))?;
    match head.schema {
        Some(found) if found == schema => {}
        Some(found) => {
            let found: String = found.chars().take(80).collect();
            return Err(format!(
                "the document says it is {found:?}, and this module reads {schema}. Update the \
                 module or Dutchman"
            )
            .into());
        }
        None => {
            return Err(format!(
                "the document doesn't say its schema, and this module reads {schema}"
            )
            .into())
        }
    }
    serde_json::from_slice(bytes).map_err(|err| {
        format!("we could not read this {schema} document: {err}. Update the module or Dutchman")
            .into()
    })
}

/// Refuses units other than millimeters and radians.
pub(crate) fn known_units(units: &Units) -> Result<(), Error> {
    if units.are_known() {
        return Ok(());
    }
    Err(format!(
        "the document is in {:?} and {:?}, and this module reads mm and rad. Update the module",
        units.length, units.angle
    )
    .into())
}

/// Refuses a name that could lead out of a folder on any system.
fn plain_name(name: &str) -> Result<(), Error> {
    let plain = !name.is_empty()
        && !name.contains(['\\', ':', '\0'])
        && Path::new(name)
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
    if plain {
        return Ok(());
    }
    Err(format!("{name:?} is not a name inside the folder").into())
}

/// The path of something a document names, when it is inside `folder`. `folder` has to be the
/// real path of the folder, without links.
fn inside(folder: &Path, name: &str) -> Result<PathBuf, Error> {
    plain_name(name)?;
    let path = fs::canonicalize(folder.join(name)).map_err(|err| Error::from(err).at(name))?;
    if path == folder || !path.starts_with(folder) {
        return Err(format!("{name:?} leads out of the folder").into());
    }
    Ok(path)
}

/// The bytes of a file in `folder`, unless there are more than `limit`.
fn read(folder: &Path, name: &str, limit: u64) -> Result<Vec<u8>, Error> {
    let path = inside(folder, name)?;
    let about = |err: std::io::Error| Error::from(err).at(name);
    // Asked before opening, because opening a pipe would wait for its other end.
    if !fs::metadata(&path).map_err(about)?.is_file() {
        return Err(format!("{name}: this is not a regular file").into());
    }
    let mut bytes = Vec::new();
    File::open(&path)
        .and_then(|file| file.take(limit.saturating_add(1)).read_to_end(&mut bytes))
        .map_err(about)?;
    if bytes.len() as u64 > limit {
        return Err(
            format!("{name}: larger than {limit} bytes, the most this module reads").into(),
        );
    }
    Ok(bytes)
}

fn read_manifest(folder: &Path, limits: &Limits) -> Result<Manifest, Error> {
    let bytes = read(folder, MANIFEST, limits.manifest_bytes)?;
    let manifest: Manifest = document(&bytes, manifest::SCHEMA).map_err(|err| err.at(MANIFEST))?;
    known_units(&manifest.units).map_err(|err| err.at(MANIFEST))?;
    if let Some(manifest::Kind::Unknown(kind)) = &manifest.kind {
        let kind: String = kind.chars().take(80).collect();
        return Err(format!(
            "{MANIFEST}: this folder holds a design of the kind {kind:?}, which this module does \
             not know. Update the module"
        )
        .into());
    }
    Ok(manifest)
}

/// The assembly document a manifest names. `None` for a part.
fn read_assembly(
    folder: &Path,
    manifest: &Manifest,
    limits: &Limits,
) -> Result<Option<Assembly>, Error> {
    if manifest.kind != Some(manifest::Kind::Assembly) {
        return Ok(None);
    }
    let Some(name) = &manifest.assembly else {
        return Err(
            format!("{MANIFEST}: this is an assembly, but no assembly document is named").into(),
        );
    };
    let bytes = read(folder, name, limits.assembly_bytes)?;
    Assembly::from_json(&bytes)
        .map(Some)
        .map_err(|err| err.at(name))
}

/// The folder of a design, read and checked.
///
/// ```no_run
/// use dutchman_module::Handover;
/// let design = Handover::open("handover")?;
/// println!("{} has {} steps", design.manifest().name, design.history().steps.len());
/// # Ok::<(), dutchman_module::Error>(())
/// ```
#[derive(Clone, Debug)]
pub struct Handover {
    /// The real path, without links.
    folder: PathBuf,
    limits: Limits,
    /// How many assemblies this one was opened through.
    depth: usize,
    manifest: Manifest,
    history: History,
    assembly: Option<Assembly>,
    shape: Option<PathBuf>,
}

impl Handover {
    /// Reads a folder with the default [`Limits`].
    ///
    /// ```
    /// use dutchman_module::Handover;
    /// // The message is for a person, and Dutchman shows it.
    /// let message = Handover::open("no such folder").unwrap_err().to_string();
    /// assert!(message.starts_with("no such folder: "));
    /// ```
    pub fn open(folder: impl AsRef<Path>) -> Result<Self, Error> {
        Self::open_with(folder, Limits::default())
    }

    /// Reads a folder with limits of your own.
    ///
    /// ```no_run
    /// use dutchman_module::{folder::Limits, Handover};
    /// let limits = Limits { history_bytes: 10_000_000, ..Limits::default() };
    /// let design = Handover::open_with("handover", limits)?;
    /// # Ok::<(), dutchman_module::Error>(())
    /// ```
    pub fn open_with(folder: impl AsRef<Path>, limits: Limits) -> Result<Self, Error> {
        let folder = folder.as_ref();
        let real = fs::canonicalize(folder).map_err(|err| Error::from(err).at(folder.display()))?;
        if !real.is_dir() {
            return Err(format!("{}: this is not a folder", folder.display()).into());
        }
        Self::level(real, limits, 0)
    }

    fn level(folder: PathBuf, limits: Limits, depth: usize) -> Result<Self, Error> {
        let manifest = read_manifest(&folder, &limits)?;
        let bytes = read(&folder, &manifest.history, limits.history_bytes)?;
        let history = History::from_json(&bytes).map_err(|err| err.at(&manifest.history))?;
        drop(bytes);
        let assembly = read_assembly(&folder, &manifest, &limits)?;
        let shape = match &manifest.shape {
            Some(name) => shape_file(&folder, name)?,
            None => None,
        };
        Ok(Self {
            folder,
            limits,
            depth,
            manifest,
            history,
            assembly,
            shape,
        })
    }

    /// The folder's real path, without links.
    ///
    /// ```no_run
    /// # let design = dutchman_module::Handover::open("handover")?;
    /// println!("Reading {}", design.folder().display());
    /// # Ok::<(), dutchman_module::Error>(())
    /// ```
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// The manifest.
    ///
    /// ```no_run
    /// # let design = dutchman_module::Handover::open("handover")?;
    /// println!("{} from {}", design.manifest().name, design.manifest().source.format);
    /// # Ok::<(), dutchman_module::Error>(())
    /// ```
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// The history. For an assembly, it is the history of the assembly file itself.
    ///
    /// ```no_run
    /// # let design = dutchman_module::Handover::open("handover")?;
    /// for step in &design.history().steps {
    ///     println!("{}: {}", step.name, step.operation.kind());
    /// }
    /// # Ok::<(), dutchman_module::Error>(())
    /// ```
    pub fn history(&self) -> &History {
        &self.history
    }

    /// The assembly. `None`: the design is a single part.
    ///
    /// ```no_run
    /// # let design = dutchman_module::Handover::open("handover")?;
    /// let parts = design.assembly().map_or(1, |assembly| assembly.parts.len());
    /// # Ok::<(), dutchman_module::Error>(())
    /// ```
    pub fn assembly(&self) -> Option<&Assembly> {
        self.assembly.as_ref()
    }

    /// The path of the exact shape, a STEP file. `None`: there is none, and `shape_missing` in the
    /// [`manifest`](Self::manifest) says why.
    ///
    /// The manifest can name a shape that isn't in the folder, as in the examples of Dutchman's
    /// documentation. It is `None` then too, and `shape` in the manifest still has the name.
    ///
    /// ```no_run
    /// # let design = dutchman_module::Handover::open("handover")?;
    /// if let Some(step_file) = design.shape() {
    ///     println!("The exact shape is in {}", step_file.display());
    /// }
    /// # Ok::<(), dutchman_module::Error>(())
    /// ```
    pub fn shape(&self) -> Option<&Path> {
        self.shape.as_deref()
    }

    /// Opens the folder of a part of this assembly.
    ///
    /// It fails when the part is unread, with the part's own reason.
    ///
    /// ```no_run
    /// # let design = dutchman_module::Handover::open("handover")?;
    /// if let Some(assembly) = design.assembly() {
    ///     for part in &assembly.parts {
    ///         match design.part(&part.id) {
    ///             Ok(own) => println!("{}: {} steps", part.name, own.history().steps.len()),
    ///             Err(why) => println!("{why}"),
    ///         }
    ///     }
    /// }
    /// # Ok::<(), dutchman_module::Error>(())
    /// ```
    pub fn part(&self, id: &str) -> Result<Self, Error> {
        let Some(assembly) = &self.assembly else {
            return Err("this design is a single part, so it has no parts to open".into());
        };
        let part = assembly
            .part(id)
            .ok_or_else(|| format!("the assembly has no part {id:?}"))?;
        let folder = part_folder(&self.folder, part)?;
        let depth = deeper(self.depth, &self.limits)?;
        Self::level(folder, self.limits, depth).map_err(|err| err.at(&part.name))
    }

    /// Where an instance is in the top assembly, over all levels.
    ///
    /// With the placements P1, P2, and P3 of the instances along the path, it is P1 × P2 × P3: a
    /// point of the part first goes through P3, then P2, and then P1. An empty path is the
    /// assembly itself, which is at [`Placement::IDENTITY`].
    ///
    /// It fails when an instance on the way has no place or doesn't exist.
    ///
    /// ```no_run
    /// # let design = dutchman_module::Handover::open("handover")?;
    /// let path = ["instance-2".to_owned(), "instance-1".to_owned()];
    /// let origin = design.total_placement(&path)?.origin;
    /// # Ok::<(), dutchman_module::Error>(())
    /// ```
    pub fn total_placement(&self, path: &[Id]) -> Result<Placement, Error> {
        let mut total = Placement::IDENTITY;
        let mut folder = self.folder.clone();
        let mut below: Option<Assembly> = None;
        let mut depth = self.depth;
        let mut ids = path.iter().peekable();
        while let Some(id) = ids.next() {
            let assembly = match &below {
                Some(assembly) => assembly,
                None => self
                    .assembly
                    .as_ref()
                    .ok_or("this design is a single part, so it has no instances")?,
            };
            let instance = assembly
                .instance(id)
                .ok_or_else(|| format!("{:?} has no instance {id:?}", assembly.name))?;
            let own = instance.placement.ok_or_else(|| unplaced(instance))?;
            total = total.compose(&own);
            if ids.peek().is_none() {
                break;
            }
            let part = instance
                .part
                .as_deref()
                .and_then(|part| assembly.part(part))
                .ok_or_else(|| format!("the instance {id:?} names no part of the assembly"))?;
            folder = part_folder(&folder, part)?;
            depth = deeper(depth, &self.limits)?;
            let manifest = read_manifest(&folder, &self.limits).map_err(|e| e.at(&part.name))?;
            let next = read_assembly(&folder, &manifest, &self.limits)
                .map_err(|err| err.at(&part.name))?
                .ok_or_else(|| {
                    format!("{:?} is a single part, so it has no instances", part.name)
                })?;
            below = Some(next);
        }
        Ok(total)
    }

    /// Every instance of every level, each with its place in the top assembly.
    ///
    /// An instance comes right before the ones inside it. A sub-assembly is in the list itself,
    /// and so is every instance without a place, with the reason. A single part gives an empty
    /// list. The bodies of [`Assembly::own_part`] are not an instance: look at that field too.
    ///
    /// It opens the folder of each sub-assembly once, and fails when one of them can't be read or
    /// when there are more instances than [`Limits::instances`].
    ///
    /// ```no_run
    /// # let design = dutchman_module::Handover::open("handover")?;
    /// for instance in design.placed_instances()? {
    ///     match (instance.placement, instance.unplaced) {
    ///         (Some(place), _) => println!("{:?} is at {:?}", instance.name, place.origin),
    ///         (None, why) => println!("{:?} has no place: {why:?}", instance.name),
    ///     }
    /// }
    /// # Ok::<(), dutchman_module::Error>(())
    /// ```
    pub fn placed_instances(&self) -> Result<Vec<PlacedInstance>, Error> {
        let mut walk = Expand {
            limits: &self.limits,
            read: HashMap::new(),
            found: Vec::new(),
        };
        if let Some(assembly) = &self.assembly {
            let top = Above {
                path: &[],
                placement: Ok(Placement::IDENTITY),
                visible: Some(true),
                depth: self.depth,
            };
            walk.level(&self.folder, assembly, &top)?;
        }
        Ok(walk.found)
    }
}

/// The path of the shape. A folder without the file it names has no shape to offer.
fn shape_file(folder: &Path, name: &str) -> Result<Option<PathBuf>, Error> {
    let about = |err: Error| err.at(MANIFEST);
    plain_name(name).map_err(about)?;
    if let Err(err) = fs::symlink_metadata(folder.join(name)) {
        if err.kind() == std::io::ErrorKind::NotFound {
            return Ok(None);
        }
    }
    let path = inside(folder, name).map_err(about)?;
    if !path.is_file() {
        return Err(format!("{name}: this is not a regular file").into());
    }
    Ok(Some(path))
}

fn part_folder(folder: &Path, part: &Part) -> Result<PathBuf, Error> {
    let Some(name) = &part.folder else {
        let why = part.reason.as_deref();
        let why = why.unwrap_or("it has no folder, and the document doesn't say why");
        return Err(Error::new(why).at(&part.name));
    };
    let path = inside(folder, name).map_err(|err| err.at(&part.name))?;
    if !path.is_dir() {
        return Err(format!("{}: {name:?} is not a folder", part.name).into());
    }
    Ok(path)
}

fn deeper(depth: usize, limits: &Limits) -> Result<usize, Error> {
    let next = depth.saturating_add(1);
    if next > limits.depth {
        return Err(format!(
            "the assemblies are nested more than {} levels deep, the most this module reads",
            limits.depth
        )
        .into());
    }
    Ok(next)
}

fn unplaced(instance: &Instance) -> String {
    let name = instance.name.as_deref().unwrap_or(&instance.id);
    match &instance.reason {
        Some(reason) => format!("{name}: {reason}"),
        None => format!("{name}: it has no place, and the document doesn't say why"),
    }
}

/// An instance of any level, with its place in the top assembly.
///
/// [`Handover::placed_instances`] makes them.
///
/// ```
/// use dutchman_module::folder::PlacedInstance;
/// /// Whether to draw it. Only a stated `false` hides it.
/// fn is_drawn(instance: &PlacedInstance) -> bool {
///     instance.placement.is_some() && instance.visible != Some(false)
/// }
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct PlacedInstance {
    /// The ids from the top assembly down to this instance.
    pub path: Vec<Id>,
    /// The occurrence's name in the source. `None`: not stated.
    pub name: Option<String>,
    /// The part it uses, as it is in the `assembly.json` of its level. Two levels can use the same
    /// id for different parts, so compare `folder`, not the id. `None`: not known.
    pub part: Option<Part>,
    /// The real path of the part's folder, for [`Handover::open`]. `None`: the part is unread or
    /// not known.
    pub folder: Option<PathBuf>,
    /// Its place in the top assembly, over all levels. `None`: see `unplaced`.
    pub placement: Option<Placement>,
    /// Why it has no place, ready to show to a person.
    pub unplaced: Option<String>,
    /// `false` when it or an assembly it is in is hidden. `None`: nothing says it is hidden, but
    /// the document doesn't state it for every level.
    pub visible: Option<bool>,
}

/// What the instances of a level share.
struct Above<'a> {
    path: &'a [Id],
    /// The place of the assembly itself, or why it has none.
    placement: Result<Placement, String>,
    visible: Option<bool>,
    depth: usize,
}

struct Expand<'a> {
    limits: &'a Limits,
    /// The sub-assemblies read so far, by the real path of their folder.
    read: HashMap<PathBuf, Rc<Assembly>>,
    found: Vec<PlacedInstance>,
}

impl Expand<'_> {
    /// Adds every instance of one level, and what is inside each. `deeper` ends the recursion.
    fn level(
        &mut self,
        folder: &Path,
        assembly: &Assembly,
        above: &Above<'_>,
    ) -> Result<(), Error> {
        for instance in &assembly.instances {
            if self.found.len() >= self.limits.instances {
                return Err(format!(
                    "the assembly has more than {} instances, the most this module lists",
                    self.limits.instances
                )
                .into());
            }
            let part = instance.part.as_deref().and_then(|id| assembly.part(id));
            let inner = match part {
                Some(part) if part.folder.is_some() => Some(part_folder(folder, part)?),
                _ => None,
            };
            let placement = match (&above.placement, &instance.placement) {
                (Ok(above), Some(own)) => Ok(above.compose(own)),
                (Err(why), _) => Err(why.clone()),
                (Ok(_), None) => Err(unplaced(instance)),
            };
            let visible = match (above.visible, instance.visible) {
                (Some(false), _) | (_, Some(false)) => Some(false),
                (Some(true), Some(true)) => Some(true),
                _ => None,
            };
            let mut path = above.path.to_vec();
            path.push(instance.id.clone());
            self.found.push(PlacedInstance {
                path: path.clone(),
                name: instance.name.clone(),
                part: part.cloned(),
                folder: inner.clone(),
                placement: placement.as_ref().ok().copied(),
                unplaced: placement.as_ref().err().cloned(),
                visible,
            });
            if let (Some(part), Some(inner)) = (part, inner) {
                if part.kind == PartKind::Assembly {
                    let depth = deeper(above.depth, self.limits)?;
                    let next = self.assembly(&inner, part)?;
                    let below = Above {
                        path: &path,
                        placement,
                        visible,
                        depth,
                    };
                    self.level(&inner, &next, &below)?;
                }
            }
        }
        Ok(())
    }

    fn assembly(&mut self, folder: &Path, part: &Part) -> Result<Rc<Assembly>, Error> {
        if let Some(assembly) = self.read.get(folder) {
            return Ok(Rc::clone(assembly));
        }
        let about = |err: Error| err.at(&part.name);
        let manifest = read_manifest(folder, self.limits).map_err(about)?;
        let assembly = read_assembly(folder, &manifest, self.limits)
            .map_err(about)?
            .ok_or("it is listed as an assembly, but its folder holds a single part")
            .map_err(|err| about(err.into()))?;
        let assembly = Rc::new(assembly);
        self.read.insert(folder.to_owned(), Rc::clone(&assembly));
        Ok(assembly)
    }
}
