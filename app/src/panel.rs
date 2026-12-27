//! The small windows. Where the desktop has layers they are pop-ups of one hidden peg, because niri
//! leaves pop-ups of a private window out of the video. Elsewhere each one is a window by itself.

use rune::popup::{
    PopupAnchorEdge, PopupAnchorRect, PopupConstraintAdjustment, PopupDismissReason, PopupGrabPolicy, PopupGravity, PopupHost,
    PopupId, PopupNotification, PopupOutcome, PopupPlacement, PopupSpec,
};
use rune::{
    AppHandle, Cx, DisplayTarget, El, ExclusiveZone, KeyPolicy, OverlayHandle, OverlayInput, OverlayOptions, OverlayPlacement, OverlaySpec,
};
use std::env;
use std::time::{Duration, Instant};

pub struct Idle;

/// Left, top, width and height on the screen.
pub type Place = (f32, f32, f32, f32);
pub type View<S> = fn(&S, &mut Cx<S>) -> El;

pub struct Shelf {
    pub host: PopupHost,
    pub app: AppHandle<Idle>,
    pub display: DisplayTarget,
    pub layers: bool,
    /// See `fixed`.
    pub fixed: bool,
}

fn gnome() -> bool {
    env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.to_uppercase().contains("GNOME"))
}

/// During a drag, does this desktop count from where the window was at the press?
pub fn fixed() -> bool {
    env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.to_uppercase().contains("COSMIC")) || crate::keys::on_niri()
}

/// Can windows be layers here? GNOME has none, and X11 needs none.
pub fn layers() -> bool {
    cfg!(target_os = "linux") && env::var_os("WAYLAND_DISPLAY").is_some() && !gnome()
}

pub fn overlay<T: 'static>(name: &'static str, place: Option<Place>, keys: KeyPolicy, input: OverlayInput, display: DisplayTarget,
                           view: View<T>) -> OverlaySpec<T> {
    let (size, placement) = match place {
        Some((x, y, width, height)) => ((width, height), OverlayPlacement::Rect { x, y, width, height }),
        None => ((400.0, 300.0), OverlayPlacement::FullScreen),
    };
    OverlaySpec::new(name, size, view).exclusive_zone(ExclusiveZone::Ignore).srgb_blend(true).options(OverlayOptions {
        placement: Some(placement), keys, input, display, prewarm: false, xwayland_input: gnome(), ..Default::default()
    })
}

pub struct Panel<S: 'static> {
    name: &'static str,
    view: View<S>,
    /// The pointer goes through it.
    passive: bool,
    place: Place,
    pop: Option<PopupId>,
    own: Option<OverlayHandle<S>>,
    /// The desktop has not answered the last move yet, and where to go after that.
    moving: Option<Instant>,
    next: Option<Place>,
}

impl<S: 'static> Panel<S> {
    pub fn new(name: &'static str, view: View<S>, passive: bool) -> Panel<S> {
        Panel { name, view, passive, place: (0.0, 0.0, 1.0, 1.0), pop: None, own: None, moving: None, next: None }
    }

    pub fn is_open(&self) -> bool {
        self.pop.is_some() || self.own.is_some()
    }

    fn hang(place: Place) -> PopupPlacement {
        PopupPlacement::new(PopupAnchorRect::new(0.0, 0.0, 1.0, 1.0), (place.2, place.3))
            .anchor(PopupAnchorEdge::TopLeft).gravity(PopupGravity::BottomRight)
            .offset(place.0 + 1.0, place.1).constraints(PopupConstraintAdjustment::NONE)
    }

    pub fn open(&mut self, shelf: &mut Shelf, place: Place, make: impl FnOnce() -> S + Send + 'static) {
        self.close(shelf);
        self.place = place;
        if shelf.layers {
            let spec = PopupSpec::new(Self::hang(place)).grab(PopupGrabPolicy::None).dismiss_on_outside_click(false)
                .dismiss_on_escape(false).dismiss_on_parent_deactivate(false).native_shadow(false).passive(self.passive);
            match shelf.host.open_stateful(&spec, |_| make(), self.view) {
                PopupOutcome::Native(handle) => self.pop = Some(handle.id()),
                PopupOutcome::FallbackInWindow(why) => eprintln!("{} did not open: {why:?}", self.name),
            }
            return;
        }
        let (name, view, display) = (self.name, self.view, shelf.display.clone());
        let input = if self.passive { OverlayInput::None } else { OverlayInput::All };
        let own = shelf.app.overlay(move || {
            let mut spec = overlay(name, Some(place), KeyPolicy::None, input, display, view);
            spec.options.exclude_from_capture = true;
            (spec, make())
        });
        own.show();
        self.own = Some(own);
    }

    pub fn update(&mut self, shelf: &mut Shelf, change: impl FnOnce(&mut S) + Send + 'static) {
        if let Some(id) = self.pop {
            shelf.host.update_popup_state(id, change);
        } else if let Some(own) = &self.own {
            own.update_urgent(move |s, _| change(s));
        }
    }

    pub fn put(&mut self, shelf: &mut Shelf, place: Place) {
        if !self.is_open() || place == self.place && self.next.is_none() {
            return;
        }
        if self.is_moving() {
            self.next = Some(place);
            return;
        }
        (self.next, self.place) = (None, place);
        if let Some(id) = self.pop {
            if shelf.host.reposition(id, Self::hang(place)).is_ok() {
                self.moving = Some(Instant::now());
            }
        } else if let Some(own) = &self.own {
            let (x, y, width, height) = place;
            own.set_placement(Some(OverlayPlacement::Rect { x, y, width, height }));
            self.moving = Some(Instant::now());
        }
    }

    /// While it moves, the places that the pointer reports are still the old ones.
    pub fn is_moving(&self) -> bool {
        let wait = Duration::from_millis(if self.pop.is_some() { 250 } else { 16 });
        self.moving.is_some_and(|since| since.elapsed() < wait)
    }

    /// True when it is on the screen for the first time.
    pub fn noted(&mut self, shelf: &mut Shelf, note: &PopupNotification) -> bool {
        match note {
            PopupNotification::Placed { id, .. } => return self.pop == Some(*id),
            PopupNotification::Repositioned { id, .. } if self.pop == Some(*id) => {
                self.moving = None;
                if let Some(place) = self.next.take() {
                    self.put(shelf, place);
                }
            }
            _ => {}
        }
        false
    }

    pub fn close(&mut self, shelf: &mut Shelf) {
        if let Some(id) = self.pop.take() {
            shelf.host.dismiss(id, PopupDismissReason::Programmatic);
        }
        if let Some(own) = self.own.take() {
            own.close();
        }
        (self.moving, self.next) = (None, None);
    }
}
