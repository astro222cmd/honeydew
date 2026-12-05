//! Opening and saving projects.
//!
//! `Ctrl+O` opens and `Ctrl+S` saves (`Cmd` on macOS). Save is a quick save into the song's folder inside the songs
//! folder, named after the song title; an untitled song (new, or opened from a `.songtmpl`) shows the Save
//! dialog first, then asks where to put the file. The title is always the file name without extension.
//! Every failure ends in the inverted message popup with an `OK` item, never in a panic, and leaves the song as it
//! was.
//!
//! The Save dialog and the messages are overlays (`Overlay::SaveDialog`, `Overlay::Message`): this module asks
//! for them through [`ProjectFiles::take_overlay`], and the app opens them.
//!
//! Replacing a song that has unsaved changes (New, a SONGS row, Import, `Ctrl+O`) asks first, `Save` / `Discard
//! changes` / `Cancel`; its `Save` is a quick save that never asks.
//!
//! The main menu's SONGS tab lists the [`SongLibrary`] kept here and opens its songs through
//! [`ProjectFiles::replace`]. On the desktop the library is the songs folder, where saves start; on the web it
//! is in memory and keeps a copy of every song opened or saved.
//!
//! The `.flm` codec is [`Codec`], a pair of fn pointers: the [`crate::flm`] reader and writer (tests swap in their
//! own). A save writes the song stamped as [`Song::stamp_save`] says, and the song takes the stamp once it is written.
//! Files come from a [`FileProvider`]: native dialogs on desktop, a file input and a download on the web, an
//! in-memory one in tests.
//!
//! The Save dialog's other formats (ZIP, MIDI, the audio renders) and `Quick Render` are [`export`]'s.

use std::borrow::Cow;
use std::io::Read;
use std::path::{Path, PathBuf};

use eframe::egui::{Context, Key, KeyboardShortcut, Modifiers};

use crate::keymap;
use crate::panels::cstm::tuner_inputs_off;
use crate::song::{MetaState, Song};
use crate::ui::main_menu::library::{FORBIDDEN, check_folder_name, check_name};
use crate::ui::main_menu::{MemoryLibrary, SongLibrary};
use crate::ui::views::{Answer, Overlay};
use crate::zip::Entry;[cite: 6]

#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use native::share;
mod presets;
pub use presets::{
    CHORD_SETS_FOLDER, CHORDS_EXT, DRUMSET_EXT, DRUMSETS_FOLDER, FLGSYNTH_EXT, FLMS_EXT,
    PRESET_EXT, PRESETS_FOLDER, PresetKind, PresetSource, RACK_EXT, RACKS_FOLDER, preset_exts,
    preset_folder,
};
#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(target_arch = "wasm32")]
pub(crate) use web::download;
mod soundfonts;
mod themes;
pub use soundfonts::{SF2_EXT, SFZ_EXT, SOUNDFONT_EXTS, SOUNDFONTS_FOLDER};
pub(crate) use soundfonts::{in_library, in_user_folder, is_sfz, is_soundfont};
mod samples;
pub use samples::{RECORDINGS_FOLDER, SAMPLE_EXTS, SAMPLES_FOLDER};
pub(crate) mod content;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use content::real_folder;
pub use content::{
    BUILT_IN, CONTENT_FOLDER, DRUM_SAMPLES, DRUM_TEMPLATES, RACK_PRESETS, README_FILE, SOUNDFONTS,
    TOP_FOLDERS, built_in,
};
pub(crate) use content::{in_content_folder, resolve_in};
mod picks;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod verify;
pub use picks::{DWP_EXT, SPECTRA_EXT, WAVESHAPES_FOLDER, fits, is_audio, load_pick, read_spectra};
pub(crate) mod fst;
pub use fst::{FST_EXT, FstImport, import_fst};
mod flp;
pub use flp::{LOCATE, LOCATE_TAG};
mod archive;
pub mod export;
pub use archive::{
    ARCHIVE_FAILED, DECOMPRESS_FAILED, IMPORT_FAILED, IMPORT_TAG, NOTHING_KNOWN, UNZIPPED_FOLDER,
};
#[cfg(not(target_arch = "wasm32"))]
pub use samples::make_user_folders;
pub use samples::{INSTRUMENTS_FOLDER, MIDI_FOLDER, MY_FOLDERS, TRACKS_FOLDER};
#[cfg(not(target_arch = "wasm32"))]
mod import;
#[cfg(not(target_arch = "wasm32"))]
pub use import::{
    Counts, IMPORT, NOT_NOW, NOTICE_TAG, import_into, import_notice, import_target_allowed,
};
#[cfg(not(target_arch = "wasm32"))]
mod obb;[cite: 6]

/// The format version this app reads and writes. A file saved by a newer version asks before loading.
pub use crate::song::FORMAT_VERSION;
/// The per-file limit: larger files fail with [`READ_FAILED`]. The web's is
/// 128 MiB: the file's `ArrayBuffer`, its copy and the reader's budget (64 MiB + 2× the file) must fit wasm32's memory,
/// or the tab aborts instead of showing the error. 32-bit ARM Android's is 256 MiB: read whole beside the 1 GiB sample
/// cache, a file must fit what is left of a 32-bit address space.
pub const MAX_FILE_BYTES: u64 = if cfg!(target_arch = "wasm32") {
    128 << 20
} else if cfg!(target_pointer_width = "32") {
    256 << 20
} else {
    512 << 20
};
/// The largest file an import takes unread (issue #91: 2.5 GiB): past [`MAX_FILE_BYTES`], a file a user folder takes
/// is copied there from disk, never read whole ([`FileEvent::Picked`]).
pub const MAX_IMPORT_BYTES: u64 = 2560 << 20;
/// Longer HEAD version strings are ignored, and versions compare at most this many dotted parts.
const MAX_VERSION_LEN: usize = 64;
const MAX_VERSION_PARTS: usize = 8;[cite: 6]

/// The message popup's titles.
pub const OPEN_FAILED: &str = "Failed to open project file";
pub const READ_FAILED: &str = "Failed to read project file";
pub const LOAD_FAILED: &str = "Failed to load project file";
pub const SAVE_FAILED: &str = "Failed to save project";
pub const UNKNOWN_TYPE: &str = "Unknown project file type";
/// The message a load with notices shows; the notices follow as its details.
pub const CORRUPTED: [&str; 2] = [
    "Project file has corrupted data.",
    "The project was loaded successfully, but some elements may be missing.",
];
/// At most this many load notices show; the rest are counted in one more line.
const MAX_NOTICES: usize = 8;
/// At most this many lines of an import's summary ([`STAND_INS`]) show; the rest are counted in one more line.
const MAX_STAND_INS: usize = 6;
/// The message of an import (MIDI, FLP) that loaded our sounds for what the file asked for; a line per channel follows.
pub const STAND_INS: &str = "Some instruments were replaced with the closest built-in sounds:";
/// FLM2 projects are detected and reported, not converted.
const FLM2_MAGIC: &[u8] = b"\x99ELM\r\n\x1A\n";
const FLM2_UNSUPPORTED: &str = "Unsupported old project format";

/// Open: the desktop convention.
const OPEN_KEY: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);

/// An untitled song's name, made unique as `New Song (n)`.
const NEW_SONG: &str = "New Song";

/// The tags of this module's messages: a notice or error with `OK`, the newer-version question, and the
/// unsaved-changes question before a song is replaced.
pub const MESSAGE_TAG: &str = "project_files";
pub const NEWER_TAG: &str = "project_files_newer";
pub const DISCARD_TAG: &str = "project_files_discard";
/// The unsaved-changes question, and its choices.
pub const UNSAVED: &str = "You have unsaved changes. Please choose an option before proceeding.";
pub const SAVE: &str = "Save";
pub const DISCARD: &str = "Discard changes";
pub const CANCEL: &str = "Cancel";
/// The unsaved-changes question's `Save` failed, and the flash once it is done.
pub const SAVE_FILE_FAILED: &str = "Failed to save file";
pub const SAVED: &str = "Saved!";
/// A preset's typed name is taken: the question, its tag and its choices.
pub const OVERWRITE: &str = "The file already exists";
pub const OVERWRITE_TAG: &str = "project_files_overwrite";
pub const REPLACE_FILES: &str = "Replace files";
pub const KEEP_BOTH: &str = "Keep both";[cite: 6]

/// What replaces the song ([`ProjectFiles::replace`]).
#[derive(Clone, Debug, PartialEq)]
pub enum Replace {
    /// A new, empty song.
    New,
    /// A new, empty song with the Song options dialog's choices.
    NewWith(crate::ui::song_options::SongOptions),
    /// The library's song at this path (a SONGS row).
    Open(PathBuf),
    /// A new untitled `New Song (n)` from the song template at this path: one in [`crate::content::factory`]
    /// (SONGS `New`'s menu), else one of the library's.
    Template(PathBuf),
    /// A file the user picks (SONGS `Import`, `Ctrl+O`).
    Pick,
    /// A project file dropped on the window, with its bytes.
    Dropped(PathBuf, Vec<u8>),
}

/// What a file dialog was asked for ([`ProjectFiles`] remembers it until the file arrives).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// A song, template, archive or MIDI file to open (`Ctrl+O`, SONGS `Import`), or a file a user folder takes
    /// (a sample, a SoundFont, a preset), which is imported there.
    Song,
    /// An audio file for a picker's user folder (its `Import`, [`ProjectFiles::import_audio`]).
    Sample,
    /// A MIDI file for `My MIDI` (the MIDI picker's `Import`, [`ProjectFiles::import_midi`]).
    Midi,
    /// The theme creator's `Import`: a theme JSON file ([`ProjectFiles::pick_theme`]).
    Theme,
    /// An audio file or a DW program for the DW Sampler picker's `Import` ([`ProjectFiles::import_program`]).
    Program,
}

impl Pick {
    /// The extensions (no dot, any case) the dialog offers and the provider reads: every [`FileKind`] and every type
    /// a user folder takes ([`samples::import_folder`]) for a song, the sample ones for a sample, the MIDI ones for
    /// a MIDI file.
    pub const fn accept(self) -> &'static [&'static str] {
        match self {
            Pick::Song => &[
                "flm",
                "songtmpl",
                "zip",
                "mid",
                "midi",
                "flp",
                "wav",
                "flac",
                "mp3",
                "ogg",
                SF2_EXT,
                SFZ_EXT,
                PRESET_EXT,
                FLMS_EXT,
                FLGSYNTH_EXT,
                RACK_EXT,
                DRUMSET_EXT,
                DWP_EXT,
            ],
            Pick::Sample => &SAMPLE_EXTS,
            Pick::Midi => FileKind::Midi.extensions(),
            Pick::Theme => &["json"],
            Pick::Program => &["wav", "flac", "mp3", "ogg", DWP_EXT, SFZ_EXT],
        }
    }
}

/// A MIDI file picked for `Import MIDI Tracks` ([`ProjectFiles::take_midi_tracks`]), read and scanned.
#[derive(Clone, Debug, PartialEq)]
pub struct MidiTracks {
    /// The id of the channel whose track menu asked.
    pub channel: i32,
    pub bytes: Vec<u8>,
    pub scan: crate::smf::import::Scan,
}

/// What a project file is, by its extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    /// A song, `.flm`.
    Song,
    /// A song template, `.songtmpl`.
    Template,
    /// A project archive, `.zip`.
    Archive,
    /// A Standard MIDI file, `.mid` or `.midi`.
    Midi,
    /// An FL Studio project, `.flp`.
    Flp,
}

impl FileKind {
    /// The extensions of this kind, without the dot, in lower case.
    pub const fn extensions(self) -> &'static [&'static str] {
        match self {
            FileKind::Song => &["flm"],
            FileKind::Template => &["songtmpl"],
            FileKind::Archive => &["zip"],
            FileKind::Midi => &["mid", "midi"],
            FileKind::Flp => &["flp"],
        }
    }
}

/// A song read from a file, and the notices to show once it is open.
pub type Loaded = (Song, Vec<String>);

/// The `.flm` reader and writer. `read` returns the song and the notices to show after loading it ("Missing rack
/// for Channel #N skipped"), the details of [`CORRUPTED`]. `write` gets the song already stamped. The default
/// is [`crate::flm`].
#[derive(Clone, Copy)]
pub struct Codec {
    pub read: fn(&[u8]) -> Result<Loaded, String>,
    pub write: fn(&Song) -> Result<Vec<u8>, String>,
}

impl Default for Codec {
    fn default() -> Self {
        Self {
            read: |b| crate::flm::read_with_notices(b).map_err(|e| e.to_string()),
            write: |s| crate::flm::write(s).map_err(|e| e.to_string()),
        }
    }
}

/// A finished [`FileProvider`] request. A cancelled dialog finishes with no event.
#[derive(Clone, Debug, PartialEq)]
pub enum FileEvent {
    /// The user picked this file (on the web only its name) with these contents.
    Opened(PathBuf, Vec<u8>),
    /// The user picked this file, too large to read whole ([`MAX_FILE_BYTES`], up to [`MAX_IMPORT_BYTES`]) and of a
    /// type a user folder takes: unread, at this path, for the import to copy ([`FileProvider::copy`]; a phone's
    /// picker copy, the provider's own, moves). Or an archive that large, which streams from there (#128).
    Picked(PathBuf),
    /// Written to this path (on the web: downloaded under this name, a bare name that is taken to be in the folder
    /// the save asked for).
    Saved(PathBuf),
    /// The user cancelled the save dialog of a save asked for at this path ([`FileProvider::save`] with `ask`): nothing
    /// was written. Only the theme creator's export waits for it ([`ProjectFiles::export_theme`]).
    SaveCancelled(PathBuf),
    /// A request failed: the popup's title ([`OPEN_FAILED`], [`READ_FAILED`] or [`SAVE_FAILED`]) and what went
    /// wrong where.
    Failed(&'static str, String),
    /// `Locate samples…` found these files (name, bytes) in the folder the user picked.
    Located(Vec<(String, Vec<u8>)>),
    /// `Import folder` picked a folder: each file in it or below, as its path from the folder's parent
    /// (`Drums/Kit/Kick.wav`) and where the provider reads it (a path on the desktop, a document URI on Android).
    Folder(Vec<(String, String)>),
    /// A folder import's copy ([`FileProvider::copy`]) ended: `None` once every file is in, else why it stopped.
    Copied(Option<String>),
}

/// Where project files come from and go to. Requests may finish later (the web reads files asynchronously, and the
/// native open picker runs off the UI thread), so their outcome arrives through [`FileProvider::poll`]. A provider
/// checks a file's extension against what was asked for ([`Pick::accept`]) before it reads it, and reads at most
/// [`MAX_FILE_BYTES`].
pub trait FileProvider {
    /// Asks the user for a file to open, one whose extension is in `accept` (no dot, any case). Any other file
    /// finishes with [`UNKNOWN_TYPE`], unread.
    fn open(&mut self, accept: &'static [&'static str]);
    /// Writes `bytes` to `path`, making its folder if there is none. With `ask`, `path` is only a suggestion (a file
    /// name, maybe in a folder) and the user picks where; the dialog filters by the extension of `path`, and the
    /// file keeps it.
    fn save(&mut self, path: &Path, ask: bool, bytes: Vec<u8>);
    /// The next finished request.
    fn poll(&mut self) -> Option<FileEvent>;
    /// Hands over the context, to repaint when a request finishes between frames. Called every frame.
    fn attach(&mut self, _ctx: &Context) {}
    /// Whether an open-file picker is already waiting for the user's answer.
    fn opening(&self) -> bool {
        false
    }
    /// Whether `path` names an existing file or folder. Always false where that cannot be known (the web).
    fn exists(&self, path: &Path) -> bool;
    /// Whether a save keeps its folder. False where a save is a download (the web), which keeps only the file name.
    fn folders(&self) -> bool {
        true
    }
    /// `Locate samples…`: asks for a folder and finishes with [`FileEvent::Located`], the files in it or below named one
    /// of `names` (any case). A provider without folders does nothing.
    fn locate(&mut self, _names: Vec<String>) {}
    /// `Import folder`: asks for a folder and finishes with [`FileEvent::Folder`]. A provider without folders does
    /// nothing.
    fn open_folder(&mut self) {}
    /// Copies a folder import's files, each from where [`FileEvent::Folder`] said to the user file it becomes, off the
    /// UI thread, and finishes with [`FileEvent::Copied`].
    fn copy(&mut self, _files: Vec<(String, PathBuf)>) {}
    /// Send: `files`, just written, of the media type `mime`, to the system's share sheet (the desktop shows the first
    /// in the file manager). Nothing where a save is a download (the web). An error says why it could not.
    fn share(&mut self, _files: &[PathBuf], _mime: &str) -> Result<(), String> {
        Ok(())
    }
}

/// Open / save state: the song's file, the Save dialog and the message popup.
pub struct ProjectFiles {
    pub codec: Codec,
    provider: Box<dyn FileProvider>,
    /// The songs SONGS lists.
    pub library: Box<dyn SongLibrary>,
    /// Our own factory library: song templates under [`crate::content::ROOT`] are read from it, and the preset pickers
    /// list it. Tests set a fake.
    pub factory: &'static crate::content::Factory,
    /// Keep a copy of every song opened or saved in `library` (the web's, in memory).
    copies: bool,
    /// The save under way: the path it asked for, its bytes for the library's copy (where it keeps copies), the
    /// song as written (stamped), whose stamp the song takes once it is done, and whether it is a `Send`.
    saving: Option<(PathBuf, Option<Vec<u8>>, Song, bool)>,
    /// Counts the saves and copies: SONGS reads its folder again when it changes.
    library_changes: u64,
    /// The song's file. `None`: untitled, and `Ctrl+S` asks.
    path: Option<PathBuf>,
    /// The folder of the last song file opened or saved inside the songs folder. New names are made unique in it,
    /// and the Save dialog starts there.
    dir: Option<PathBuf>,
    /// The Save dialog to open, with the file name it proposes, until [`Self::take_overlay`] hands it over.
    dialog: Option<String>,
    /// A message to show, until [`Self::take_overlay`] hands it over.
    message: Option<Vec<String>>,
    /// A project saved by a newer version, waiting for `Yes` / `Cancel` in the [`NEWER_TAG`] message.
    pending: Option<(PathBuf, Vec<u8>)>,
    /// What replaces the song once the [`DISCARD_TAG`] message is answered `Discard changes` or `Save`.
    discarding: Option<Replace>,
    /// The song-changed flag: set by [`Self::song_changed`],
    /// cleared by [`Self::saved`].
    changed: bool,
    /// What replaces the song once the unsaved-changes question's `Save` is written.
    after_save: Option<Replace>,
    /// The folder open in the SONGS tab (`None`: its root). The app keeps it current.
    pub songs_folder: Option<PathBuf>,
    /// SETTINGS asked for `Restore demo songs`: the app runs it behind its loading screen and clears this
    /// (`app/demo_restore.rs`).
    pub restore_demos: bool,
    /// The songs folder (`My Songs`). On the web, and in tests, the empty path: files have no folder there.
    /// `None`: there is none (the desktop without a home folder).
    root: Option<PathBuf>,
    /// A flash to show (it may have several lines), until [`Self::take_flash`] hands it over.
    flash: Option<String>,
    /// What the open dialog was asked for, until its file arrives.
    pick: Option<Pick>,
    /// The user folder, which holds `My Presets` and `My Racks`: the songs folder's on the
    /// desktop, the empty path on the web and in tests. `None`: there is none.
    user: Option<PathBuf>,
    /// What the preset dialog saves ([`Self::ask_preset`]), and the id of the channel it comes from.
    preset: Option<(PresetSource, i32)>,
    /// The preset dialog to open, with the file name it proposes, until [`Self::take_overlay`] hands it over.
    preset_dialog: Option<String>,
    /// The preset's typed name that is taken, while the [`OVERWRITE_TAG`] question waits.
    overwrite: Option<String>,
    /// The preset save under way: its path, and its bytes for the copy kept where `copies`.
    preset_saving: Option<(PathBuf, Option<Vec<u8>>)>,
    /// The module a module preset save under way names once written: its channel's id and its instance id.
    preset_card: Option<(i32, i32)>,
    /// A module took the name of the preset saved from it ([`Self::take_preset_named`]).
    preset_named: bool,
    /// The user files kept this session where `copies` (the web): the presets saved, at their paths below the user
    /// folder (the empty path), what [`Self::user_files`] lists there and the preset pickers' file actions change.
    user_copies: MemoryLibrary,
    /// The export waiting for the [`OVERWRITE_TAG`] question.
    export_asked: Option<export::Asked>,
    /// The export that went ahead, until [`Self::take_export`] hands it over.
    exported: Option<export::Export>,
    /// The export file being written.
    export_saving: Option<export::Export>,
    /// The original content files the ZIP export under way left out, for its flash.
    export_left_out: usize,
    /// A split export's stem files being written.
    stem_writes: export::StemWrites,
    /// An archive's files, while `Import %d files?` waits for its answer ([`IMPORT_TAG`]).
    importing: Option<Vec<Entry>>,
    /// Issue #128: the archive the last [`Self::unzip_file`] listed from disk, too large to read whole.
    #[cfg(not(target_arch = "wasm32"))]
    streamed: Option<archive::OnDisk>,
    /// The picked folder those files are from, if they are ([`Self::pick_folder`]).
    folder: Option<archive::FolderImport>,
    /// A folder import's summary while its copy runs.
    copying: Option<Vec<String>>,
    /// Where the audio file an `Import` asked for goes ([`Self::import_audio`]).
    import_dir: Option<PathBuf>,
    /// The archive import running on a worker ([`Self::import_archives`]).
    #[cfg(not(target_arch = "wasm32"))]
    import: Option<std::sync::mpsc::Receiver<import::Imported>>,
    /// The archives whose import failed this session: tried again at the next start, or once replaced.
    #[cfg(not(target_arch = "wasm32"))]
    import_failed: std::collections::HashSet<import::Failed>,
    /// The first-import notice this session.
    #[cfg(not(target_arch = "wasm32"))]
    import_notice: Option<import::Notice>,
    /// The notice's `Import` was chosen, now or before: archives import without asking. The app keeps it in its
    /// settings (`importNoticeAccepted`) and hands it over each frame.
    pub import_accepted: bool,
    /// A MIDI export runs each channel's notes through its note effects at this engine sample rate (`Apply note
    /// effects`, [`crate::smf::smf_with`]); `None`: the raw notes. The Save dialog sets it before each export.
    pub midi_note_effects: Option<f32>,
    /// The Save dialog's `Send` (#72): the next [`Self::dialog_save`] or [`Self::export`] takes it, and shares what it
    /// writes once written ([`FileProvider::share`]). The Save dialog sets it before each; [`Self::update`] drops one
    /// not taken (a dialog that closed without writing).
    pub send: bool,
    /// The MIDI file `Import MIDI Tracks`' picker picked, until [`Self::take_midi_tracks`] hands it over.
    midi_tracks: Option<MidiTracks>,
    /// The last [`RECENT_STATE`] write, on its worker: the next waits for it, so the last load's lands last.
    #[cfg(not(target_arch = "wasm32"))]
    autosave: Option<std::thread::JoinHandle<()>>,
    /// The song changed since the last frame ([`Self::keep_recent`]).
    recent_touched: bool,
    /// When the recent state takes the changes not written yet, if any ([`Self::keep_recent`]).
    recent_due: Option<f64>,
    /// The samples the last FLP open could not find, for `Locate samples…`.
    missing: Vec<flp::Missing>,
    /// The FLP summary with `Locate samples…` waits for its answer ([`LOCATE_TAG`]).
    locate_asked: bool,
    /// The render (its file, or its stems' folder) whose message waits for `Open My Tracks` / `OK`
    /// ([`export::RENDERED_TAG`]), then for the app once it was `Open My Tracks` ([`Self::take_open_tracks`]).
    rendered: Option<PathBuf>,
    open_tracks: Option<PathBuf>,
    /// Samples were located into the song ([`Self::take_relinked`]).
    relinked: bool,
    /// What the FLP export under way could not write, shown once it is saved.
    export_notices: Vec<String>,
    /// A file dropped on the window, until no dialog or message is open.
    drop_waiting: Option<eframe::egui::DroppedFile>,
    /// The theme file the theme creator's `Import` picked, until [`Self::take_theme_pick`] hands it over.
    theme_pick: Option<(PathBuf, Vec<u8>)>,
    /// The theme creator's `Export` is being written ([`Self::export_theme`]).
    theme_export: bool,
}

/// With the platform's provider and library. On the desktop the library is the songs folder, and saving starts
/// there.
impl Default for ProjectFiles {
    fn default() -> Self {
        #[cfg_attr(target_arch = "wasm32", allow(unused_mut))]
        let mut files = Self::with_provider(platform_provider());
        #[cfg(not(target_arch = "wasm32"))]
        {
            let library = crate::ui::main_menu::NativeLibrary::new();
            files.dir = library.root().map(Path::to_owned);
            files.root.clone_from(&files.dir);
            files.user = files
                .root
                .as_deref()
                .and_then(Path::parent)
                .map(Path::to_owned);
            files.library = Box::new(library);
            files.copies = false;
            #[cfg(not(test))]
            {
                if let Some(Err(err)) = files.user.as_deref().map(make_user_folders) {
                    eprintln!("user folders: {err}");
                }
                if let Some(Err(err)) = files.make_content_folder() {
                    eprintln!("{}: {err}", content::CONTENT_FOLDER);
                }
                files.install_original_waveshapes();
                files.install_original_keymap();
                files.import_archives();
            }
        }
        files
    }
}

impl ProjectFiles {
    /// With `provider`, and an in-memory library that keeps a copy of every song opened or saved (as on the web).
    pub fn with_provider(provider: Box<dyn FileProvider>) -> Self {
        let mut files = Self {
            codec: Codec::default(),
            provider,
            library: Box::<MemoryLibrary>::default(),
            factory: crate::content::factory(),
            copies: true,
            saving: None,
            library_changes: 0,
            path: None,
            dir: None,
            dialog: None,
            message: None,
            pending: None,
            discarding: None,
            changed: false,
            after_save: None,
            songs_folder: None,
            restore_demos: false,
            root: Some(PathBuf::new()),
            flash: None,
            pick: None,
            user: Some(PathBuf::new()),
            preset: None,
            preset_dialog: None,
            overwrite: None,
            preset_saving: None,
            preset_card: None,
            preset_named: false,
            user_copies: MemoryLibrary::default(),
            export_asked: None,
            exported: None,
            export_saving: None,
            export_left_out: 0,
            stem_writes: export::StemWrites::default(),
            importing: None,
            #[cfg(not(target_arch = "wasm32"))]
            streamed: None,
            folder: None,
            copying: None,
            import_dir: None,
            #[cfg(not(target_arch = "wasm32"))]
            import: None,
            #[cfg(not(target_arch = "wasm32"))]
            import_failed: std::collections::HashSet::new(),
            #[cfg(not(target_arch = "wasm32"))]
            import_notice: None,
            import_accepted: false,
            midi_note_effects: None,
            send: false,
            midi_tracks: None,
            #[cfg(not(target_arch = "wasm32"))]
            autosave: None,
            recent_touched: false,
            recent_due: None,
            missing: Vec::new(),
            locate_asked: false,
            rendered: None,
            open_tracks: None,
            relinked: false,
            export_notices: Vec::new(),
            drop_waiting: None,
            theme_pick: None,
            theme_export: false,
        };
        #[cfg(target_arch = "wasm32")]
        wasm_persist::restore_all(&mut files);
        files
    }

    pub fn open(&mut self) {
        self.open_pick(Pick::Song);
    }

    pub fn take_midi_tracks(&mut self) -> Option<MidiTracks> {
        self.midi_tracks.take()
    }

    pub(crate) fn midi_picked(&mut self, channel: i32, read: std::io::Result<Vec<u8>>) {
        use crate::smf::import::{LOAD_FAILED, scan};
        let bytes = match read {
            Ok(bytes) => bytes,
            Err(err) => return self.fail(LOAD_FAILED, err.to_string()),
        };
        match scan(&bytes) {
            Ok(scan) => {
                self.midi_tracks = Some(MidiTracks {
                    channel,
                    bytes,
                    scan,
                })
            }
            Err(detail) => self.fail(LOAD_FAILED, detail),
        }
    }

    fn open_pick(&mut self, pick: Pick) {
        if self.provider.opening() {
            return;
        }
        self.pick = Some(pick);
        self.provider.open(pick.accept());
    }

    pub fn modified(&self) -> bool {
        self.changed
    }

    pub fn song_changed(&mut self) {
        (self.changed, self.recent_touched) = (true, true);
    }

    pub fn replace(&mut self, what: Replace) -> Option<Song> {
        if self.modified() {
            self.message = Some(vec![UNSAVED.into()]);
            self.discarding = Some(what);
            return None;
        }
        self.replace_now(what)
    }

    fn replace_now(&mut self, what: Replace) -> Option<Song> {
        match what {
            Replace::New => Some(self.new_song(None)),
            Replace::NewWith(options) => Some(self.new_song(Some(options))),
            Replace::Open(path) | Replace::Template(path) => self.open_song(path),
            Replace::Pick => {
                self.open();
                None
            }
            Replace::Dropped(path, bytes) => self.opened(path, bytes),
        }
    }

    fn autosave(&mut self, song: Song) {
        (self.recent_touched, self.recent_due) = (false, None);
        #[cfg(not(target_arch = "wasm32"))]
        {
            use std::io::Write;
            let Some(path) = self.recent_path() else {
                return;
            };
            let mut head = RECENT_HEAD.to_vec();
            head.push(if self.changed { b'1' } else { b'0' });
            if let Some(file) = &self.path {
                head.extend(file.to_string_lossy().as_bytes());
            }
            head.push(0);
            let (write, previous) = (self.codec.write, self.autosave.take());
            self.autosave = Some(std::thread::spawn(move || {
                if let Some(previous) = previous {
                    let _ = previous.join();
                }
                let written = write(&song).and_then(|project| {
                    let written = replace_file(&path, |f| {
                        f.write_all(&head)?;
                        f.write_all(&project)
                    });
                    written.map_err(|e| e.to_string())
                });
                if let Err(err) = written {
                    eprintln!("{} not written: {err}", path.display());
                }
            }));
        }
        #[cfg(target_arch = "wasm32")]
        let _ = song;
    }

    fn recent_path(&self) -> Option<PathBuf> {
        let allowed =
            |u: &&Path| u.is_absolute() && (cfg!(not(test)) || u.starts_with(std::env::temp_dir()));
        let user = self.user.as_deref().filter(allowed);
        Some(user.filter(|_| !self.copies)?.join(RECENT_STATE))
    }

    pub fn keep_recent(&mut self, song: &Song, now: f64, leaving: bool) -> Option<f64> {
        if std::mem::take(&mut self.recent_touched) && self.recent_path().is_some() {
            self.recent_due = Some(now + AUTOSAVE_SECS);
        }
        let due = self.recent_due?;
        #[cfg(not(target_arch = "wasm32"))]
        let busy = self.autosave.as_ref().is_some_and(|w| !w.is_finished());
        #[cfg(target_arch = "wasm32")]
        let busy = false;
        if leaving || now >= due && !busy {
            let mut song = song.clone();
            crate::plugins::store_states(&mut song);
            self.autosave(song);
            return None;
        }
        Some((due - now).max(0.25))
    }

    pub fn unsaved_recent(&self) -> Option<Vec<u8>> {
        let state = std::fs::read(self.recent_path()?).ok()?;
        recent_parts(&state)?.0.then_some(state)
    }

    pub fn restore_recent(&mut self, state: &[u8]) -> Option<Song> {
        let (_, path, project) = recent_parts(state)?;
        let (mut song, _) = (self.codec.read)(project).ok()?;
        if song.channels.is_empty() {
            return None;
        }
        crate::panels::cstm::load_dw_programs(&mut song, &crate::sample_cache::reader(self));
        match path {
            Some(path) => {
                song.title = stem(&path);
                self.set_path(path);
            }
            None => self.path = None,
        }
        (self.changed, self.recent_touched) = (true, false);
        Some(song)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn join_autosave(&mut self) {
        if let Some(worker) = self.autosave.take() {
            let _ = worker.join();
        }
    }

    pub(crate) fn saved(&mut self) {
        self.changed = false;
    }

    fn open_song(&mut self, path: PathBuf) -> Option<Song> {
        if self.streams(&path) {
            return self.opened(path, Vec::new());
        let from: &dyn SongLibrary = match crate::content::is_factory(&path) {
            true => self.factory,
            false => &*self.library,
        };
        match from.read(&path) {
            Ok(bytes) => self.opened(path, bytes),
            Err(err) => {
                self.fail(READ_FAILED, format!("{}: {err}", path.display()));
                None
            }
        }
    }

    fn new_song(&mut self, options: Option<crate::ui::song_options::SongOptions>) -> Song {
        self.path = None;
        let mut song = Song::default();
        if let Some(options) = options {
            options.apply(&mut song);
        }
        song.file.meta.created = created_now();
        self.saved();
        self.recent_touched = true;
        song
    }

    pub fn path_moved(&mut self, song: &mut Song, from: &Path, to: Option<&Path>) {
        let follow = |path: &Path| {
            let rest = path.strip_prefix(from).ok()?;
            Some(to.map(|to| match rest.as_os_str().is_empty() {
                true => to.to_owned(),
                false => to.join(rest),
            }))
        };
        if let Some(old) = self.path.clone()
            && let Some(new) = follow(&old)
        {
            if let Some(new) = &new {
                let (was, now) = (stem(&old), stem(new));
                if song.title == was {
                    song.title = now;
                }
            }
            self.path = new;
        }
        if let Some(dir) = self.dir.as_deref()
            && let Some(new) = follow(dir)
        {
            self.dir = new.or_else(|| self.root.clone());
        }
    }

    pub fn take_flash(&mut self) -> Option<String> {
        self.flash.take()
    }

    pub fn flash(&mut self, text: impl Into<String>) {
        self.flash = Some(text.into());
    }

    pub fn song_file(&self) -> Option<&Path> {
        (self.path.as_deref()).filter(|p| file_kind(p) == Some(FileKind::Song))
    }

    pub fn library_changes(&self) -> u64 {
        self.library_changes
    }

    pub fn restore_demo_songs(&mut self) -> std::io::Result<()> {
        crate::content::restore_demo_songs(&mut *self.library, true)?;
        self.library_changes += 1;
        Ok(())
    }

    fn keep(&mut self, path: &Path, bytes: &[u8]) {
        let name = path.file_name().and_then(|n| n.to_str());
        let folder = path.parent().filter(|f| self.library.exists(f));
        if self.copies
            && let Some(name) = name
            && match folder {
                Some(folder) => self.library.store_in(folder, name, bytes),
                None => self.library.store(name, bytes),
            }
            .is_ok()
        {
            self.library_changes += 1;
            #[cfg(target_arch = "wasm32")]
            wasm_persist::save_all(self);
        }
    }

    pub fn save(&mut self, song: &Song) {
        match self.path {
            Some(_) => self.quick_save(song),
            None => self.save_as(song),
        }
    }

    pub fn save_as(&mut self, song: &Song) {
        self.dialog = Some(self.proposed_name(song));
    }

    pub fn proposed_name(&self, song: &Song) -> String {
        match song.title.trim() {
            "" => self.new_song_name(),
            title => title.to_owned(),
        }
    }

    fn new_song_name(&self) -> String {
        self.free_name(self.dir.as_deref(), NEW_SONG, "flm", None)
    }

    fn free_name(&self, dir: Option<&Path>, base: &str, ext: &str, own: Option<&Path>) -> String {
        self.free_name_from(1, dir, base, ext, own)
    }

    fn free_name_from(
        &self,
        first: usize,
        dir: Option<&Path>,
        base: &str,
        ext: &str,
        own: Option<&Path>,
    ) -> String {
        let taken = |name: &str| {
            dir.map(|dir| dir.join(format!("{name}.{ext}")))
                .is_some_and(|file| Some(file.as_path()) != own && self.taken(&file))
        };
        std::iter::once(base.to_owned())
            .chain((first..).map(|n| format!("{base} ({n})")))
            .find(|name| !taken(name))
            .expect("an unbounded range has a free number")
    }

    fn taken(&self, file: &Path) -> bool {
        self.provider.exists(file)
            || self.copies && (self.library.exists(file) || self.user_copies.exists(file))
            || self.folder.as_ref().is_some_and(|f| f.takes(file))
    }

    fn write(&mut self, song: &Song, path: &Path, ask: bool, send: bool) {
        let stamped = stamped(song, stem(path));
        match (self.codec.write)(&stamped) {
            Ok(bytes) if bytes.len() as u64 > MAX_FILE_BYTES => self.save_failed(too_large()),
            Ok(bytes) => {
                let copy = self.copies.then(|| bytes.clone());
                self.saving = Some((path.to_owned(), copy, stamped, send));
                self.provider.save(path, ask, bytes);
            }
            Err(err) => self.save_failed(err),
        }
    }

    fn save_failed(&mut self, detail: String) {
        let title = match self.after_save.take() {
            Some(_) => SAVE_FILE_FAILED,
            None => SAVE_FAILED,
        };
        self.fail(title, detail);
    }

    fn save_then(&mut self, song: &Song, what: Replace) {
        self.after_save = Some(what);
        self.quick_save(song);
    }

    fn quick_save(&mut self, song: &Song) {
        let own = self.path.clone();
        let folder = own
            .as_deref()
            .and_then(Path::parent)
            .filter(|f| self.inside(f))
            .or(self.songs_folder.as_deref().filter(|f| self.inside(f)))
            .or(self.root.as_deref());
        let Some(folder) = folder.map(Path::to_owned) else {
            return self.save_failed("There is no songs folder.".into());
        };
        let title = song.title.trim();
        let base = if !title.is_empty() && check_name(&format!("{title}.flm")).is_ok() {
            title.to_owned()
        } else {
            own.as_deref().map_or_else(|| NEW_SONG.to_owned(), stem)
        };
        let name = self.free_name(Some(&folder), &base, "flm", own.as_deref());
        self.write(song, &folder.join(format!("{name}.flm")), false, false);
    }

    fn imported(&self, path: PathBuf) -> PathBuf {
        let (Some(ext), Some(dir)) = (path.extension(), path.parent()) else {
            return path;
        };
        if !self.copies || !self.library.exists(&path) {
            return path;
        }
        let ext = ext.to_string_lossy();
        dir.join(format!(
            "{}.{ext}",
            self.free_name(Some(dir), &stem(&path), &ext, None)
        ))
    }

    fn streams(&self, path: &Path) -> bool {
        !self.copies
            && file_kind(path) == Some(FileKind::Archive)
            && std::fs::metadata(path).is_ok_and(|m| m.len() > MAX_FILE_BYTES)
    }

    fn inside(&self, path: &Path) -> bool {
        self.root
            .as_deref()
            .is_none_or(|root| path.starts_with(root))
            && !(self.library.trash()).is_some_and(|trash| path.starts_with(trash))
    }

    fn set_path(&mut self, path: PathBuf) {
        if let Some(dir) = path.parent().filter(|d| self.inside(d)) {
            self.dir = Some(dir.to_owned());
        }
        self.path = Some(path);
    }

    fn fail(&mut self, title: &str, detail: String) {
        self.message = Some(vec![title.into(), detail]);
    }

    fn share(&mut self, files: &[PathBuf]) {
        if let Err(err) = self.provider.share(files, mime(files)) {
            self.message = Some(vec![err]);
        }
    }

    fn finishes(&self, path: &Path, event: &FileEvent) -> bool {
        let name = path.file_name().map(Path::new);
        let ours = |p: &Path| p == path || (p.parent() == Some(Path::new("")) && Some(p) == name);
        match event {
            FileEvent::Saved(p) => ours(p),
            FileEvent::Failed(SAVE_FAILED, detail) => {
                self.saving.is_none()
                    || detail
                        .split_once(": ")
                        .is_some_and(|(p, _)| ours(Path::new(p)))
            }
            _ => false,
        }
    }

    fn poll(&mut self, song: &mut Song) -> Option<Song> {
        let mut opened = None;
        while let Some(event) = self.provider.poll() {
            match event {
                event if self.is_preset_event(&event) => self.preset_done(event, song),
                event if self.is_export_event(&event) => self.export_done(event),
                event if self.is_theme_export(&event) => self.theme_exported(event),
                FileEvent::Opened(path, bytes) => {
                    opened = match self.pick.take() {
                        Some(Pick::Sample | Pick::Midi | Pick::Program) => {
                            self.audio_imported(&path, bytes);
                            None
                        }
                        Some(Pick::Theme) => {
                            self.theme_pick = Some((path, bytes));
                            None
                        }
                        Some(Pick::Song) | None => {
                            let path = self.imported(path);
                            self.opened(path, bytes)
                        }
                    }
                    .or(opened);
                }
                FileEvent::Saved(mut path) => {
                    let mut send = false;
                    if let Some((asked, copy, stamped, sending)) = self.saving.take() {
                        send = sending;
                        if let Some(bytes) = copy {
                            if path.parent() == Some(Path::new("")) {
                                path = asked.with_file_name(path);
                            }
                            self.keep(&path, &bytes);
                        }
                        song.keep_unedited(&stamped);
                        tuner_inputs_off(song);
                    }
                    self.library_changes += 1;
                    song.title = stem(&path);
                    self.saved();
                    if send {
                        self.share(std::slice::from_ref(&path));
                    }
                    self.set_path(path);
                    self.autosave(song.clone());
                    self.flash = Some(SAVED.into());
                    if let Some(what) = self.after_save.take() {
                        opened = self.replace_now(what).or(opened);
                    }
                }
                FileEvent::Failed(SAVE_FAILED, err) => {
                    self.saving = None;
                    self.save_failed(err);
                }
                FileEvent::Failed(title, err)
                    if matches!(self.pick, Some(Pick::Sample | Pick::Midi | Pick::Program)) =>
                {
                    self.import_failed(title, err);
                }
                FileEvent::Failed(title, err) => self.fail(title, err),
                FileEvent::Located(files) => self.located(song, files),
                FileEvent::Folder(files) => self.folder_picked(files),
                FileEvent::Copied(error) => self.folder_copied(error),
                FileEvent::Picked(path) if self.streams(&path) => {
                    self.pick = None;
                    opened = self.opened(path, Vec::new()).or(opened);
                }
                FileEvent::Picked(path) => self.import_unread(path),
                FileEvent::SaveCancelled(_) => {}
            }
        }
        opened
    }

    fn opened(&mut self, path: PathBuf, bytes: Vec<u8>) -> Option<Song> {
        let mut entries = match file_kind(&path) {
            Some(FileKind::Song | FileKind::Template) => None,
            Some(FileKind::Midi) => return self.open_midi(&path, &bytes),
            Some(FileKind::Flp) => return self.open_flp(&path, &bytes, None),
            Some(FileKind::Archive) => Some(self.unzip_file(&path, &bytes)?),
            None if samples::import_folder(Path::new(path.file_name().unwrap_or_default()))
                .is_some() =>
            {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let entry = Entry {
                    path: name.into_owned(),
                    data: bytes,
                };
                self.import_files(vec![entry]);
                return None;
            }
            None => {
                self.message = Some(vec![UNKNOWN_TYPE.into()]);
                return None;
            }
        };
        if let Some(all) = entries
            .as_deref()
            .filter(|all| archive::the_song(all).is_none())
        {
            let flp = |e: &&Entry| file_kind(Path::new(&e.path)) == Some(FileKind::Flp);
            let mut projects = all.iter().filter(flp);
            if let (Some(project), None) = (projects.next(), projects.next()) {
                let project = self.data_of(project);
                let project = project
                    .map_err(|err| self.fail(DECOMPRESS_FAILED, err))
                    .ok()?;
                return self.open_flp(&path, &project, Some(all));
            }
        }
        if let Some(entries) = entries.take_if(|all| archive::the_song(all).is_none()) {
            self.ask_import(entries);
            #[cfg(not(target_arch = "wasm32"))]
            self.stream_import();
            return None;
        }
        let song = match &entries {
            Some(all) => self.data_of(&all[archive::the_song(all)?]),
            None => Ok(Cow::Borrowed(&bytes[..])),
        };
        let song = song.map_err(|err| self.fail(DECOMPRESS_FAILED, err)).ok()?;
        if song.starts_with(FLM2_MAGIC) {
            self.fail(LOAD_FAILED, FLM2_UNSUPPORTED.into());
            return None;
        }
        if let Some(version) = saved_version(&song).filter(|v| newer(v, FORMAT_VERSION)) {
            self.message = Some(vec![
                format!(
                    "This project was saved in a newer format ({version}) than {} {} can read,",
                    crate::APP_NAME,
                    crate::ui::main_menu::version()
                ),
                "and will probably not load correctly.".into(),
                "Do you want to continue loading this project anyway?".into(),
            ]);
            self.pending = Some((path, bytes));
            return None;
        }
        self.load_from(path, &song, entries.as_deref())
    }

    fn load(&mut self, path: PathBuf, bytes: &[u8]) -> Option<Song> {
        if file_kind(&path) != Some(FileKind::Archive) {
            return self.load_from(path, bytes, None);
        }
        let entries = self.unzip_file(&path, bytes)?;
        let song = self.data_of(&entries[archive::the_song(&entries)?]);
        let song = song.map_err(|err| self.fail(DECOMPRESS_FAILED, err)).ok()?;
        self.load_from(path, &song, Some(&entries))
    }

    fn load_from(
        &mut self,
        path: PathBuf,
        bytes: &[u8],
        entries: Option<&[Entry]>,
    ) -> Option<Song> {
        let template = file_kind(&path) == Some(FileKind::Template);
        let read =
            (self.codec.read)(bytes).and_then(|(song, notices)| match song.channels.is_empty() {
                true => Err("The song has no channels.".to_owned()),
                false => Ok((song, notices)),
            });
        match read {
            Ok((mut song, mut notices)) => {
                if let Some(entries) = entries {
                    match self.extract(&path, entries) {
                        Ok((dir, binned)) => {
                            if binned {
                                self.flash = Some(archive::earlier_in_bin(&dir));
                            }
                            self.relink_to(&mut song, &dir);
                        }
                        Err(err) => {
                            self.fail(DECOMPRESS_FAILED, err);
                            return None;
                        }
                    }
                } else if let Some(dir) = self.extracted_dir(&path) {
                    self.relink_to(&mut song, &dir);
                } else {
                    self.relink_plugin_files(&mut song, None, path.parent());
                }
                crate::panels::cstm::load_dw_programs(
                    &mut song,
                    &crate::sample_cache::reader(self),
                );
                if template {
                    song.title = self.new_song_name();
                    song.new_guids();
                    song.file.meta.created = created_now();
                    song.file.meta.modified = MetaState::default().modified;
                    song.file.versions = Default::default();
                    self.path = None;
                } else {
                    if entries.is_none() {
                        self.keep(&path, bytes);
                    }
                    song.title = stem(&path);
                    self.set_path(path);
                }
                cap_notices(&mut notices);
                if let Some(first) = notices.first_mut() {
                    *first = format!("Details: {first}");
                }
                self.message = (!notices.is_empty()).then(|| {
                    CORRUPTED
                        .map(String::from)
                        .into_iter()
                        .chain(notices)
                        .collect()
                });
                self.saved();
                self.autosave(song.clone());
                Some(song)
            }
            Err(err) => {
                self.fail(LOAD_FAILED, err);
                None
            }
        }
    }

    fn dropped(&mut self, file: eframe::egui::DroppedFile) -> Option<Song> {
        let path = file
            .path
            .clone()
            .unwrap_or_else(|| PathBuf::from(&file.name));
        file_kind(&path)?;
        let bytes = match (file.bytes, &file.path) {
            (Some(bytes), _) => bytes.to_vec(),
            (None, Some(at)) if self.streams(at) => Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            (None, Some(at)) => match std::fs::File::open(at).map_err(|e| e.to_string()) {
                Ok(f) => match read_file_limited(f, MAX_FILE_BYTES) {
                    Ok(bytes) => bytes,
                    Err(err) => {
                        self.fail(READ_FAILED, format!("{}: {err}", at.display()));
                        return None;
                    }
                },
                Err(err) => {
                    self.fail(READ_FAILED, format!("{}: {err}", at.display()));
                    return None;
                }
            },
            _ => return None,
        };
        let path = self.imported(path);
        self.replace(Replace::Dropped(path, bytes))
    }

    fn open_midi(&mut self, path: &Path, bytes: &[u8]) -> Option<Song> {
        use crate::smf::import::{ImportOpts, LOAD_FAILED, import};
        let mut song = Song::default();
        let as_song = &ImportOpts::OPEN_AS_SONG;
        let imported = match import(&mut song, 0, bytes, as_song, true, self.factory) {
            Ok(imported) => imported,
            Err(err) => {
                self.fail(LOAD_FAILED, err);
                return None;
            }
        };
        crate::panels::cstm::load_dw_programs(&mut song, &crate::sample_cache::reader(self));
        self.message = stand_ins(imported.notices);
        song.title = stem(path);
        song.file.meta.created = created_now();
        self.path = None;
        self.saved();
        self.autosave(song.clone());
        Some(song)
    }

    pub fn dialog_save(&mut self, song: &Song, name: &str) -> bool {
        let send = std::mem::take(&mut self.send);
        let Some(name) = self.typed_name(name, "flm") else {
            return false;
        };
        let name = match self.copies || cfg!(mobile) {
            true => {
                let dir = self.dir.as_deref().unwrap_or(Path::new(""));
                self.free_name(Some(dir), &name, "flm", self.path.as_deref())
            }
            false => name,
        };
        let file = format!("{name}.flm");
        let path = self
            .dir
            .as_ref()
            .map_or_else(|| file.clone().into(), |d| d.join(&file));
        self.write(song, &path, true, send);
        true
    }

    pub(crate) fn typed_name(&mut self, name: &str, ext: &str) -> Option<String> {
        let name = strip_ext(name.trim(), ext).to_owned();
        if name.is_empty() {
            return None;
        }
        if let Some(c) = name.chars().find(|&c| FORBIDDEN.contains(c)) {
            self.message = Some(vec![format!("Symbol '{c}' is not allowed in a file name.")]);
            return None;
        }
        if check_folder_name(&format!("{name}.{ext}")).is_err() {
            self.message = Some(vec![format!("'{name}' is not allowed as a file name.")]);
            return None;
        }
        Some(name)
    }

    pub fn take_overlay(&mut self) -> Option<Overlay> {
        if let Some(name) = self.dialog.take() {
            return Some(Overlay::SaveDialog { name });
        }
        if let Some(name) = self.preset_dialog.take()
            && let Some((source, _)) = &self.preset
        {
            let kind = source.kind();
            return Some(Overlay::PresetDialog { name, kind });
        }
        let lines = self.message.take()?;
        let (tag, confirm, extra) = match self.waiting_for() {
            Some(NEWER_TAG) => (NEWER_TAG, Some(("Yes", CANCEL)), None),
            Some(IMPORT_TAG) => (IMPORT_TAG, Some(("Yes", "No")), None),
            Some(LOCATE_TAG) => (LOCATE_TAG, Some((LOCATE, "OK")), None),
            Some(export::RENDERED_TAG) => (
                export::RENDERED_TAG,
                Some((export::OPEN_TRACKS, "OK")),
                None,
            ),
            #[cfg(not(target_arch = "wasm32"))]
            Some(NOTICE_TAG) => (NOTICE_TAG, Some((IMPORT, NOT_NOW)), None),
            Some(OVERWRITE_TAG) => (
                OVERWRITE_TAG,
                Some((KEEP_BOTH, CANCEL)),
                Some(REPLACE_FILES),
            ),
            Some(tag) => (tag, Some((DISCARD, CANCEL)), Some(SAVE)),
            None => (MESSAGE_TAG, None, None),
        };
        Some(Overlay::Message {
            tag,
            lines,
            confirm: confirm.map(|(yes, no)| (yes.into(), no.into())),
            extra: extra.map(Into::into),
        })
    }

    pub fn waiting(&self) -> Option<&'static str> {
        self.waiting_for().filter(|_| self.message.is_none())
    }

    fn waiting_for(&self) -> Option<&'static str> {
        #[cfg(not(target_arch = "wasm32"))]
        if self.import_notice == Some(import::Notice::Asked) {
            return Some(NOTICE_TAG);
        }
        if self.pending.is_some() {
            Some(NEWER_TAG)
        } else if self.discarding.is_some() {
            Some(DISCARD_TAG)
        } else if self.overwrite.is_some() {
            Some(OVERWRITE_TAG)
        } else if self.importing.is_some() {
            Some(IMPORT_TAG)
        } else if self.locate_asked {
            Some(LOCATE_TAG)
        } else {
            self.rendered.as_ref().map(|_| export::RENDERED_TAG)
        }
    }

    pub fn update(
        &mut self,
        ctx: &Context,
        song: &mut Song,
        shortcuts: bool,
        answer: Option<Answer>,
    ) -> Option<Song> {
        self.provider.attach(ctx);
        self.send = false;
        if shortcuts {
            if ctx.input_mut(|i| i.consume_shortcut(&OPEN_KEY)) {
                self.replace(Replace::Pick);
            }
            let keys = keymap::for_os(ctx.os());
            if ctx.input_mut(|i| keys.consume_press(i, "saveProject")) {
                self.save(song);
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        let answer = self.notice_answered(answer);
        let mut opened = None;
        if let Some(answer) = answer {
            if let Some((path, bytes)) = self.pending.take() {
                opened = (answer == Answer::Yes)
                    .then(|| self.load(path, &bytes))
                    .flatten();
            } else if let Some(what) = self.discarding.take() {
                match answer {
                    Answer::Yes => opened = self.replace_now(what),
                    Answer::Extra => self.save_then(song, what),
                    Answer::No => {}
                }
            } else if let Some(name) = self.overwrite.take() {
                match self.export_asked.take() {
                    Some(asked) => self.export_answered(asked, answer),
                    None => self.overwrite_answered(name, answer),
                }
            } else if let Some(entries) = self.importing.take() {
                if answer == Answer::Yes {
                    self.import_files(entries);
                }
                self.folder = None;
            } else if self.locate_asked {
                self.locate_answered(answer == Answer::Yes);
            } else if let Some(render) = self.rendered.take() {
                self.open_tracks = (answer == Answer::Yes).then_some(render);
            }
        }
        let project = |f: &&eframe::egui::DroppedFile| {
            is_project(f.path.as_deref().unwrap_or(Path::new(&f.name)))
        };
        if let Some(file) = ctx.input(|i| i.raw.dropped_files.iter().find(project).cloned()) {
            self.drop_waiting = Some(file);
        }
        if shortcuts && let Some(file) = self.drop_waiting.take() {
            opened = self.dropped(file).or(opened);
        }
        let changes = self.library_changes;
        opened = self.poll(song).or(opened);
        #[cfg(target_arch = "wasm32")]
        if self.library_changes != changes {
            wasm_persist::save_all(self);
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.import_done(ctx, shortcuts);
        if opened.is_some()
            || self.library_changes != changes
            || self.message.is_some()
            || self.dialog.is_some()
            || self.preset_dialog.is_some()
        {
            ctx.request_repaint();
        }
        opened
    }

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) fn read_limited(reader: impl Read, max: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    reader
        .take(max.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > max {
        return Err(too_large());
    }
    Ok(bytes)
}

pub(crate) const RECENT_STATE: &str = "recent.state";
pub const AUTOSAVE_SECS: f64 = 1.0;
const RECENT_HEAD: &[u8] = b"HDRS1";

pub(crate) fn recent_parts(state: &[u8]) -> Option<(bool, Option<PathBuf>, &[u8])> {
    let (&unsaved, rest) = state.strip_prefix(RECENT_HEAD)?.split_first()?;
    let end = rest.iter().position(|&b| b == 0)?;
    let path = std::str::from_utf8(&rest[..end])
        .ok()
        .filter(|p| !p.is_empty());
    Some((unsaved == b'1', path.map(PathBuf::from), &rest[end + 1..]))
}

static LEAVING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static APP: std::sync::OnceLock<Context> = std::sync::OnceLock::new();

pub fn leave() {
    LEAVING.store(true, std::sync::atomic::Ordering::Release);
    if let Some(ctx) = APP.get() {
        ctx.request_repaint();
    }
}

pub fn leaving() -> bool {
    LEAVING.load(std::sync::atomic::Ordering::Acquire)
}

pub fn take_leaving(ctx: &Context) -> bool {
    APP.get_or_init(|| ctx.clone());
    LEAVING.swap(false, std::sync::atomic::Ordering::AcqRel)
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    replace_file(path, |file| file.write_all(bytes))
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn replace_file(
    path: &Path,
    write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
) -> std::io::Result<()> {
    use std::fs;
    let name = path.file_name().ok_or(std::io::ErrorKind::InvalidInput)?;
    let mut tmp_name = std::ffi::OsString::from(".");
    tmp_name.push(name);
    tmp_name.push(".tmp");
    let tmp = path.with_file_name(tmp_name);
    let _ = fs::remove_file(&tmp);
    let written = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .and_then(|mut file| {
            write(&mut file)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&tmp, path));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn read_file_limited(file: std::fs::File, max: u64) -> Result<Vec<u8>, String> {
    if file.metadata().is_ok_and(|m| m.len() > max) {
        return Err(too_large());
    }
    read_limited(file, max)
}

fn stamped(song: &Song, title: String) -> Song {
    let mut stamped = song.clone();
    crate::plugins::store_states(&mut stamped);
    stamped.stamp_save(&now());
    stamped.title = title;
    tuner_inputs_off(&mut stamped);
    stamped
}

fn now() -> String {
    crate::ui::main_menu::meta_time(now_secs())
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn now_secs() -> i64 {
    let date = web_sys::js_sys::Date::new_0();
    (date.get_time() / 1000.0 - date.get_timezone_offset() * 60.0) as i64
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn created_now() -> String {
    now().replace(':', "-")
}

pub(crate) fn too_large() -> String {
    format!("larger than {} MiB", MAX_FILE_BYTES >> 20)
}

pub(super) fn cap_notices(notices: &mut Vec<String>) {
    if notices.len() > MAX_NOTICES {
        let more = notices.len() - MAX_NOTICES;
        notices.truncate(MAX_NOTICES);
        notices.push(format!("and {more} more"));
    }
}

pub fn stand_ins(mut notices: Vec<String>) -> Option<Vec<String>> {
    if notices.len() > MAX_STAND_INS {
        let more = notices.len() - MAX_STAND_INS;
        notices.truncate(MAX_STAND_INS);
        notices.push(format!("and {more} more"));
    }
    (!notices.is_empty()).then(|| {
        std::iter::once(STAND_INS.to_owned())
            .chain(notices)
            .collect()
    })
}

pub fn mime(files: &[PathBuf]) -> &'static str {
    let of = |file: &PathBuf| {
        let ext = file
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase());
        match ext.as_deref() {
            Some("zip") => "application/zip",
            Some("mid" | "midi") => "audio/midi",
            Some("wav") => "audio/x-wav",
            Some("flac") => "audio/flac",
            Some("ogg") => "audio/ogg",
            Some("mp3") => "audio/mpeg",
            _ => "application/octet-stream",
        }
    };
    let first = files.first().map_or("*/*", of);
    match files.iter().all(|f| of(f) == first) {
        true => first,
        false => "*/*",
    }
}

pub fn file_kind(path: &Path) -> Option<FileKind> {
    [
        FileKind::Song,
        FileKind::Template,
        FileKind::Archive,
        FileKind::Midi,
        FileKind::Flp,
    ]
    .into_iter()
    .find(|kind| accepts(path, kind.extensions()))
}

pub fn is_project(path: &Path) -> bool {
    file_kind(path).is_some()
}

fn accepts(path: &Path, accept: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| accept.iter().any(|a| ext.eq_ignore_ascii_case(a)))
}

#[cfg(any(target_arch = "wasm32", test))]
fn accept_attr(accept: &[&str]) -> String {
    let dotted: Vec<_> = accept.iter().map(|ext| format!(".{ext}")).collect();
    dotted.join(",")
}

fn strip_ext<'a>(name: &'a str, ext: &str) -> &'a str {
    let split = name
        .len()
        .checked_sub(ext.len() + 1)
        .and_then(|i| Some((name.get(..i)?, name.get(i..)?)));
    match split {
        Some((stem, end)) if end.starts_with('.') && end[1..].eq_ignore_ascii_case(ext) => stem,
        _ => name,
    }
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn saved_version(bytes: &[u8]) -> Option<String> {
    let head = bytes.strip_prefix(b"10LF")?.strip_prefix(b"HEAD")?;
    let size = u32::from_le_bytes(head.get(..4)?.try_into().ok()?) as usize;
    let payload = &head[4..];
    let payload = &payload[..size.min(payload.len())];
    if payload.len() < 363 {
        return None;
    }
    let len = u32::from_le_bytes(payload[358..362].try_into().ok()?) as usize;
    if len > MAX_VERSION_LEN {
        return None;
    }
    let version = payload.get(362..362usize.checked_add(len)?)?;
    Some(String::from_utf8_lossy(version).into_owned())
}

fn newer(version: &str, than: &str) -> bool {
    let parts = |v: &str| -> Vec<u64> {
        v.split('.')
            .take(MAX_VERSION_PARTS)
            .map(|p| {
                let digits: String = p.trim().chars().take_while(char::is_ascii_digit).collect();
                digits.parse().unwrap_or(0)
            })
            .collect()
    };
    let (a, b) = (parts(version), parts(than));
    let n = a.len().max(b.len());
    let at = |v: &[u64], i: usize| v.get(i).copied().unwrap_or(0);
    (0..n).map(|i| at(&a, i)).gt((0..n).map(|i| at(&b, i)))
}

#[cfg(not(target_arch = "wasm32"))]
fn platform_provider() -> Box<dyn FileProvider> {
    Box::new(native::NativeFiles::default())
}

#[cfg(target_arch = "wasm32")]
fn platform_provider() -> Box<dyn FileProvider> {
    Box::new(web::WebFiles::default())
}

#[cfg(target_arch = "wasm32")]
mod wasm_persist {
    use std::path::PathBuf;

    use super::{MemoryLibrary, ProjectFiles, SongLibrary};

    const KEY_SONGS: &str = "honeydew_wasm_songs_v1";
    const KEY_USER: &str = "honeydew_wasm_user_v1";
    const MAX_ENTRY_BYTES: usize = 512 * 1024;

    fn storage() -> Option<web_sys::Storage> {
        web_sys::window()?.local_storage().ok().flatten()
    }

    fn b64_encode(data: &[u8]) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
        let mut i = 0;
        while i + 3 <= data.len() {
            let n = ((data[i] as u32) << 16) | ((data[i + 1] as u32) << 8) | (data[i + 2] as u32);
            out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
            out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
            out.push(TABLE[((n >> 6) & 0x3F) as usize] as char);
            out.push(TABLE[(n & 0x3F) as usize] as char);
            i += 3;
        }
        let rem = data.len() - i;
        if rem == 1 {
            let n = (data[i] as u32) << 16;
            out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
            out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
            out.push('=');
            out.push('=');
        } else if rem == 2 {
            let n = ((data[i] as u32) << 16) | ((data[i + 1] as u32) << 8);
            out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
            out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
            out.push(TABLE[((n >> 6) & 0x3F) as usize] as char);
            out.push('=');
        }
        out
    }

    fn b64_val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }

    fn b64_decode(s: &str) -> Option<Vec<u8>> {
        let bytes: Vec<u8> = s.bytes().filter(|&b| !b.is_ascii_whitespace()).collect();
        if bytes.len() % 4 != 0 {
            return None;
        }
        let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'=' || bytes[i + 1] == b'=' {
                return None;
            }
            let a = b64_val(bytes[i])?;
            let b = b64_val(bytes[i + 1])?;
            out.push((a << 2) | (b >> 4));
            if bytes[i + 2] == b'=' {
                break;
            }
            let c = b64_val(bytes[i + 2])?;
            out.push(((b & 0x0F) << 4) | (c >> 2));
            if bytes[i + 3] == b'=' {
                break;
            }
            let d = b64_val(bytes[i + 3])?;
            out.push(((c & 0x03) << 6) | d);
            i += 4;
        }
        Some(out)
    }

    fn collect_library(lib: &dyn SongLibrary) -> Vec<(String, Vec<u8>)> {
        let mut stack = vec![None];
        let mut items = Vec::new();
        while let Some(folder) = stack.pop() {
            let Ok(entries) = lib.list(folder.as_deref()) else {
                continue;
            };
            for entry in entries {
                if entry.is_folder {
                    stack.push(Some(entry.path));
                } else if let Ok(bytes) = lib.read(&entry.path)
                    && bytes.len() <= MAX_ENTRY_BYTES
                {
                    let key = entry.path.to_string_lossy().into_owned();
                    if !key.is_empty() {
                        items.push((key, bytes));
                    }
                }
            }
        }
        items
    }

    fn serialize_items(items: &[(String, Vec<u8>)]) -> String {
        let mut out = String::new();
        for (path, bytes) in items {
            let enc_path = b64_encode(path.as_bytes());
            let enc_data = b64_encode(bytes);
            out.push_str(&enc_path);
            out.push(':');
            out.push_str(&enc_data);
            out.push('\n');
        }
        out
    }

    fn deserialize_items(raw: &str) -> Vec<(PathBuf, Vec<u8>)> {
        let mut items = Vec::new();
        for line in raw.lines() {
            let Some((p_b64, d_b64)) = line.split_once(':') else {
                continue;
            };
            let (Some(p_bytes), Some(d_bytes)) = (b64_decode(p_b64), b64_decode(d_b64)) else {
                continue;
            };
            let Ok(path_str) = String::from_utf8(p_bytes) else {
                continue;
            };
            if !path_str.is_empty() {
                items.push((PathBuf::from(path_str), d_bytes));
            }
        }
        items
    }

    fn ensure_parent_folders(mem: &mut MemoryLibrary, path: &PathBuf) {
        let mut parts = Vec::new();
        let mut cur = path.parent();
        while let Some(p) = cur {
            if p.as_os_str().is_empty() {
                break;
            }
            parts.push(p.to_path_buf());
            cur = p.parent();
        }
        for folder in parts.into_iter().rev() {
            let _ = mem.make_folder(&folder);
        }
    }

    pub(super) fn save_all(files: &ProjectFiles) {
        let Some(store) = storage() else {
            return;
        };
        let songs = collect_library(&*files.library);
        let _ = store.set_item(KEY_SONGS, &serialize_items(&songs));
        let user = collect_library(&files.user_copies);
        let _ = store.set_item(KEY_USER, &serialize_items(&user));
    }

    pub(super) fn restore_all(files: &mut ProjectFiles) {
        let Some(store) = storage() else {
            return;
        };
        let mut restored_any = false;

        if let Ok(Some(raw)) = store.get_item(KEY_SONGS) {
            for (path, bytes) in deserialize_items(&raw) {
                if let Some(mem) = (&mut *files.library as &mut dyn std::any::Any)
                    .downcast_mut::<MemoryLibrary>()
                {
                    ensure_parent_folders(mem, &path);
                    let _ = mem.put(path, &bytes);
                    restored_any = true;
                } else if let Some(name) = path.file_name().and_then(|n| n.to_str())
                    && files.library.store(name, &bytes).is_ok()
                {
                    restored_any = true;
                }
            }
        }

        if let Ok(Some(raw)) = store.get_item(KEY_USER) {
            for (path, bytes) in deserialize_items(&raw) {
                ensure_parent_folders(&mut files.user_copies, &path);
                let _ = files.user_copies.put(path, &bytes);
                restored_any = true;
            }
        }

        if restored_any {
            files.library_changes += 1;
        }
    }
}

#[cfg(test)]
pub(crate) mod mem;
#[cfg(test)]
pub(crate) mod tests;
