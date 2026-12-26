//! The start screen: new document, open a file, sample picture and recent files.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

use rattlecraft_engine::color::Rgba8;
use rattlecraft_engine::session::StudioSession;
use rattlecraft_engine::studio5::psd;
use rune::{El, Tx, col, el, row, text};

use crate::app::AppState;
use crate::dialogs::preferences::short_folder;
use crate::geometry::Rect;
use crate::render;
use crate::ui::tokens::*;
use crate::ui::{Button, Look, Ui, icons, measure};

const W: f32 = 640.0;
const ROW: f32 = 48.0;
const ROWS: usize = 8;
/// Size of the small pictures in the list.
const PICTURE: [f32; 2] = [48.0, 36.0];
/// A larger file has no picture in the list, because it takes too long to read.
/// A PSD or PSB file is the exception: its picture comes from the merged image
/// alone (`psd::preview_shared` decodes sampled rows, no layer), so a large
/// layered file still gets a picture without opening the document.
const LARGEST_FILE: u64 = 40_000_000;
const LARGEST_PSD: u64 = 128_000_000;

/// The small picture of a file.
#[derive(Clone)]
enum Small {
    /// The one worker reads the file now, or it waits in the queue.
    Reads,
    /// The file has no picture, or the file does not exist.
    None,
    Ready([u32; 2], Vec<u8>),
}

/// All pictures, the queue of files that wait for one, and whether the single
/// worker runs. One worker for the whole list: opening every recent file at
/// once (the old behaviour) decoded up to eight documents in parallel on a
/// phone, next to whatever document is already open.
#[derive(Default)]
struct Pictures {
    done: HashMap<PathBuf, Small>,
    queue: VecDeque<PathBuf>,
    working: bool,
}

static PICTURES: LazyLock<Mutex<Pictures>> = LazyLock::new(Mutex::default);

fn read_picture(path: &Path) -> Small {
    let Some(size) = crate::platform::size(path) else { return Small::None };
    if size > LARGEST_PSD {
        return Small::None;
    }
    let Ok(bytes) = crate::platform::read(path) else { return Small::None };
    if bytes.starts_with(b"8BPS") {
        // Merged image only, sampled rows: a few megabytes at any canvas size,
        // and no layer of the document is decoded for a list picture.
        let Ok(preview) = psd::preview_shared(Arc::new(bytes), 96) else { return Small::None };
        if preview.w == 0 || preview.h == 0 || preview.data.len() != preview.w as usize * preview.h as usize * 4 {
            return Small::None;
        }
        return Small::Ready([preview.w, preview.h], preview.data);
    }
    if size > LARGEST_FILE {
        return Small::None;
    }
    let mut s = StudioSession::new_blank("", 1, 1, Rgba8::transparent());
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if s.open_bytes(&name, &bytes, None).is_err() {
        return Small::None;
    }
    let doc = [s.doc.w.max(1), s.doc.h.max(1)];
    // Two pixels for each point, for screens with a high resolution.
    let k = (PICTURE[0] * 2.0 / doc[0] as f32).min(PICTURE[1] * 2.0 / doc[1] as f32);
    let (size, data) = render::thumbnail(&s.composite_output(), [0, 0], doc, doc.map(|v| ((v as f32 * k).round() as u32).max(2)));
    Small::Ready(size, data)
}

/// The worker: takes one file after the other from the queue until it is empty.
fn work_queue() {
    loop {
        let next = {
            let Ok(mut all) = PICTURES.lock() else { return };
            match all.queue.pop_front() {
                Some(path) => path,
                None => {
                    all.working = false;
                    return;
                }
            }
        };
        // A damaged file must not leave the row in the state "reads", and must
        // not stop the pictures of the files after it.
        let picture = std::panic::catch_unwind(|| read_picture(&next)).unwrap_or(Small::None);
        if let Ok(mut all) = PICTURES.lock() {
            // The list of recent files is short; old pictures do not pile up.
            if all.done.len() > 32 {
                all.done.retain(|_, s| matches!(s, Small::Reads));
            }
            all.done.insert(next, picture);
        }
    }
}

/// The picture of a recent file. The single worker reads the files one after
/// the other, so the window does not wait and the phone never decodes several
/// documents at the same time for this list.
fn picture(ui: &Ui, path: &Path) -> Small {
    let start_worker = {
        let Ok(mut all) = PICTURES.lock() else { return Small::None };
        if let Some(s) = all.done.get(path) {
            return s.clone();
        }
        all.done.insert(path.to_path_buf(), Small::Reads);
        all.queue.push_back(path.to_path_buf());
        if ui.s.headless {
            // Without a window the picture is ready at once (tests, scenes).
            false
        } else if all.working {
            false
        } else {
            all.working = true;
            true
        }
    };
    if ui.s.headless {
        work_queue();
        return PICTURES.lock().ok().and_then(|all| all.done.get(path).cloned()).unwrap_or(Small::None);
    }
    if start_worker {
        crate::platform::spawn(work_queue);
    }
    Small::Reads
}

fn open_recent(st: &mut AppState, path: &Path) {
    if crate::platform::exists(path) {
        // The picture can be different after the person works on the file.
        if let Ok(mut all) = PICTURES.lock() {
            all.done.remove(path);
            all.queue.retain(|p| p != path);
        }
        st.open_file(path);
    } else {
        st.recent.retain(|p| p != path);
        crate::prefs::save(st);
        st.error("This file does not exist any more. It is removed from the list.");
    }
}

fn file_row(ui: &Ui, i: usize, path: &Path) -> El {
    let t = ui.t;
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let folder = path.parent().map(short_folder).unwrap_or_default();
    let exists = crate::platform::exists(path);
    let frame = row().size(PICTURE[0], PICTURE[1]).center();
    let image = match picture(ui, path) {
        Small::Ready(size, data) => {
            let k = (PICTURE[0] / size[0].max(1) as f32).min(PICTURE[1] / size[1].max(1) as f32);
            let (w, h) = ((size[0] as f32 * k).round().max(2.0), (size[1] as f32 * k).round().max(2.0));
            frame.child(ui.thumb(&render::to_pixels((size, data)), w, h))
        }
        _ => frame.radius(3.0).fill(t.control).child(ui.icon(&icons::IMAGE, 16.0, t.text3)),
    };
    let (to_open, to_forget) = (path.to_path_buf(), path.to_path_buf());
    let help = if exists { path.display().to_string() } else { "This file does not exist any more.".to_string() };
    row()
        .w(W)
        .h(ROW)
        .items_center()
        .child(
            row()
                .key(format!("recent-{i}"))
                .role("button")
                .w(W - 32.0)
                .h(ROW)
                .px(8.0)
                .gap(12.0)
                .radius(size::R_BUTTON)
                .items_center()
                .hover(t.hover)
                .hit()
                .help(help)
                .on_press(move |st: &mut AppState| open_recent(st, &to_open))
                .child(image)
                .child(
                    col()
                        .gap(3.0)
                        .child(text(measure::fit_middle(&name, W - 140.0, 12.0, 500.0)).font(TY_MED).color(if exists { t.text } else { t.text3 }))
                        .child(text(measure::fit_middle(&folder, W - 140.0, 11.0, 450.0)).font(TY_SMALL).color(t.text3)),
                ),
        )
        .child(el().size(8.0, 1.0))
        .child(ui.icon_btn_sm(format!("recent-forget-{i}"), &icons::CLOSE, "Remove from the list", Look::Idle).on_press(move |st: &mut AppState| {
            st.recent.retain(|p| *p != to_forget);
            crate::prefs::save(st);
        }))
}

/// The keys that help most on this screen.
fn tips(ui: &Ui) -> El {
    let t = ui.t;
    let mut line = row().w(W).h(20.0).gap(24.0).items_center();
    for (id, name) in [("file.new", "New document"), ("file.open", "Open a file"), ("edit.search", "Search all commands")] {
        let Some(keys) = crate::keymap::shortcut(id) else { continue };
        line = line
            .child(row().gap(6.0).items_center().child(text(keys).font(TY_SMALL_MED).color(t.text2)).child(text(name).font(TY_SMALL).color(t.text3)));
    }
    line
}

pub fn view(ui: &Ui, area: Rect) -> El {
    let t = ui.t;
    // The list uses the free height, so that the tips are always visible.
    let top = (area.h * 0.14).round().clamp(24.0, 140.0);
    let rows = (((area.h - top - 240.0) / ROW).floor().max(1.0) as usize).min(ROWS);
    let recent: Vec<&PathBuf> = ui.s.recent.iter().take(rows).collect();
    let mut list = col().w(W);
    if recent.is_empty() {
        list = list.child(ui.hint("Files that you open or save are listed here."));
    }
    for (i, p) in recent.into_iter().enumerate() {
        list = list.child(file_row(ui, i, p));
    }
    let buttons = row()
        .gap(8.0)
        .child(ui.btn("home-new", "New document", Button::Primary).on_press(|st: &mut AppState| {
            st.cmd("file.new");
        }))
        .child(ui.btn("home-open", "Open…", Button::Secondary).on_press(|st: &mut AppState, tx: &mut Tx| {
            st.cmd_tx("file.open", tx);
        }))
        .child(
            ui.btn("home-sample", "Open sample picture", Button::Quiet).on_press(|st: &mut AppState| st.add_doc(StudioSession::new_showcase_doc())),
        );
    let column = col()
        .absolute(((area.w - W) * 0.5).round(), top)
        .w(W)
        .child(row().h(28.0).items_center().child(text("RattleCraft").font(TY_HEAD).color(t.text)))
        .child(row().h(24.0).items_center().child(ui.hint("Photo editor")))
        .child(ui.gap(16.0))
        .child(buttons)
        .child(ui.gap(32.0))
        .child(ui.section("Recent files"))
        .child(list)
        .child(ui.gap(24.0))
        .child(tips(ui));
    // A file that opens in the background shows its progress and Cancel here
    // too; the status bar with the same line is not on the start screen.
    let column = match crate::jobs::line(ui) {
        Some(line) => column.child(ui.gap(16.0)).child(line),
        None => column,
    };
    el().key("home").absolute(area.x, area.y).size(area.w, area.h).fill(t.stage).child(column)
}

pub fn scenes() -> Vec<crate::scenes::Scene> {
    vec![
        ("home-empty", |st| {
            st.home = true;
            st.recent.clear();
        }),
        ("home-recent", |st| {
            let dir = crate::dialogs::path::sample_folder("home");
            st.home = true;
            st.recent = ["Harbor at night.png", "Meadow.png", "Old town.png", "Removed file.psd"].iter().map(|n| dir.join(n)).collect();
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_does_not_exist_leaves_the_list() {
        let dir = crate::dialogs::path::sample_folder("home-test");
        let mut st = AppState::new(true);
        st.home = true;
        let (gone, here) = (dir.join("gone.png"), dir.join("Meadow.png"));
        st.recent = vec![gone.clone(), here.clone()];
        open_recent(&mut st, &gone);
        assert!(st.home && !st.recent.contains(&gone));
        open_recent(&mut st, &here);
        assert!(!st.home);
        assert_eq!([st.session().doc.w, st.session().doc.h], [48, 32]);
    }

    #[test]
    fn a_file_has_a_small_picture_and_other_data_has_none() {
        let dir = crate::dialogs::path::sample_folder("home-picture");
        let Small::Ready(size, data) = read_picture(&dir.join("Meadow.png")) else { panic!("no picture") };
        assert_eq!(data.len(), (size[0] * size[1] * 4) as usize);
        let text = dir.join("text.png");
        std::fs::write(&text, b"this is not a picture").unwrap();
        assert!(matches!(read_picture(&text), Small::None));
        assert!(matches!(read_picture(&dir), Small::None));
    }

    #[test]
    fn a_psd_picture_comes_from_the_merged_image_and_the_queue_drains() {
        let dir = crate::dialogs::path::sample_folder("home-psd-picture");
        let psd = dir.join("Layers.psd");
        let mut s = StudioSession::new_blank("Layers", 64, 40, Rgba8::new(200, 30, 30, 255));
        s.dirty = false;
        s.save_path(&psd, &serde_json::json!({})).unwrap();
        let Small::Ready(size, data) = read_picture(&psd) else { panic!("no PSD picture") };
        assert!(size[0] <= 96 && size[1] <= 96 && data.len() == (size[0] * size[1] * 4) as usize);
        // The queue takes the files one after the other and ends not working.
        {
            let mut all = PICTURES.lock().unwrap();
            all.queue = [psd.clone(), dir.join("Meadow.png"), dir.join("gone.png")].into_iter().collect();
            all.working = true;
        }
        work_queue();
        let all = PICTURES.lock().unwrap();
        assert!(!all.working && all.queue.is_empty());
        assert!(matches!(all.done.get(&psd), Some(Small::Ready(..))));
        assert!(matches!(all.done.get(&dir.join("gone.png")), Some(Small::None)));
    }
}
