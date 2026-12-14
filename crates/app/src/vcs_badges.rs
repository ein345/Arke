//! Version control overlays are per path, independent of the shared file-type icons.
//! Only the rows on screen (including the sidebar's non-virtualized tree) are queried.

use std::path::Path;

use arke_core::Entry;
use gpui::{AnyElement, App, Context, Pixels, Window};

#[cfg(windows)]
pub(crate) use win::init;
#[cfg(all(test, windows))]
pub(crate) use win::set_for_test;

pub(crate) fn drawing<T: 'static>(window: &Window, cx: &mut Context<T>) {
    #[cfg(windows)]
    win::drawing(window.window_handle().window_id(), cx.entity_id(), cx);
    #[cfg(not(windows))]
    let _ = (window, cx);
}

pub(crate) fn refresh(cx: &App) {
    #[cfg(windows)]
    if let Some(badges) = cx.try_global::<win::Badges>() {
        badges.request();
    }
    #[cfg(not(windows))]
    let _ = cx;
}

pub(crate) fn entry<T: 'static>(
    visual: AnyElement,
    size: Pixels,
    dir: Option<&Path>,
    entry: &Entry,
    cx: &Context<T>,
) -> AnyElement {
    #[cfg(windows)]
    if cx.has_global::<win::Badges>()
        && !entry.is_link()
        && !entry.is_cloud_placeholder()
        && let Some(dir) = dir
    {
        return win::decorate(visual, size, dir.join(&*entry.name), cx.entity_id(), cx);
    }
    #[cfg(not(windows))]
    let _ = (size, dir, entry, cx);
    visual
}

pub(crate) fn folder<T: 'static>(
    visual: AnyElement,
    size: Pixels,
    path: &Path,
    cx: &Context<T>,
) -> AnyElement {
    #[cfg(windows)]
    if cx.has_global::<win::Badges>() {
        return win::decorate(visual, size, path.to_path_buf(), cx.entity_id(), cx);
    }
    #[cfg(not(windows))]
    let _ = (size, path, cx);
    visual
}

#[cfg(windows)]
mod win {
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::Duration;

    use gpui::{
        AnyElement, App, EntityId, Global, Pixels, RenderImage, WindowId, canvas, div, img,
        prelude::*, px,
    };

    use crate::media::to_render_image;
    use crate::media_budget::Pins;
    use crate::platform::windows::{icons, tortoise};

    #[derive(Clone)]
    struct Badge {
        small: Arc<RenderImage>,
        large: Arc<RenderImage>,
    }

    impl Badge {
        fn load(path: &Path, index: i32) -> Option<Self> {
            let load = |size| to_render_image(icons::resource_icon(path, index, size)?);
            let small = load(16)?;
            let large = load(48).unwrap_or_else(|| Arc::clone(&small));
            Some(Self { small, large })
        }
    }

    type Images = HashMap<PathBuf, Badge>;

    pub(super) struct Badges {
        pins: Pins<PathBuf, EntityId, WindowId>,
        images: Images,
        requests: flume::Sender<Vec<PathBuf>>,
    }

    impl Global for Badges {}

    #[cfg(test)]
    pub(crate) fn set_for_test(cx: &mut App, paths: &[&str]) -> flume::Receiver<Vec<PathBuf>> {
        let image = to_render_image(arke_core::thumbs::Thumbnail {
            width: 16,
            height: 16,
            rgba: vec![255; 16 * 16 * 4],
        })
        .unwrap();
        let icon = Badge {
            small: Arc::clone(&image),
            large: image,
        };
        let images = paths
            .iter()
            .map(|p| (PathBuf::from(p), icon.clone()))
            .collect();
        let (requests, work) = flume::unbounded();
        cx.set_global(Badges {
            pins: Pins::default(),
            images,
            requests,
        });
        cx.refresh_windows();
        work
    }

    impl Badges {
        pub(super) fn request(&self) {
            let _ = self.requests.send(self.pins.wanted());
        }
    }

    pub(crate) fn init(cx: &mut App) {
        let installed = cx
            .background_executor()
            .spawn(async { tortoise::installed() });
        cx.spawn(async move |cx| {
            if !installed.await {
                return;
            }
            let (requests, work) = flume::unbounded();
            let (results, updates) = flume::unbounded();
            crate::platform::spawn_thread("tortoise-overlays", move || worker(&work, &results));
            cx.update(|cx| {
                cx.set_global(Badges {
                    pins: Pins::default(),
                    images: Images::new(),
                    requests,
                });
                cx.on_window_closed(|cx, id| {
                    let badges = cx.global_mut::<Badges>();
                    if badges.pins.forget_window(id) {
                        badges.request();
                    }
                })
                .detach();
                cx.refresh_windows();
            });
            while let Ok(images) = updates.recv_async().await {
                cx.update(|cx| {
                    cx.global_mut::<Badges>().images = images;
                    cx.refresh_windows();
                });
            }
        })
        .detach();
    }

    pub(super) fn drawing(window: WindowId, view: EntityId, cx: &mut App) {
        if !cx.has_global::<Badges>() {
            return;
        }
        if !cx.global::<Badges>().pins.frame_open() {
            cx.defer(|cx| {
                let badges = cx.global_mut::<Badges>();
                if badges.pins.end_frame() {
                    badges.request();
                }
            });
        }
        cx.global_mut::<Badges>().pins.drawing(window, view);
    }

    pub(super) fn decorate(
        visual: AnyElement,
        size: Pixels,
        path: PathBuf,
        view: EntityId,
        cx: &App,
    ) -> AnyElement {
        // A non-Unicode path cannot travel in the host's JSON batch. Leave it out
        // so it cannot prevent its neighbours from getting their overlays.
        if !path.is_absolute() || arke_core::path::is_unc(&path) || path.to_str().is_none() {
            return visual;
        }
        // Tortoise's ICO includes transparent padding above and to the right of the mark.
        let overlay = arke_core::thumbs::link_overlay_side(f32::from(size));
        let badge = cx.global::<Badges>().images.get(&path).map(|icon| {
            let image = if overlay <= 16. {
                &icon.small
            } else {
                &icon.large
            };
            div()
                .debug_selector(|| format!("vcs-badge:{}", path.display()))
                .absolute()
                .left_0()
                .bottom_0()
                .size(px(overlay))
                .child(img(Arc::clone(image)).size_full())
        });
        div()
            .relative()
            .flex_none()
            .child(visual)
            .child(
                canvas(
                    move |bounds, window, cx| {
                        if window.content_mask().bounds.intersects(&bounds) {
                            cx.global_mut::<Badges>().pins.want(view, false, vec![path]);
                        }
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .inset_0()
                .size_full(),
            )
            .children(badge)
            .into_any_element()
    }

    fn worker(work: &flume::Receiver<Vec<PathBuf>>, results: &flume::Sender<Images>) {
        let mut artwork = HashMap::new();
        let mut previous = HashMap::new();
        let mut paths = Vec::new();
        let mut retry = None;
        loop {
            let next = match retry {
                None => work.recv().ok(),
                Some(delay) => match work.recv_timeout(delay) {
                    Ok(next) => Some(next),
                    Err(flume::RecvTimeoutError::Timeout) => None,
                    Err(flume::RecvTimeoutError::Disconnected) => return,
                },
            };
            if next.is_none() && retry.is_none() {
                return;
            }
            let fresh = next.is_some();
            if let Some(next) = next {
                // Collapse scroll and layout bursts before entering a shell extension.
                std::thread::sleep(Duration::from_millis(75));
                paths = work.try_iter().last().unwrap_or(next);
            }
            let overlays = if paths.is_empty() {
                Vec::new()
            } else {
                crate::thumb_host::overlays(paths.clone()).unwrap_or_default()
            };
            // The shell cache can return nothing on a cold lookup. Retry once, then only
            // poll while a status is visible (commits need not change file timestamps).
            let current: HashMap<_, _> = paths
                .iter()
                .cloned()
                .zip(overlays)
                .filter_map(|(path, icon)| Some((path, icon?)))
                .collect();
            retry = if fresh && !paths.is_empty() {
                Some(Duration::from_secs(1))
            } else {
                (!current.is_empty()).then_some(Duration::from_secs(4))
            };
            if current == previous || !work.is_empty() {
                continue;
            }
            let images = current
                .iter()
                .filter_map(|(path, resource)| {
                    let badge = artwork
                        .entry(resource.clone())
                        .or_insert_with(|| Badge::load(&resource.0, resource.1));
                    Some((path.clone(), badge.clone()?))
                })
                .collect();
            previous = current;
            if results.send(images).is_err() {
                return;
            }
        }
    }
}
