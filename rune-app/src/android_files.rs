//! Android file access through the Storage Access Framework.
//!
//! Android has no path-based file dialogs: Rune refuses `Tx::open_file` /
//! `Tx::save_file` there and offers handle-based `Tx::pick_file` /
//! `Tx::pick_save_file` instead, backed by `content://` documents. The rest of
//! the application (the same code as the desktop program) works with real
//! paths, so this module bridges the two:
//!
//! - Open: the picked document is streamed into the app-private `imports`
//!   folder and that path is handed to the application.
//! - Save/export: the application writes to a staging path in the app-private
//!   `exports` folder; the bytes are then copied to the document the person
//!   chose. The handle is registered *before* the application writes, and
//!   `sync_exports` (called from the app poll) copies the staging file to the
//!   chosen document whenever it appears or changes. That covers writes that
//!   happen later or asynchronously, and plain Save keeps updating the chosen
//!   file during the session.
//!
//! A staging path without a registered handle is invisible to the person:
//! it lives in the app-private folder. [`needs_picker`] tells the save code
//! when a document sits on such a path, so Save asks for a place instead of
//! silently writing where nobody can find the file.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use rune::{FileDialogOptions, FileHandle, Tx};

use crate::app::{AppState, FileKind, Picked};

struct Export {
    handle: FileHandle,
    /// Name the person sees, for messages.
    name: String,
    synced: Option<(u64, SystemTime)>,
    /// Consecutive failed copies; the error is reported once, then retried
    /// quietly so a transient failure does not spam messages.
    failures: u32,
}

fn exports() -> &'static Mutex<HashMap<PathBuf, Export>> {
    static EXPORTS: OnceLock<Mutex<HashMap<PathBuf, Export>>> = OnceLock::new();
    EXPORTS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn errors() -> &'static Mutex<Vec<String>> {
    static ERRORS: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
    ERRORS.get_or_init(|| Mutex::new(Vec::new()))
}

/// Messages from failed copies, for the application poll to show.
pub fn take_errors() -> Vec<String> {
    std::mem::take(&mut *errors().lock().unwrap_or_else(|e| e.into_inner()))
}

/// The app-private folder for this kind of staging file, created on demand.
fn staging_dir(kind: &str) -> Option<PathBuf> {
    let dir = rune::android::files_dir()?.join(kind);
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

/// The folder exports are staged in, for code that needs a default folder.
pub fn exports_dir() -> Option<PathBuf> {
    staging_dir("exports")
}

/// True if `path` is one of our staging files (imports or exports). Such a
/// file is only visible to the person through a registered handle.
pub fn is_staging(path: &Path) -> bool {
    let Some(base) = rune::android::files_dir() else { return false };
    path.starts_with(base.join("imports")) || path.starts_with(base.join("exports"))
}

/// True if a chosen document is registered for this staging path, so writes
/// to it really reach the person's file.
pub fn is_registered(path: &Path) -> bool {
    exports().lock().unwrap_or_else(|e| e.into_inner()).contains_key(path)
}

/// True if saving to `path` would write where the person cannot see it:
/// a staging path (for example an imported document) with no chosen
/// document behind it. Save must ask for a place instead.
pub fn needs_picker(path: &Path) -> bool {
    is_staging(path) && !is_registered(path)
}

/// A file name that is safe inside the staging folder and keeps its extension,
/// because the application decides the format from the extension.
fn safe_name(name: &str, fallback_ext: Option<&str>) -> String {
    let clean: String = name
        .chars()
        .map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c })
        .collect();
    let clean = clean.trim().trim_matches('.').trim().to_string();
    let clean = if clean.is_empty() { "Untitled".to_string() } else { clean };
    match (Path::new(&clean).extension(), fallback_ext) {
        (None, Some(ext)) if !ext.is_empty() => format!("{clean}.{ext}"),
        _ => clean,
    }
}

/// A staging path for `name` that no other chosen document already uses, so
/// two exports with the same name do not overwrite each other's staging
/// file (and with it, the wrong chosen document).
fn unique_staging_path(dir: &Path, name: &str) -> PathBuf {
    let map = exports().lock().unwrap_or_else(|e| e.into_inner());
    let first = dir.join(name);
    if !map.contains_key(&first) {
        return first;
    }
    let path = Path::new(name);
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    for n in 2..1000 {
        let candidate = dir.join(format!("{stem} ({n}){ext}"));
        if !map.contains_key(&candidate) {
            return candidate;
        }
    }
    first
}

fn stamp(path: &Path) -> Option<(u64, SystemTime)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()?))
}

fn copy_to_handle(path: &Path, handle: &FileHandle) -> Result<u64, String> {
    let mut from = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut to = handle.writer().map_err(|e| e.to_string())?;
    let n = std::io::copy(&mut from, &mut to).map_err(|e| e.to_string())?;
    to.flush().map_err(|e| e.to_string())?;
    drop(to);
    Ok(n)
}

/// Copies staging files that appeared or changed since the last sync to
/// their chosen documents. Called from the application poll; cheap when
/// nothing changed. A failed copy is reported once and retried on later
/// polls, so the file still lands when the failure was transient.
pub fn sync_exports() {
    let mut map = exports().lock().unwrap_or_else(|e| e.into_inner());
    for (path, export) in map.iter_mut() {
        let now = stamp(path);
        if now.is_none() || now == export.synced {
            continue;
        }
        match copy_to_handle(path, &export.handle) {
            Ok(_) => {
                export.synced = stamp(path);
                export.failures = 0;
            }
            Err(e) => {
                export.failures += 1;
                if export.failures == 1 {
                    errors()
                        .lock()
                        .unwrap_or_else(|err| err.into_inner())
                        .push(format!("{} could not be written to the chosen place: {e}", export.name));
                }
            }
        }
    }
}

/// Shows the Android document picker for one file request and answers the
/// application with a real path, exactly like the desktop dialog does.
pub fn ask(
    st: &mut AppState,
    tx: &mut Tx,
    kind: FileKind,
    options: FileDialogOptions,
    answer: impl FnOnce(&mut AppState, Picked) + 'static,
) {
    match kind {
        FileKind::Open => {
            tx.pick_file(options, move |st: &mut AppState, result, _| match result {
                Ok(Some(handle)) => match import(&handle) {
                    Ok(path) => answer(st, Picked::Path(path)),
                    Err(e) => {
                        st.error(format!("The file could not be opened: {e}"));
                        answer(st, Picked::Cancelled);
                    }
                },
                Ok(None) => answer(st, Picked::Cancelled),
                Err(e) => {
                    st.error(format!("The file picker could not open: {e}"));
                    answer(st, Picked::Cancelled);
                }
            });
        }
        FileKind::Save => {
            let suggested = options.file_name.clone();
            tx.pick_save_file(options, move |st: &mut AppState, result, _| match result {
                Ok(Some(handle)) => {
                    let ext = suggested
                        .as_deref()
                        .and_then(|n| Path::new(n).extension())
                        .and_then(|e| e.to_str());
                    let name = safe_name(handle.name(), ext);
                    let Some(dir) = staging_dir("exports") else {
                        st.error("The app folder is not available, so the file is not saved.");
                        return answer(st, Picked::Cancelled);
                    };
                    let path = unique_staging_path(&dir, &name);
                    // Register the chosen document before the application
                    // writes: whenever the staging file appears or changes
                    // (now, later, or from a background job), the poll copies
                    // it to the chosen place. The old code only copied when
                    // the file already existed right after the answer, and
                    // silently dropped the handle otherwise.
                    exports().lock().unwrap_or_else(|e| e.into_inner()).insert(
                        path.clone(),
                        Export { handle: handle.clone(), name: name.clone(), synced: None, failures: 0 },
                    );
                    answer(st, Picked::Path(path.clone()));
                    // The common case writes synchronously in the answer;
                    // copy at once and tell the person it really saved.
                    if path.is_file() {
                        match copy_to_handle(&path, &handle) {
                            Ok(n) => {
                                if let Some(export) =
                                    exports().lock().unwrap_or_else(|e| e.into_inner()).get_mut(&path)
                                {
                                    export.synced = stamp(&path);
                                    export.failures = 0;
                                }
                                st.info(format!("Saved {name} ({})", crate::dialogs::path::bytes_label(n as usize)));
                            }
                            Err(e) => {
                                st.error(format!("{name} could not be written to the chosen place: {e}"));
                            }
                        }
                    }
                }
                Ok(None) => answer(st, Picked::Cancelled),
                Err(e) => {
                    st.error(format!("The save picker could not open: {e}"));
                    answer(st, Picked::Cancelled);
                }
            });
        }
        // Android has no folder path to give the application; the caller shows
        // its message and the person types the folder instead.
        FileKind::Folder => answer(st, Picked::NoDialog),
    }
}

/// Streams a picked document into the app-private imports folder.
fn import(handle: &FileHandle) -> Result<PathBuf, String> {
    let dir = staging_dir("imports").ok_or("the app folder is not available")?;
    // Two picked files with the same name must not overwrite each other.
    let name = safe_name(handle.name(), None);
    let mut path = dir.join(&name);
    if path.exists() {
        let stem = Path::new(&name).file_stem().unwrap_or_default().to_string_lossy().to_string();
        let ext = Path::new(&name).extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
        for n in 2.. {
            path = dir.join(format!("{stem} ({n}){ext}"));
            if !path.exists() {
                break;
            }
        }
    }
    let mut from: Box<dyn Read + Send> = handle.reader().map_err(|e| e.to_string())?;
    let mut to = std::fs::File::create(&path).map_err(|e| e.to_string())?;
    std::io::copy(&mut from, &mut to).map_err(|e| e.to_string())?;
    to.flush().map_err(|e| e.to_string())?;
    Ok(path)
}
