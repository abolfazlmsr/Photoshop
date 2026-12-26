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
//!   chose. The handle is remembered, and `sync_exports` (called from the app
//!   poll) copies later saves of the same staging path to the same document,
//!   so plain Save keeps updating the chosen file during the session.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use rune::{FileDialogOptions, FileHandle, Tx};

use crate::app::{AppState, FileKind, Picked};

struct Export {
    handle: FileHandle,
    synced: Option<(u64, SystemTime)>,
}

fn exports() -> &'static Mutex<HashMap<PathBuf, Export>> {
    static EXPORTS: OnceLock<Mutex<HashMap<PathBuf, Export>>> = OnceLock::new();
    EXPORTS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The app-private folder for this kind of staging file, created on demand.
fn staging_dir(kind: &str) -> Option<PathBuf> {
    let dir = rune::android::files_dir()?.join(kind);
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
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

fn stamp(path: &Path) -> Option<(u64, SystemTime)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()?))
}

fn copy_to_handle(path: &Path, handle: &FileHandle) -> Result<(), String> {
    let mut from = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut to = handle.writer().map_err(|e| e.to_string())?;
    std::io::copy(&mut from, &mut to).map_err(|e| e.to_string())?;
    to.flush().map_err(|e| e.to_string())
}

/// Copies staging files that changed since the last sync to their chosen
/// documents. Called from the application poll; cheap when nothing changed.
pub fn sync_exports() {
    let mut map = exports().lock().unwrap_or_else(|e| e.into_inner());
    for (path, export) in map.iter_mut() {
        let now = stamp(path);
        if now.is_some() && now != export.synced && copy_to_handle(path, &export.handle).is_ok() {
            export.synced = stamp(path);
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
                Err(_) => answer(st, Picked::NoDialog),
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
                    let path = dir.join(&name);
                    // The application writes the staging file synchronously in
                    // its answer; only then copy it to the chosen document.
                    answer(st, Picked::Path(path.clone()));
                    if path.is_file() {
                        match copy_to_handle(&path, &handle) {
                            Ok(()) => {
                                let synced = stamp(&path);
                                exports()
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .insert(path, Export { handle, synced });
                            }
                            Err(e) => st.error(format!("The file could not be written: {e}")),
                        }
                    }
                }
                Ok(None) => answer(st, Picked::Cancelled),
                Err(_) => answer(st, Picked::NoDialog),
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
    let path = dir.join(safe_name(handle.name(), None));
    let mut from: Box<dyn Read + Send> = handle.reader().map_err(|e| e.to_string())?;
    let mut to = std::fs::File::create(&path).map_err(|e| e.to_string())?;
    std::io::copy(&mut from, &mut to).map_err(|e| e.to_string())?;
    to.flush().map_err(|e| e.to_string())?;
    Ok(path)
}
