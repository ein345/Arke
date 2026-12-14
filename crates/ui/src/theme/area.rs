//! The type and size of a pane. GPUI builds virtual rows during layout and prepaint, after
//! the view has returned, so the same scope must be active throughout the element lifecycle.

use std::cell::{Cell, RefCell};
use std::sync::atomic::Ordering;

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, SharedString, Window, px,
};

/// Independently sized regions of a window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Area {
    /// Navigation and favorites.
    Sidebar,
    /// File lists and their controls.
    Main,
    /// The preview and its details.
    Preview,
    /// The frame, settings and other surfaces.
    Other,
}

struct Style {
    font: Option<SharedString>,
    scale: u32,
}

thread_local! {
    static ACTIVE: Cell<Area> = const { Cell::new(Area::Other) };
    static STYLES: RefCell<[Option<Style>; 3]> = const { RefCell::new([None, None, None]) };
}

impl Area {
    /// The region whose elements are currently being built or drawn.
    pub fn current() -> Self {
        ACTIVE.get()
    }

    /// Without an override the pane follows the window, as in older settings files.
    pub fn configure(self, style: Option<(&str, u32)>) {
        if self == Self::Other {
            return;
        }
        STYLES.with_borrow_mut(|styles| {
            let slot = &mut styles[self as usize];
            let wanted = style.map(|(font, scale)| {
                (
                    font.trim(),
                    scale.clamp(super::SCALES[0], super::SCALES[super::SCALES.len() - 1]),
                )
            });
            if slot
                .as_ref()
                .map(|s| (s.font.as_deref().unwrap_or(""), s.scale))
                == wanted
            {
                return;
            }
            *slot = wanted.map(|(name, scale)| Style {
                font: (!name.is_empty()).then(|| name.to_owned().into()),
                scale,
            });
            super::LOOK.fetch_add(1, Ordering::Relaxed);
        });
    }

    /// Effective scale for this area, including measurements made outside its view.
    pub fn scale_pct(self) -> u32 {
        if self != Self::Other
            && let Some(pct) =
                STYLES.with_borrow(|styles| styles[self as usize].as_ref().map(|s| s.scale))
        {
            return pct;
        }
        super::SCALE_PCT.load(Ordering::Relaxed)
    }

    /// Logical pixels for this area, before the window's DPI scale.
    pub fn scaled_px(self, base: f32) -> Pixels {
        px(base * self.scale_pct() as f32 / 100.)
    }

    /// Run a measurement or build elements using this area's tokens.
    pub fn with<T>(self, f: impl FnOnce() -> T) -> T {
        struct Restore(Area);
        impl Drop for Restore {
            fn drop(&mut self) {
                ACTIVE.set(self.0);
            }
        }
        let _restore = Restore(ACTIVE.replace(self));
        f()
    }

    /// Draw a subtree with the same metrics as its initial render, including nested views.
    pub fn draw<E: IntoElement>(self, build: impl FnOnce() -> E) -> AnyElement {
        let child = self.with(|| build().into_any_element());
        Scoped { area: self, child }.into_any_element()
    }
}

pub(super) fn font() -> Option<SharedString> {
    let area = Area::current();
    if area == Area::Other {
        return None;
    }
    STYLES.with_borrow(|styles| {
        styles[area as usize]
            .as_ref()
            .map(|s| s.font.clone().unwrap_or_else(super::default_ui_font))
    })
}

struct Scoped {
    area: Area,
    child: AnyElement,
}

impl Element for Scoped {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.area.with(|| self.child.request_layout(window, cx)), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.area.with(|| self.child.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.area.with(|| self.child.paint(window, cx));
    }
}
