//! Route ONLYOFFICE presenter shows on Conchy with Xwayland Satellite.
use anyhow::{Result, anyhow, ensure};
use conchy_ipc::{Action, Event, Request, Response, SizeChange, Window, socket::Socket};
use std::path::PathBuf;
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};
use std::thread;
use std::time::Duration;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt, MapState};

fn request(r: Request) -> Result<Response> {
    Socket::connect()?.send(r)?.map_err(|e| anyhow!("{e}"))
}

fn panel(name: &str) -> bool {
    name.starts_with("eDP-") || name.starts_with("LVDS") || name.starts_with("DSI-")
}

fn deck(name: &str) -> bool {
    let Some((_, ext)) = name.rsplit_once('.') else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "pptx" | "ppt" | "pptm" | "pps" | "ppsx" | "ppsm" | "odp" | "potx" | "otp"
    )
}

fn office(w: &Window) -> bool {
    w.app_id.as_deref() == Some("ONLYOFFICE") && !w.is_minimized
}

fn unique<T>(mut it: impl Iterator<Item = T>) -> Option<T> {
    let first = it.next()?;
    it.next().is_none().then_some(first)
}

// Distinguish the audience window from the editor even though both can have
// the same title. Qt supplies the original target in WM_NORMAL_HINTS. Never
// infer the target from the current geometry, which Satellite has overwritten.
fn requested(title: &str) -> Result<Option<(i32, i32)>> {
    let (c, screen) = x11rb::connect(None)?;
    let root = c.setup().roots[screen].root;
    let state = c.intern_atom(true, b"_NET_WM_STATE")?.reply()?.atom;
    let fullscreen = c
        .intern_atom(true, b"_NET_WM_STATE_FULLSCREEN")?
        .reply()?
        .atom;
    let mut hints = Vec::new();
    for w in c.query_tree(root)?.reply()?.children {
        let get = |atom: u32| {
            c.get_property(false, w, atom, AtomEnum::ANY, 0, 512)?
                .reply()
        };
        let Ok(class) = get(AtomEnum::WM_CLASS.into()) else {
            continue;
        };
        if class.value != b"DesktopEditors\0ONLYOFFICE\0" {
            continue;
        }
        if c.get_window_attributes(w)?.reply()?.map_state != MapState::VIEWABLE {
            continue;
        }
        if !get(state)?
            .value32()
            .is_some_and(|mut it| it.any(|v| v == fullscreen))
        {
            continue;
        }
        let utf8 = c.intern_atom(true, b"_NET_WM_NAME")?.reply()?.atom;
        let name = get(utf8)?.value;
        let name = if name.is_empty() {
            get(AtomEnum::WM_NAME.into())?.value
        } else {
            name
        };
        if name != title.as_bytes() && name != format!("{title} — ONLYOFFICE").as_bytes() {
            continue;
        }
        let raw = get(AtomEnum::WM_NORMAL_HINTS.into())?;
        if let Some(fields) = raw.value32() {
            let v: Vec<_> = fields.take(5).collect();
            if v.len() == 5 && v[0] & 3 == 3 && v[3] > 0 && v[4] > 0 {
                hints.push((v[1] as i32, v[2] as i32));
            }
        }
    }
    Ok(unique(hints.into_iter()))
}

struct Plan {
    slides: u64,
    notes: u64,
    target: String,
    move_slides: bool,
    focus: bool,
}

fn plan(handled: &mut Option<(u64, u64)>) -> Result<Option<Plan>> {
    let Response::Windows(windows) = request(Request::Windows)? else {
        return Ok(None);
    };
    if handled.is_some_and(|(slides, notes)| {
        !windows.iter().any(|w| w.id == slides && w.is_fullscreen)
            || !windows.iter().any(|w| w.id == notes)
    }) {
        *handled = None;
    }
    let mut app = windows.iter().filter(|w| office(w));
    let Some(slides) = unique(app.clone().filter(|w| w.is_fullscreen)) else {
        return Ok(None);
    };
    let Some(notes) = unique(
        app.by_ref()
            .filter(|w| !w.is_fullscreen && w.title.as_deref() == Some("ONLYOFFICE")),
    ) else {
        return Ok(None);
    };
    if *handled == Some((slides.id, notes.id)) {
        return Ok(None);
    }
    let title = slides.title.as_deref().unwrap_or_default();
    let name = title.strip_suffix(" — ONLYOFFICE").unwrap_or(title);
    if !deck(name) {
        return Ok(None);
    }
    let Response::Workspaces(workspaces) = request(Request::Workspaces)? else {
        return Ok(None);
    };
    let screen = |w: &Window| {
        workspaces
            .iter()
            .find(|ws| Some(ws.id) == w.workspace_id && ws.is_active)
            .and_then(|ws| ws.output.as_deref())
    };
    let (Some(from), Some(laptop)) = (screen(slides), screen(notes)) else {
        return Ok(None);
    };
    if !panel(laptop) {
        return Ok(None);
    }
    let Response::Outputs(outputs) = request(Request::Outputs)? else {
        return Ok(None);
    };
    let Some(pos) = requested(name)? else {
        return Ok(None);
    };
    let Some(target) = unique(
        outputs
            .values()
            .filter(|o| !panel(&o.name) && o.logical.as_ref().is_some_and(|l| (l.x, l.y) == pos)),
    ) else {
        return Ok(None);
    };
    if from != laptop && from != target.name {
        return Ok(None);
    }
    Ok(Some(Plan {
        slides: slides.id,
        notes: notes.id,
        target: target.name.clone(),
        move_slides: from == laptop,
        focus: slides.is_focused || notes.is_focused,
    }))
}

fn apply(p: &Plan) -> Result<()> {
    if p.move_slides {
        request(Request::Action(Action::MoveWindowToMonitor {
            id: Some(p.slides),
            output: p.target.clone(),
        }))?;
    }
    request(Request::Action(Action::SetWindowWidth {
        id: Some(p.notes),
        change: SizeChange::SetProportion(100.),
    }))?;
    if p.focus {
        request(Request::Action(Action::FocusWindow { id: p.notes }))?;
    }
    Ok(())
}

fn main() -> Result<()> {
    let arg = std::env::args().nth(1);
    if arg.as_deref() == Some("--check") {
        if let Some(p) = plan(&mut None)? {
            println!(
                "slides={} notes={} target={} move={}",
                p.slides, p.notes, p.target, p.move_slides
            );
        } else {
            println!("No unambiguous presenter pair");
        }
        return Ok(());
    }
    ensure!(arg.is_none(), "Usage: conchy-present [--check]");
    let dir = PathBuf::from(
        std::env::var_os("XDG_RUNTIME_DIR").ok_or_else(|| anyhow!("No runtime directory"))?,
    );
    let lock = std::fs::File::create(dir.join("conchy-present.lock"))?;
    lock.try_lock()?;
    // Never block the compositor event reader on X11 or placement IPC.
    // One queued wakeup is sufficient: the worker reads a fresh snapshot.
    let (wake, pending) = sync_channel(1);
    let worker = thread::spawn(move || {
        let mut handled = None;
        while pending.recv().is_ok() {
            thread::sleep(Duration::from_millis(50));
            let _ = pending.try_recv();
            match plan(&mut handled) {
                Ok(Some(p)) => match apply(&p) {
                    Ok(()) => handled = Some((p.slides, p.notes)),
                    Err(e) => eprintln!("Presentation placement failed: {e}"),
                },
                Err(e) => eprintln!("Presentation detection failed: {e}"),
                Ok(None) => (),
            }
        }
    });
    let path =
        PathBuf::from(std::env::var_os("CONCHY_SOCKET").ok_or_else(|| anyhow!("No IPC socket"))?);
    loop {
        if let Err(e) = listen(&wake) {
            if !path.exists() || worker.is_finished() {
                return Err(e);
            }
            eprintln!("Presenter event stream interrupted: {e}. Reconnecting.");
            thread::sleep(Duration::from_millis(500));
        }
    }
}

fn listen(wake: &SyncSender<()>) -> Result<()> {
    let mut socket = Socket::connect()?;
    ensure!(
        matches!(socket.send(Request::EventStream)?, Ok(Response::Handled)),
        "Event stream unavailable"
    );
    let mut read = socket.read_events();
    loop {
        match read()? {
            Event::WindowsChanged { .. } => (),
            Event::WindowOpenedOrChanged { window } if office(&window) => (),
            Event::WindowClosed { .. } => (),
            _ => continue,
        }
        if let Err(TrySendError::Disconnected(_)) = wake.try_send(()) {
            return Err(anyhow!("Placement worker stopped"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_decks() {
        assert!(deck("Отчёт за год.PPTX"));
        assert!(deck("slides.odp"));
        assert!(!deck("notes.pdf"));
        assert!(!deck("data.pptx.xlsx"));
    }
    #[test]
    fn ambiguous_targets_are_skipped() {
        assert_eq!(unique([1, 2].into_iter()), None);
        assert_eq!(unique([1].into_iter()), Some(1));
        assert_eq!(unique(std::iter::empty::<i32>()), None);
    }
    #[test]
    fn internal_panel() {
        assert!(panel("eDP-1"));
        assert!(!panel("DP-1"));
        assert!(!panel("HDMI-A-1"));
    }
}
