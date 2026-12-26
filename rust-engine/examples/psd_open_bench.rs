//! Opens a PSD file and reports time and resident memory for each phase.
//!
//! ```text
//! cargo run --release --example psd_open_bench -- big.psd
//! ```
//!
//! The phases are the ones a phone runs when a person opens a file: decode the
//! layers, draw the first composite, draw it again (the tile cache should make
//! this cheap), and draw after one layer changes visibility.

use std::time::Instant;

use rattlecraft_engine::rt_core::color::Rgba8;
use rattlecraft_engine::session::StudioSession;

fn rss_mb() -> f64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let kb = |key: &str| {
        status
            .lines()
            .find_map(|l| l.strip_prefix(key))
            .and_then(|v| v.split_whitespace().next())
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0)
    };
    kb("VmRSS:") / 1024.0
}

fn peak_mb() -> f64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    status
        .lines()
        .find_map(|l| l.strip_prefix("VmHWM:"))
        .and_then(|v| v.split_whitespace().next())
        .and_then(|v| v.parse::<f64>().ok())
        .unwrap_or(0.0)
        / 1024.0
}

fn main() {
    let path = std::env::args().nth(1).expect("usage: psd_open_bench <file.psd>");
    let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    println!("file: {path} ({:.1} MB)  rss {:.0} MB", size as f64 / 1e6, rss_mb());
    // The preflight a phone runs before decoding: estimate + sampled preview.
    let bytes = std::sync::Arc::new(std::fs::read(&path).unwrap_or_default());
    if let Ok(est) = rattlecraft_engine::studio5::psd::estimate(&bytes) {
        println!(
            "estimate: retained {:.0} MB (layers {:.0}, masks {:.0}, vector {:.0}, alpha {:.0}) peak {:.0} MB merged {:.0} MB records {}",
            est.retained() as f64 / 1e6,
            est.layers as f64 / 1e6,
            est.masks as f64 / 1e6,
            est.vector_masks as f64 / 1e6,
            est.alpha_channels as f64 / 1e6,
            est.peak() as f64 / 1e6,
            est.merged as f64 / 1e6,
            est.records
        );
    }
    let t = Instant::now();
    match rattlecraft_engine::studio5::psd::preview_shared(bytes.clone(), 512) {
        Ok(p) => println!("preview 512: {:?}  {}x{}  rss {:.0} MB peak {:.0} MB", t.elapsed(), p.w, p.h, rss_mb(), peak_mb()),
        Err(e) => println!("preview FAILED after {:?}: {e}", t.elapsed()),
    }
    drop(bytes);
    let mut s = StudioSession::new_blank("Untitled", 1, 1, Rgba8::transparent());
    let t = Instant::now();
    match s.open_path(&path) {
        Ok(()) => println!(
            "open: {:?}  {}x{}  {} layers  rss {:.0} MB  peak {:.0} MB  history {:.0} MB  warnings {:?}",
            t.elapsed(),
            s.doc.w,
            s.doc.h,
            s.doc.layers.len(),
            rss_mb(),
            peak_mb(),
            s.history.memory_used() as f64 / 1e6,
            s.v5.psd.warnings
        ),
        Err(e) => {
            println!("open FAILED after {:?}: {e}  rss {:.0} MB peak {:.0} MB", t.elapsed(), rss_mb(), peak_mb());
            return;
        }
    }
    for round in 1..=3 {
        let t = Instant::now();
        let flat = s.composite_rgba();
        let stats = s.v5.compositor.cache.stats();
        println!(
            "composite {round}: {:?}  {}x{}  rss {:.0} MB peak {:.0} MB  cache {:.0}/{:.0} MB hits {} misses {}",
            t.elapsed(),
            flat.w,
            flat.h,
            rss_mb(),
            peak_mb(),
            stats.bytes as f64 / 1e6,
            stats.limit as f64 / 1e6,
            stats.hits,
            stats.misses
        );
        std::hint::black_box(&flat.data);
    }
    let t = Instant::now();
    let prev = s.composite_preview(512);
    println!("composite preview 512: {:?}  {}x{}  rss {:.0} MB peak {:.0} MB", t.elapsed(), prev.w, prev.h, rss_mb(), peak_mb());
    std::hint::black_box(&prev.data);
    if let Some(l) = s.doc.layers.iter_mut().find(|l| l.has_pixels) {
        l.flags.visible = !l.flags.visible;
    }
    let t = Instant::now();
    let flat = s.composite_rgba();
    println!("composite after visibility toggle: {:?}  rss {:.0} MB peak {:.0} MB", t.elapsed(), rss_mb(), peak_mb());
    std::hint::black_box(&flat.data);
}
