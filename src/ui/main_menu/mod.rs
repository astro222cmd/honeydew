//! Where the SONGS tab finds songs. A [`SongLibrary`] lists a folder, reads a song's bytes and keeps a song the user
//! opened or saved. Its building blocks (make a folder, move, copy, remove) carry the SONGS file actions
//! ([`super::file_ops`]).
//!
//! - Native: [`NativeLibrary`], the `.flm` files and the sub-folders of the songs folder ([`songs_dir`]). It never
//!   follows a link, writes a song whole (a temp file renamed over it) and reads at most
//!   [`MAX_FILE_BYTES`](crate::project_files::MAX_FILE_BYTES).
//! - Web: [`MemoryLibrary`], the songs opened or saved in this session and the folders made, in memory (the browser
//!   has no folder to list). Tests use it as their fake library too.
//!
//! [`RECENTLY_DELETED`] sits beside the root, in the user folder, so nothing saved into the songs folder lands in it.
//! The root's listing adds it as a folder once it exists.
//!
//! **Recently Deleted.** A deleted file is kept 30 days. Once per app start, in the background, [`purge_trash`]
//! (started by the app through [`purge_trash_at_start`]) walks the whole bin, deletes every file last changed more than
//! 30 days ago and removes the empty subfolders. The web's session store has no bin ages, so it has no purge. Deleting
//! a file copies it into the bin at the same path relative to the user folder (the name made unique on a collision),
//! then removes the source, so its age counts from the deletion. Deleting inside the bin, or outside the user folder,
//! is permanent: [`SongLibrary::bin_path`] says where, and [`super::file_ops::delete`] does it. Restore is the mirror
//! ([`SongLibrary::restore_path`], [`super::file_ops::restore`]): an item goes back to its first place, the missing
//! folders made and a taken name numbered.

use std::collections::BTreeMap;
use std::io;
use std::path::{Component, Path, PathBuf};

/// The songs folder's name on disk, and the SONGS tab's root title.
pub const SONGS_FOLDER: &str = "My Songs";

/// The folder deleted files and folders go to.
pub const RECENTLY_DELETED: &str = "Recently Deleted";

/// How many days a deleted file stays in [`RECENTLY_DELETED`].
pub const BIN_DAYS: u64 = 30;

/// The Original Content folder's demo songs (`Songs/Demo Songs`), a read-only folder at the root of SONGS once the user
/// dropped them in, under this name.
pub const DEMO_SONGS: &str = "Demo Songs";
/// Where they are, in the content folder.
#[cfg(not(target_arch = "wasm32"))]
const DEMO_SONGS_PATH: &str = "Songs/Demo Songs";
/// The Original Content folder's song templates, which SONGS `New` lists.
#[cfg(not(target_arch = "wasm32"))]
const TEMPLATES_PATH: &str = "New Song Templates";
#[cfg(not(target_arch = "wasm32"))]
const TEMPLATE_EXT: &str = "songtmpl";
/// The most entries one folder listing holds: a folder is the user's, and may hold anything. The Original Content
/// folder's largest folder holds a few hundred.
pub const MAX_LISTED: usize = 10_000;
/// The most entries one folder listing reads, listed or not: a folder of a million other files is not read whole.
#[cfg(not(target_arch = "wasm32"))]
const MAX_SCANNED: usize = 10 * MAX_LISTED;

/// Characters a song name cannot hold.
pub(crate) const FORBIDDEN: &str = "/\\:*?\"<>|";

/// One row of a folder listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SongEntry {
    /// The file or folder name, as shown.
    pub name: String,
    /// What [`SongLibrary::list`] (for a folder) and [`SongLibrary::read`] (for a song) take.
    pub path: PathBuf,
    pub is_folder: bool,
    /// Larger is more recent: seconds since 1970 on native, the save order on the web. The `Recent` sort uses it.
    pub recency: u64,
}

impl SongEntry {
    /// A project archive, a `.zip` file in any case: what `Unzip` is offered for.
    pub fn is_archive(&self) -> bool {
        !self.is_folder
            && Path::new(&self.name)
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
    }
}

pub trait SongLibrary {
    /// The entries of `folder`, or of the root for `None`, in no particular order. A root that does not exist yet is
    /// empty.
    fn list(&self, folder: Option<&Path>) -> io::Result<Vec<SongEntry>>;
    /// The bytes of the song at `path`.
    fn read(&self, path: &Path) -> io::Result<Vec<u8>>;
    /// Keeps a song the user opened or saved in the root, as `name` (`My Song.flm`), replacing one of the same name.
    /// A name that is not a plain, visible `.flm` file name on every desktop is refused (see [`check_name`]).
    fn store(&mut self, name: &str, bytes: &[u8]) -> io::Result<()>;

    // The file actions' building blocks. Each refuses a link and never replaces anything: a `to` that exists fails
    // with `AlreadyExists`, and so does one inside `from`. The defaults are a library without them (a test fake).

    /// [`Self::store`] into `folder`, a folder of the library (not its root). The default keeps no copies there.
    fn store_in(&mut self, _folder: &Path, _name: &str, _bytes: &[u8]) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    /// What `list(None)` lists. `None`: there is no library.
    fn root(&self) -> Option<&Path> {
        None
    }
    /// [`RECENTLY_DELETED`], which may not exist yet. `None`: there is none.
    fn trash(&self) -> Option<PathBuf> {
        None
    }
    /// The folders listed at the root that are places, not items: never selected, deleted, renamed or moved, as they
    /// hold what the user keeps in them. [`RECENTLY_DELETED`], and in the songs library `Unzipped songs`
    /// ([`crate::project_files::UNZIPPED_FOLDER`]); in the whole user folder, and in the songs library that goes up to
    /// it ([`Self::user_folder`]), also every fixed folder ([`SONGS_FOLDER`], the user folders, the Original Content
    /// folder). The default has the bin alone.
    fn places(&self) -> Vec<PathBuf> {
        self.trash().into_iter().collect()
    }
    /// The folder SONGS goes up to from its root (#73): the user folder, which holds the root (`My Songs`) and the
    /// other `My …` folders. It lists its folders only (its files are the app's), and every folder below it but the
    /// root lists every file. `None`: SONGS stops at its root.
    fn user_folder(&self) -> Option<PathBuf> {
        None
    }
    /// Where deleting `path` puts it in [`Self::trash`]: its place relative to the user folder, the folder that holds
    /// the root and the bin. `None`: deleting it is for good, because it is in the bin or outside the user folder.
    fn bin_path(&self, _path: &Path) -> Option<PathBuf> {
        None
    }
    /// Where restoring `path`, which is in [`Self::trash`], puts it back: the inverse of [`Self::bin_path`], so
    /// below the user folder what `path` is below the bin (the `My Songs/` wrapper then leads to the root). A song or
    /// archive right in the bin (an earlier, flat bin's) goes into the root. `None`: it is not in the bin, or is the
    /// bin itself.
    fn restore_path(&self, _path: &Path) -> Option<PathBuf> {
        None
    }
    /// Where `path` really is: every link on the way to it, and `path` itself if it is one, resolved. Fails when that
    /// cannot be told (it is not there). The default is `path` as written (the web has no links).
    fn canonical(&self, path: &Path) -> io::Result<PathBuf> {
        Ok(path.to_owned())
    }
    /// `path` is a link.
    fn is_link(&self, _path: &Path) -> bool {
        false
    }
    /// `path` is a folder of the root named as a row the root lists from beside it ([`row_owns`]): the row owns the
    /// name there, so that [`Self::exists`] counts it as taken. The default has none.
    fn shadowed(&self, _path: &Path) -> bool {
        false
    }
    /// What `folder` holds, files of every type: what [`Self::list`] leaves out goes back with a restored place too.
    fn list_all(&self, folder: &Path) -> io::Result<Vec<SongEntry>> {
        self.list(Some(folder))
    }
    /// Every entry of `folder`, hidden ones and links too, which [`Self::list_all`] leaves out: what `Restore` moves
    /// when it merges the bin's copy of a place into the place, so that nothing is left in the bin. The default is
    /// [`Self::list_all`].
    fn list_raw(&self, folder: &Path) -> io::Result<Vec<SongEntry>> {
        self.list_all(folder)
    }
    /// Moves the link `from` itself, never followed, to `to`, which must be free: a link [`Self::list_raw`] listed.
    fn move_link(&mut self, _from: &Path, _to: &Path) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    /// The folder `path` holds nothing at all: no entry, of any type, listed or not (a preset in the songs' bin).
    fn is_empty_folder(&self, path: &Path) -> bool {
        self.list(Some(path)).is_ok_and(|l| l.is_empty())
    }
    /// Something is at `path`, a link included.
    fn exists(&self, _path: &Path) -> bool {
        false
    }
    /// Makes the folder `path` (and its parents).
    fn make_folder(&mut self, _path: &Path) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    /// Moves (renames) the file or folder `from` to `to`.
    fn move_to(&mut self, _from: &Path, _to: &Path) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    /// Copies the file or the whole folder `from` to `to`.
    fn copy_to(&mut self, _from: &Path, _to: &Path) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    /// Removes the file or the whole folder at `path`, for good.
    fn remove(&mut self, _path: &Path) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    /// Writes the new file `path`, in a folder that is there, with `bytes` (`Convert to FLAC`).
    fn write_new(&mut self, _path: &Path, _bytes: &[u8]) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    /// `path` is read-only: imported content, which the ≡ actions never change. The default has none.
    fn read_only(&self, _path: &Path) -> bool {
        false
    }
    /// The song templates SONGS `New` offers, each named by its stem, in byte order. The default has none.
    fn templates(&self) -> Vec<SongEntry> {
        Vec::new()
    }
}

/// `from` is there and `to` is free and not inside it.
fn check_move(lib: &dyn SongLibrary, from: &Path, to: &Path) -> io::Result<()> {
    if !lib.exists(from) {
        return Err(io::ErrorKind::NotFound.into());
    }
    if lib.exists(to) {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "already exists",
        ));
    }
    if to.starts_with(from) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a folder cannot go into itself",
        ));
    }
    Ok(())
}

/// `path` is a folder of `root` named as one of `rows`, the folders the root lists from beside it (the bin, `Unzipped
/// songs`, `Demo Songs`), and is not that row. The root lists each such row once: the row owns its name there. A
/// library's `exists` counts the name as taken, so that no action makes such a folder (`Create folder` and `Rename`
/// find it taken, `Paste` numbers it, `Restore` puts nothing into one), and one made before is renamed at the start
/// ([`super::file_ops::rename_shadowed_folders`]); one that could not be is listed, never hidden. `rows` is asked for
/// only for a path right in the root.
fn row_owns(root: Option<&Path>, path: &Path, rows: impl FnOnce() -> Vec<PathBuf>) -> bool {
    path.parent() == root
        && rows()
            .iter()
            .any(|p| p != path && p.file_name() == path.file_name())
}

/// Device names Windows reserves, whatever the extension (`CON.flm` is the console).
const RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// `name` is a plain `.flm` file name, valid on every desktop (see [`check_folder_name`]).
pub(crate) fn check_name(name: &str) -> io::Result<()> {
    let flm = Path::new(name)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("flm"));
    check_folder_name(name)?;
    if !flm {
        return Err(not_a_name(name));
    }
    Ok(())
}

/// `name` is a plain folder (or file) name, valid on every desktop: not empty or hidden (a leading `.`), none of
/// `/\:*?"<>|` or control characters, and no reserved Windows device name before its first `.`.
pub(crate) fn check_folder_name(name: &str) -> io::Result<()> {
    let base = name.split('.').next().unwrap_or_default().trim_end();
    if name.is_empty()
        || name.starts_with('.')
        || name.contains(|c: char| FORBIDDEN.contains(c) || c.is_control())
        || RESERVED.iter().any(|r| base.eq_ignore_ascii_case(r))
    {
        return Err(not_a_name(name));
    }
    Ok(())
}

fn not_a_name(name: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("not a file name: {name:?}"),
    )
}

/// The web's library: the songs opened or saved in this session and the folders made, in memory. Paths are relative
/// to the root, the empty path, so a song at the root is its name. [`RECENTLY_DELETED`] is `/Recently Deleted`,
/// outside the root.
#[derive(Debug, Default)]
pub struct MemoryLibrary {
    /// Every file (its bytes) and folder (`None`) by path, with when it was stored, copied or made: its `recency`.
    entries: BTreeMap<PathBuf, (Option<Vec<u8>>, u64)>,
    /// Counts the stores, copies and folders made.
    clock: u64,
}

impl MemoryLibrary {
    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    /// `path` and everything in it, with where each goes when `path` goes to `to`.
    fn tree(&self, path: &Path, to: &Path) -> Vec<(PathBuf, PathBuf)> {
        self.entries
            .keys()
            .filter_map(|p| {
                let rest = p.strip_prefix(path).ok()?;
                let moved = match rest.as_os_str().is_empty() {
                    true => to.to_owned(),
                    false => to.join(rest),
                };
                Some((p.clone(), moved))
            })
            .collect()
    }

    /// Keeps the song `bytes` at `path`, replacing a song there but not a folder. Unlike [`SongLibrary::store`], any
    /// file name (the web's session copies of presets and samples).
    /// A file named `name` (any case) anywhere in it.
    pub(crate) fn find_name(&self, name: &str) -> Option<PathBuf> {
        let named = |p: &&PathBuf| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name))
        };
        (self.entries.iter())
            .filter(|(_, (bytes, _))| bytes.is_some())
            .map(|(path, _)| path)
            .find(named)
            .cloned()
    }

    pub(crate) fn put(&mut self, path: PathBuf, bytes: &[u8]) -> io::Result<()> {
        if matches!(self.entries.get(&path), Some((None, _))) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        let recency = self.tick();
        self.entries.insert(path, (Some(bytes.to_vec()), recency));
        Ok(())
    }

    fn entry(path: &Path, (bytes, recency): &(Option<Vec<u8>>, u64)) -> SongEntry {
        SongEntry {
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            path: path.to_owned(),
            is_folder: bytes.is_none(),
            recency: *recency,
        }
    }
}

impl SongLibrary for MemoryLibrary {
    fn list(&self, folder: Option<&Path>) -> io::Result<Vec<SongEntry>> {
        let dir = folder.unwrap_or(Path::new(""));
        let mut list: Vec<_> = self
            .entries
            .iter()
            .filter(|(path, _)| path.parent() == Some(dir))
            .map(|(path, e)| Self::entry(path, e))
            .collect();
        // The folders a file kept deeper down implies (the web's copies are kept by path, `My Presets/MiniSynth/A.flmpst`,
        // with no folder made): the whole user folder lists them.
        for path in self.entries.keys() {
            let mut rest = path
                .strip_prefix(dir)
                .into_iter()
                .flat_map(Path::components);
            if let (Some(Component::Normal(name)), Some(_)) = (rest.next(), rest.next()) {
                let folder = dir.join(name);
                if !list.iter().any(|e| e.path == folder) {
                    list.push(SongEntry {
                        name: name.to_string_lossy().into_owned(),
                        path: folder,
                        is_folder: true,
                        recency: 0,
                    });
                }
            }
        }
        if folder.is_none()
            && let Some(trash) = self.trash()
            && let Some(e) = self.entries.get(&trash)
        {
            list.push(Self::entry(&trash, e));
        }
        Ok(list)
    }

    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        match self.entries.get(path) {
            Some((Some(bytes), _)) => Ok(bytes.clone()),
            _ => Err(io::ErrorKind::NotFound.into()),
        }
    }

    fn store(&mut self, name: &str, bytes: &[u8]) -> io::Result<()> {
        check_name(name)?;
        self.put(PathBuf::from(name), bytes)
    }

    fn store_in(&mut self, folder: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
        check_name(name)?;
        if !matches!(self.entries.get(folder), Some((None, _))) {
            return Err(io::ErrorKind::NotFound.into());
        }
        self.put(folder.join(name), bytes)
    }

    fn root(&self) -> Option<&Path> {
        Some(Path::new(""))
    }

    fn trash(&self) -> Option<PathBuf> {
        Some(Path::new("/").join(RECENTLY_DELETED))
    }

    /// The session's songs are the whole user folder: a path is relative to it, and the bin is the one absolute path.
    fn bin_path(&self, path: &Path) -> Option<PathBuf> {
        let trash = self.trash()?;
        path.is_relative().then(|| trash.join(path))
    }

    fn restore_path(&self, path: &Path) -> Option<PathBuf> {
        let rel = path.strip_prefix(self.trash()?).ok()?;
        (!rel.as_os_str().is_empty()).then(|| rel.to_owned())
    }

    /// A file or folder kept, or a folder a deeper file implies (as [`Self::list`] lists it), or a name the root's bin
    /// owns there ([`SongLibrary::shadowed`]).
    fn exists(&self, path: &Path) -> bool {
        self.entries.contains_key(path)
            || (!path.as_os_str().is_empty() && self.entries.keys().any(|p| p.starts_with(path)))
            || self.shadowed(path)
    }

    /// The root's bin owns its name there ([`row_owns`]).
    fn shadowed(&self, path: &Path) -> bool {
        row_owns(self.root(), path, || self.places())
    }

    fn make_folder(&mut self, path: &Path) -> io::Result<()> {
        if self.exists(path) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        let recency = self.tick();
        self.entries.insert(path.to_owned(), (None, recency));
        Ok(())
    }

    fn move_to(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        check_move(self, from, to)?;
        for (old, new) in self.tree(from, to) {
            let entry = self.entries.remove(&old).expect("listed");
            self.entries.insert(new, entry);
        }
        Ok(())
    }

    fn copy_to(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        check_move(self, from, to)?;
        for (old, new) in self.tree(from, to) {
            let bytes = self.entries[&old].0.clone();
            let recency = self.tick();
            self.entries.insert(new, (bytes, recency));
        }
        Ok(())
    }

    fn remove(&mut self, path: &Path) -> io::Result<()> {
        if !self.exists(path) {
            return Err(io::ErrorKind::NotFound.into());
        }
        
