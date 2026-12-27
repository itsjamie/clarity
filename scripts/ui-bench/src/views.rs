//! Native GPUI elements with optional caching of unchanged panes.
use std::{
    borrow::Cow,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    AnyElement, AnyWindowHandle, App, AsyncApp, Context, Div, EmptyView, Entity, RenderImage,
    StyleRefinement, Window, WindowOptions, div, img, prelude::*, px, rgb, size,
};
use image::{Frame, RgbaImage};

use crate::{Capture, scene::*};

fn column() -> Div {
    div().flex().flex_col()
}

fn bar(height: f32, label: &'static str) -> Div {
    div()
        .flex()
        .items_center()
        .w_full()
        .h(px(height))
        .pl(px(16.))
        .bg(rgb(PANEL))
        .child(label)
}

fn avatar(diameter: f32, initials: &'static str) -> Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .size(px(diameter))
        .rounded_full()
        .text_size(px(13.))
        .bg(rgb(ACCENT))
        .child(initials)
}

struct Sidebar;

impl Render for Sidebar {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let rail = column()
            .pt(px(16.))
            .gap(px(8.))
            .items_center()
            .w(px(64.))
            .h_full()
            .bg(rgb(RAIL))
            .children(TILES.into_iter().enumerate().map(|(i, label)| {
                div()
                    .id(("tile", i))
                    .flex()
                    .justify_center()
                    .items_center()
                    .size(px(44.))
                    .rounded(px(11.))
                    .bg(rgb(ACCENT))
                    .child(label)
                    .on_click(|_, _, _| {})
            }));
        let names = CHANNELS.into_iter().chain(PEOPLE.map(|p| p.1));
        let list = column()
            .w(px(240.))
            .h_full()
            .bg(rgb(PANEL))
            .child(bar(44., "Weekend crew"))
            .children(names.enumerate().map(|(i, name)| {
                div()
                    .id(("row", i))
                    .flex()
                    .items_center()
                    .w_full()
                    .h(px(36.))
                    .pl(px(16.))
                    .when(i == 0, |row| row.bg(rgb(CARD)))
                    .text_color(rgb(MUTED))
                    .text_size(px(14.))
                    .child(name)
                    .on_click(|_, _, _| {})
            }));
        div().flex().size_full().child(rail).child(list)
    }
}

fn chat(chat: Chat) -> Div {
    column().size_full().children(chat.rows().map(|(i, body)| {
        let (initials, name) = PEOPLE[i % PEOPLE.len()];
        let byline = div()
            .flex()
            .items_center()
            .child(div().w(px(160.)).text_size(px(14.)).child(name))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(MUTED))
                    .child("10:45 AM"),
            );
        let row = div()
            .id(("message", i))
            .flex()
            .gap(px(12.))
            .pl(px(16.))
            .w_full()
            .on_click(|_, _, _| {});
        let message = column().child(byline).child(body);
        if let Some(width) = chat.wrap {
            row.h(px(104.))
                .pt(px(6.))
                .items_start()
                .child(avatar(32., initials).mt(px(4.)))
                .child(message.w(px(width)))
        } else {
            row.h(px(52.))
                .items_center()
                .child(avatar(32., initials))
                .child(message)
        }
    }))
}

struct Member {
    scene: Scene,
    index: usize,
    frame: usize,
}

impl Member {
    fn element(&self) -> AnyElement {
        let index = self.index;
        if let Some(frame) = self.scene.roster_frame(self.frame) {
            let (name, status) = roster(frame).nth(index).unwrap();
            return div()
                .id(("member", index))
                .flex()
                .items_center()
                .justify_between()
                .w(px(600.))
                .h(px(52.))
                .child(name)
                .child(status)
                .on_click(|_, _, _| {})
                .into_any_element();
        }
        let (initials, name) = PEOPLE[index];
        let fill = if index == self.frame % PEOPLE.len() {
            ACTIVE
        } else {
            CARD
        };
        div()
            .flex()
            .items_center()
            .justify_center()
            .w(px(244.))
            .h(px(208.))
            .child(
                column()
                    .id(("caller", index))
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .w(px(236.))
                    .h(px(200.))
                    .rounded(px(11.))
                    .bg(rgb(fill))
                    .child(avatar(56., initials))
                    .child(name)
                    .on_click(|_, _, _| {}),
            )
            .into_any_element()
    }
}

impl Render for Member {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.element()
    }
}

enum Body {
    Chat(Chat),
    Share(Arc<RenderImage>),
}

impl Render for Body {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        match self {
            Body::Chat(data) => chat(*data),
            Body::Share(frame) => div()
                .flex()
                .items_center()
                .justify_center()
                .size_full()
                .child(img(frame.clone()).w(px(960.)).h(px(540.))),
        }
    }
}

struct Board {
    scene: Scene,
    cache: bool,
    sidebar: Entity<Sidebar>,
    body: Entity<Body>,
    members: Vec<Entity<Member>>,
    frame: usize,
}

impl Board {
    fn member(&self, index: usize) -> AnyElement {
        if let Some(member) = self.members.get(index) {
            let (w, h) = if self.scene == Scene::Speaker {
                (244., 208.)
            } else {
                (600., 52.)
            };
            member
                .clone()
                .cached(StyleRefinement::default().w(px(w)).h(px(h)))
                .into_any_element()
        } else {
            Member {
                scene: self.scene,
                index,
                frame: self.frame,
            }
            .element()
        }
    }

    fn call(&self) -> AnyElement {
        column()
            .size_full()
            .children((0..PEOPLE.len()).step_by(4).map(|start| {
                div()
                    .flex()
                    .w_full()
                    .h(px(208.))
                    .children((start..start + 4).map(|i| self.member(i)))
            }))
            .into_any_element()
    }

    fn pane<T: Render>(&self, entity: &Entity<T>) -> AnyElement {
        if self.cache {
            entity
                .clone()
                .cached(StyleRefinement::default().size_full())
                .into_any_element()
        } else {
            entity.clone().into_any_element()
        }
    }

    fn step(
        &mut self,
        n: usize,
        video: Option<&Video>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Only the old and new speaker or sharer change, including at trace wrap.
        if !self.members.is_empty() {
            let old = self.frame % PEOPLE.len();
            let new = n % PEOPLE.len();
            if old != new {
                for i in [old, new] {
                    self.members[i].update(cx, |member, cx| {
                        member.frame = n;
                        cx.notify();
                    });
                }
            }
        }
        self.frame = n;
        let next = match self.scene {
            Scene::Solid | Scene::Chat | Scene::Roster => {
                // A forced full repaint, including any cached panes.
                window.refresh();
                None
            }
            Scene::Typing | Scene::Presence | Scene::Speaker => None,
            Scene::Scroll | Scene::Reflow => Some(Body::Chat(self.scene.chat(n))),
            Scene::Share1080 | Scene::Share4k => {
                let Video {
                    frames,
                    size: [w, h],
                } = video.unwrap();
                // GPUI's RenderImage takes ownership of BGRA, Clarity supplies RGBA.
                let bgra = frames[n % 2]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|&[r, g, b, a]| [b, g, r, a])
                    .collect::<Vec<_>>()
                    .into_flattened();
                let image = RgbaImage::from_raw(*w as u32, *h as u32, bgra).unwrap();
                Some(Body::Share(Arc::new(RenderImage::new([Frame::new(image)]))))
            }
        };
        if let Some(next) = next {
            self.body.update(cx, |body, cx| {
                if let Body::Share(old) = std::mem::replace(body, next) {
                    window.drop_image(old).unwrap();
                }
                cx.notify();
            });
        }
        cx.notify();
    }
}

impl Render for Board {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let page = column().size_full().bg(rgb(BG));
        if self.scene == Scene::Solid {
            return page;
        }
        let page = page
            .font_family("Space Grotesk")
            .text_size(px(15.))
            .line_height(px(20.))
            .text_color(rgb(TEXT));
        if self.scene.roster_frame(self.frame).is_some() {
            return page.children((0..PEOPLE.len()).map(|i| self.member(i)));
        }
        let left = div().w(px(304.)).h_full().child(self.pane(&self.sidebar));
        let body = if self.scene == Scene::Speaker {
            self.call()
        } else {
            self.pane(&self.body)
        };
        let main = column()
            .w(px(976.))
            .h_full()
            .child(bar(44., self.scene.header()))
            .child(div().w_full().h(px(624.)).child(body))
            .child(bar(88., self.scene.footer(self.frame)));
        page.child(bar(44., TITLE))
            .child(div().flex().w_full().h(px(756.)).child(left).child(main))
    }
}

pub fn fixture<'a>(
    handle: AnyWindowHandle,
    cx: &'a mut AsyncApp,
    scene: Scene,
    video: Option<&'a Video>,
    cache: bool,
) -> impl FnMut(usize, bool) -> Option<Capture> + 'a {
    let root = handle
        .update(cx, |_, window, cx| {
            window.replace_root(cx, |_, cx| Board {
                scene,
                cache,
                sidebar: cx.new(|_| Sidebar),
                body: cx.new(|_| Body::Chat(scene.chat(0))),
                members: if cache && matches!(scene, Scene::Speaker | Scene::Presence) {
                    (0..PEOPLE.len())
                        .map(|index| {
                            cx.new(|_| Member {
                                scene,
                                index,
                                frame: 0,
                            })
                        })
                        .collect()
                } else {
                    vec![]
                },
                frame: 0,
            })
        })
        .unwrap();
    move |n, read| {
        handle
            .update(cx, |_, window, cx| {
                root.update(cx, |board, cx| board.step(n, video, window, cx));
                window.draw(cx).clear(cx);
                read.then(|| Capture {
                    staged: Instant::now(),
                    image: window.render_to_image().unwrap(),
                })
            })
            .unwrap()
    }
}

pub fn launch(run: impl FnOnce(AnyWindowHandle, &mut AsyncApp, f32, String) + 'static) {
    gpui_platform::application().run(move |cx: &mut App| {
        cx.text_system()
            .add_fonts(vec![Cow::Borrowed(FONT)])
            .unwrap();
        cx.spawn(async move |cx| {
            let options = WindowOptions {
                show: false,
                focus: false,
                titlebar: None,
                ..Default::default()
            };
            let handle: AnyWindowHandle = cx
                .open_window(options, |_, cx| cx.new(|_| EmptyView))
                .await
                .unwrap()
                .into();
            // Windows defers the initial bounds of a hidden window until it is shown.
            let size = size(px(WIDTH as f32), px(HEIGHT as f32));
            handle.update(cx, |_, w, _| w.resize(size)).unwrap();
            for _ in 0..100 {
                cx.background_executor()
                    .timer(Duration::from_millis(20))
                    .await;
                if handle
                    .update(cx, |_, w, _| w.viewport_size() == size)
                    .unwrap()
                {
                    break;
                }
            }
            let (scale, gpu) = handle
                .update(cx, |_, w, _| {
                    assert_eq!(w.viewport_size(), size);
                    let gpu = w.gpu_specs().expect("Windows hardware renderer");
                    assert!(!gpu.is_software_emulated);
                    eprintln!("GPUI scale {} adapter {gpu:?}", w.scale_factor());
                    (w.scale_factor(), gpu.device_name)
                })
                .unwrap();
            run(handle, cx, scale, gpu);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}
