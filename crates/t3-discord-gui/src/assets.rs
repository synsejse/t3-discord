//! The images on the card, as Discord serves them.
//!
//! Art assets live on Discord's servers under the application, so the monitor
//! downloads them (anonymously, from Discord's public CDN) to show the card
//! with the real pictures. Until an image arrives, or when it cannot be
//! found, the monitor falls back to a drawn stand-in.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

/// How long to wait before asking Discord again for something it did not have.
const RETRY: Duration = Duration::from_secs(60);
const SIZE: u32 = 256;

enum Slot {
    Loading,
    Ready(egui::TextureHandle),
    Missing(Instant),
}

type Key = (String, String);

pub struct Assets {
    slots: Arc<Mutex<HashMap<Key, Slot>>>,
    jobs: mpsc::Sender<Key>,
}

impl Assets {
    pub fn spawn(ctx: egui::Context) -> Self {
        let slots = Arc::new(Mutex::new(HashMap::new()));
        let (jobs, queue) = mpsc::channel::<Key>();
        let shared = slots.clone();
        thread::Builder::new()
            .name("discord-assets".into())
            .spawn(move || Fetcher::default().run(&ctx, &shared, queue))
            .expect("spawn asset fetcher");
        Self { slots, jobs }
    }

    /// The image `key` (an asset name or an https address) of `application`,
    /// if it has been downloaded. Starts the download otherwise.
    pub fn get(&self, application: &str, key: &str) -> Option<egui::TextureHandle> {
        let (application, key) = (application.trim(), key.trim());
        if application.is_empty() || key.is_empty() {
            return None;
        }
        let id = (application.to_owned(), key.to_owned());
        let mut slots = self.slots.lock().unwrap();
        match slots.get(&id) {
            Some(Slot::Ready(texture)) => return Some(texture.clone()),
            Some(Slot::Loading) => return None,
            Some(Slot::Missing(at)) if at.elapsed() < RETRY => return None,
            _ => {}
        }
        slots.insert(id.clone(), Slot::Loading);
        let _ = self.jobs.send(id);
        None
    }
}

#[derive(Default)]
struct Fetcher {
    /// application → (asset name → asset id), with when it was listed.
    lists: HashMap<String, (Instant, HashMap<String, String>)>,
}

impl Fetcher {
    fn run(mut self, ctx: &egui::Context, slots: &Mutex<HashMap<Key, Slot>>, queue: mpsc::Receiver<Key>) {
        let Ok(http) = reqwest::blocking::Client::builder()
            .user_agent("t3-discord")
            .timeout(Duration::from_secs(15))
            .build()
        else {
            return;
        };
        for id in queue {
            let slot = match self.fetch(&http, &id.0, &id.1) {
                Some(image) => {
                    let name = format!("discord-asset/{}/{}", id.0, id.1);
                    Slot::Ready(ctx.load_texture(name, image, egui::TextureOptions::LINEAR))
                }
                None => Slot::Missing(Instant::now()),
            };
            slots.lock().unwrap().insert(id, slot);
            ctx.request_repaint();
        }
    }

    fn fetch(&mut self, http: &reqwest::blocking::Client, application: &str, key: &str) -> Option<egui::ColorImage> {
        let url = if key.starts_with("https://") {
            key.to_owned()
        } else {
            let asset = self.asset_id(http, application, key)?;
            format!("https://cdn.discordapp.com/app-assets/{application}/{asset}.png?size={SIZE}")
        };
        let bytes = http.get(url).send().ok()?.error_for_status().ok()?.bytes().ok()?;
        let image = eframe::icon_data::from_png_bytes(&bytes).ok()?;
        Some(egui::ColorImage::from_rgba_unmultiplied(
            [image.width as usize, image.height as usize],
            &image.rgba,
        ))
    }

    fn asset_id(&mut self, http: &reqwest::blocking::Client, application: &str, name: &str) -> Option<String> {
        let fresh = |listed: &Instant| listed.elapsed() < RETRY;
        let known = self.lists.get(application).filter(|(listed, assets)| assets.contains_key(name) || fresh(listed));
        if known.is_none() {
            #[derive(serde::Deserialize)]
            struct Asset {
                id: String,
                name: String,
            }
            let url = format!("https://discord.com/api/v10/oauth2/applications/{application}/assets");
            let assets: Vec<Asset> = http.get(url).send().ok()?.error_for_status().ok()?.json().ok()?;
            let assets = assets.into_iter().map(|a| (a.name, a.id)).collect();
            self.lists.insert(application.to_owned(), (Instant::now(), assets));
        }
        self.lists.get(application)?.1.get(name).cloned()
    }
}
