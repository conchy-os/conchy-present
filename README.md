# Conchy Present

Keep your notes on the laptop while ONLYOFFICE shows slides on the projector. The helper targets **ONLYOFFICE Desktop Editors 10** running under Xwayland Satellite.

[Conchy OS](https://github.com/conchy-os/conchy-os) · [Window manager](https://github.com/conchy-os/conchy-wm) · [Desktop shell](https://github.com/conchy-os/conchy-shell)

## Check the display choice

Extend the desktop, open the editor on the laptop and select **Presenter View**. Run `conchy-present --check` to inspect the placement decision without moving a window.

## Placement

The helper drains the Conchy event stream separately from placement and
reconnects after a dropped stream while the session socket exists.
A single queued wakeup coalesces bursts. For an ONLYOFFICE window event
it looks for one fullscreen deck and a separate presenter control window
on an active internal workspace. It matches the original Qt WM_NORMAL_HINTS
position to a unique active external output. It does not choose a fallback
monitor, change display settings or record screen contents. Placement runs
once per fullscreen window. Manual moves are respected afterwards.

A new monitor attached mid-show may require restarting
the slideshow. Other app versions, Wayland-native windows and ordinary
single-window slideshows are outside this helper's detection rules.

## Build and autostart

Build with `cargo build --release --locked`. The local installation uses
`~/.local/bin/conchy-present` and `~/.config/autostart/conchy-present.desktop`.
Disable that autostart entry and log out to stop using it.
