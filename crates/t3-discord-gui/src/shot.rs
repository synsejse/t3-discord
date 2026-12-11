//! Developer aid: render one page to a PNG and exit, for reviewing the design
//! and for README screenshots.
//!
//! `T3_DISCORD_GUI_SHOT=/path/out.png` turns it on. Optional companions:
//! `T3_DISCORD_GUI_TAB` (today, account, wording, discord, privacy, advanced),
//! `T3_DISCORD_GUI_THEME` (light, dark), `T3_DISCORD_GUI_SIZE` (e.g. `860x1200`),
//! `T3_DISCORD_GUI_PREVIEW` (working, waiting, idle), `T3_DISCORD_GUI_SCROLL`
//! (how far down the page to scroll, in points) and `T3_DISCORD_GUI_DEMO=1`
//! (made-up activity instead of your own threads; see [`crate::demo`] for
//! the other states it can show).

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

pub struct Shot {
    path: PathBuf,
    started: Instant,
    requested: bool,
    done: Arc<AtomicBool>,
}

pub fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// How far down to scroll the page.
pub fn scroll() -> Option<f32> {
    var("T3_DISCORD_GUI_SCROLL")?.parse().ok()
}

/// Window size override as `WIDTHxHEIGHT`.
pub fn size() -> Option<[f32; 2]> {
    let v = var("T3_DISCORD_GUI_SIZE")?;
    let (w, h) = v.split_once('x')?;
    Some([w.parse().ok()?, h.parse().ok()?])
}

impl Shot {
    pub fn from_env() -> Option<Self> {
        Some(Self {
            path: var("T3_DISCORD_GUI_SHOT")?.into(),
            started: Instant::now(),
            requested: false,
            done: Arc::default(),
        })
    }

    /// Call once per frame. Waits for the service status to arrive, takes the
    /// screenshot, then closes the window.
    pub fn tick(&mut self, ctx: &egui::Context) {
        if self.done.load(Ordering::Relaxed) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if !self.requested && self.started.elapsed() > Duration::from_millis(2500) {
            self.requested = true;
            let (path, done, repaint) = (self.path.clone(), self.done.clone(), ctx.clone());
            ctx.request_screenshot(move |image| {
                if let Err(e) = save(&path, &image) {
                    eprintln!("could not write {}: {e}", path.display());
                }
                done.store(true, Ordering::Relaxed);
                repaint.request_repaint();
            });
        }
        ctx.request_repaint_after(Duration::from_millis(100));
    }
}

fn save(path: &std::path::Path, image: &egui::ColorImage) -> Result<(), Box<dyn std::error::Error>> {
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut encoder = png::Encoder::new(file, image.width() as u32, image.height() as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(image.as_raw())?;
    Ok(())
}
