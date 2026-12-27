//! What only X11 can tell: its windows and where each monitor is.

use crate::Device;
use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub fn windows() -> Result<Vec<Device>> {
    let (link, screen) = x11rb::connect(None)?;
    let root = link.setup().roots[screen].root;
    let atom = |name: &str| -> Result<u32> { Ok(link.intern_atom(false, name.as_bytes())?.reply()?.atom) };
    let (list, name, pid) = (atom("_NET_CLIENT_LIST")?, atom("_NET_WM_NAME")?, atom("_NET_WM_PID")?);
    let read = |window, what: u32| link.get_property(false, window, what, AtomEnum::ANY, 0, 4096).ok()?.reply().ok();
    let ids: Vec<u32> = read(root, list).and_then(|r| r.value32().map(Iterator::collect)).unwrap_or_default();
    let mut found = Vec::new();
    for id in ids {
        if read(id, pid).and_then(|r| r.value32().and_then(|mut v| v.next())) == Some(std::process::id()) {
            continue;
        }
        let text = |what| read(id, what).map(|r| String::from_utf8_lossy(&r.value).into_owned()).filter(|t| !t.is_empty());
        if let Some(name) = text(name).or_else(|| text(AtomEnum::WM_NAME.into())) {
            found.push(Device { id: id.to_string(), name });
        }
    }
    Ok(found)
}

/// Left, top, width and height in pixels of this monitor, or of the first one.
pub fn monitor(name: &str) -> Result<Option<[i32; 4]>> {
    let (link, screen) = x11rb::connect(None)?;
    let root = link.setup().roots[screen].root;
    let mut places = Vec::new();
    for one in link.randr_get_monitors(root, true)?.reply()?.monitors {
        let called = link.get_atom_name(one.name)?.reply()?.name;
        let place = [one.x as i32, one.y as i32, one.width as i32, one.height as i32];
        places.push((String::from_utf8_lossy(&called).into_owned(), one.primary, place));
    }
    let chosen = places.iter().find(|p| p.0 == name).or_else(|| places.iter().find(|p| p.1)).or(places.first());
    Ok(chosen.map(|p| p.2))
}

/// Does this X11 desktop draw see-through windows? True when it cannot be asked.
pub fn composited() -> bool {
    let ask = || -> Result<bool> {
        let (link, screen) = x11rb::connect(None)?;
        let name = link.intern_atom(false, format!("_NET_WM_CM_S{screen}").as_bytes())?.reply()?.atom;
        Ok(link.get_selection_owner(name)?.reply()?.owner != x11rb::NONE)
    };
    ask().unwrap_or(true)
}
