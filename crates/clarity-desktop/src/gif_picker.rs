//! A picker belongs to a single composer. No group credentials or chat content
//! are sent to the provider. Only an explicit search loads external content.
use image::ImageDecoder;
use std::{io::Cursor, time::Duration};
use tokio::sync::oneshot;

#[derive(Default)]
pub(super) struct Picker {
    query: String,
    results: Search,
}

struct Hit {
    url: String,
    title: String,
    preview: egui::TextureHandle,
}

type Results = Result<Vec<Hit>, &'static str>;

/// Idle or any existing search accepts Submit, replacing the receiver.
/// Queued starts one request. Only its own receiver can complete Loading
/// into Finished (including empty or failed results). No terminal states.
#[derive(Default)]
enum Search {
    #[default]
    Idle,
    Queued(String),
    Loading(oneshot::Receiver<Results>),
    Finished(Results),
}

impl Search {
    fn submit(&mut self, query: &str) {
        if !query.trim().is_empty() {
            *self = Self::Queued(query.trim().into());
        }
    }
    fn start(&mut self, rx: oneshot::Receiver<Results>) -> Option<String> {
        if !matches!(self, Self::Queued(_)) {
            return None;
        }
        let Self::Queued(q) = std::mem::replace(self, Self::Loading(rx)) else {
            unreachable!()
        };
        Some(q)
    }
    fn finish(&mut self, results: Results) {
        if matches!(self, Self::Loading(_)) {
            *self = Self::Finished(results);
        }
    }
}

impl Picker {
    pub(super) fn drive(&mut self, ctx: &egui::Context, runtime: Option<&tokio::runtime::Handle>) {
        if let Search::Loading(rx) = &mut self.results {
            match rx.try_recv() {
                Ok(r) => self.results.finish(r),
                Err(oneshot::error::TryRecvError::Closed) => {
                    self.results.finish(Err("Search interrupted"))
                }
                _ => {}
            }
        }
        if !matches!(self.results, Search::Queued(_)) {
            return;
        }
        let (mut tx, rx) = oneshot::channel();
        let Some(q) = self.results.start(rx) else {
            return;
        };
        let Some(rt) = runtime else {
            self.results.finish(Err("GIF search unavailable offline"));
            return;
        };
        let ctx = ctx.clone();
        rt.spawn(async move {
            tokio::select! {
                result=search(&ctx,q)=>{let _=tx.send(result); ctx.request_repaint();}
                _=tx.closed()=>{}
            }
        });
    }
    pub(super) fn show(&mut self, ui: &mut egui::Ui) -> Option<String> {
        let mut choice = None;
        ui.set_width(338.);
        ui.strong("Search GIFs");
        ui.small("Search terms and preview requests go to GifSnap.");
        ui.horizontal(|ui| {
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .char_limit(80)
                    .desired_width(238.)
                    .hint_text("Try “happy dance”"),
            );
            if ui.button("Search").clicked()
                || (field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
            {
                self.results.submit(&self.query);
            }
        });
        match &self.results {
            Search::Idle => {}
            Search::Queued(_) | Search::Loading(_) => {
                ui.spinner();
            }
            Search::Finished(Err(e)) => {
                ui.label(*e);
            }
            Search::Finished(Ok(items)) if items.is_empty() => {
                ui.label("No GIFs found. Try another search.");
            }
            Search::Finished(Ok(items)) => {
                for row in items.chunks(3) {
                    ui.horizontal(|ui| {
                        for item in row {
                            let image = egui::Image::new(&item.preview)
                                .fit_to_exact_size(egui::vec2(98., 78.))
                                .corner_radius(6);
                            if ui
                                .add(egui::Button::image(image).frame(false))
                                .on_hover_text(&item.title)
                                .clicked()
                            {
                                choice = Some(item.url.clone());
                                ui.close();
                            }
                        }
                    });
                }
            }
        }
        choice
    }
}

const FAILED: &str = "Could not load GIFs. Try again.";
async fn bytes(request: reqwest::RequestBuilder, max: usize) -> Result<Vec<u8>, &'static str> {
    let mut r = request
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|_| FAILED)?;
    let mut data = vec![];
    while let Some(chunk) = r.chunk().await.map_err(|_| FAILED)? {
        if data.len() + chunk.len() > max {
            return Err(FAILED);
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

pub(super) fn gif_url(url: &str) -> bool {
    url.strip_prefix("https://media.gifsnap.com/gifs/")
        .and_then(|s| s.strip_suffix(".gif"))
        .is_some_and(|id| {
            !id.is_empty()
                && id.len() < 160
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        })
}

async fn search(ctx: &egui::Context, q: String) -> Results {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|_| FAILED)?;
    let data = bytes(
        client
            .get("https://gifsnap.com/api/v1/gifs/search")
            .query(&[("q", q.as_str()), ("limit", "6")]),
        128 * 1024,
    )
    .await?;
    let value: serde_json::Value = serde_json::from_slice(&data).map_err(|_| FAILED)?;
    let items = value["data"].as_array().ok_or(FAILED)?;
    let mut jobs = tokio::task::JoinSet::new();
    for item in items.iter().take(6) {
        let Some(url) = item["url"].as_str().filter(|s| gif_url(s)) else {
            continue;
        };
        let title = item["title"].as_str().unwrap_or("Add GIF").to_owned();
        let url = url.to_owned();
        let request = client.get(&url);
        jobs.spawn(async move {
            let data = bytes(request, 4 * 1024 * 1024).await.ok()?;
            let image = tokio::task::spawn_blocking(move || {
                let decoder = image::codecs::gif::GifDecoder::new(Cursor::new(data)).ok()?;
                let (w, h) = decoder.dimensions();
                if w == 0 || h == 0 || w > 1024 || h > 1024 {
                    return None;
                }
                let img = image::DynamicImage::from_decoder(decoder)
                    .ok()?
                    .thumbnail(196, 156)
                    .to_rgba8();
                Some(egui::ColorImage::from_rgba_unmultiplied(
                    [img.width() as usize, img.height() as usize],
                    &img,
                ))
            })
            .await
            .ok()??;
            Some((url, title, image))
        });
    }
    let mut hits = vec![];
    while let Some(result) = jobs.join_next().await {
        if let Ok(Some((url, title, image))) = result {
            hits.push(Hit {
                preview: ctx.load_texture(&url, image, Default::default()),
                title,
                url,
            });
        }
    }
    if hits.is_empty() && !items.is_empty() {
        return Err(FAILED);
    }
    Ok(hits)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replacing_search_retires_previous_results() {
        let mut s = Search::default();
        s.submit(" ");
        assert!(matches!(s, Search::Idle));
        s.submit(" hi ");
        let (tx, rx) = oneshot::channel();
        assert_eq!(s.start(rx).as_deref(), Some("hi"));
        s.submit("bye");
        assert!(tx.is_closed());
        s.finish(Err(FAILED));
        assert_eq!(s.start(oneshot::channel().1).as_deref(), Some("bye"));
        s.finish(Ok(vec![]));
        assert!(matches!(s, Search::Finished(Ok(_))));
        s.submit("again");
        s.start(oneshot::channel().1);
        s.finish(Err(FAILED));
        assert!(matches!(s, Search::Finished(Err(_))));
    }
    #[test]
    fn previews_only_load_provider_gifs() {
        assert!(gif_url("https://media.gifsnap.com/gifs/a_1.gif"));
        assert!(!gif_url("https://media.gifsnap.com/gifs/../a.gif"));
        assert!(!gif_url("https://other.example/gifs/a.gif"));
    }
    #[tokio::test]
    #[ignore = "live GifSnap search"]
    async fn live_search() {
        assert!(
            !search(&egui::Context::default(), "hello".into())
                .await
                .unwrap()
                .is_empty()
        );
    }
}
