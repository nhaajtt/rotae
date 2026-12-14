//! Windows: from "Shift + drag noticed" to "the wheel is gone", in one place that cannot stick.
//!
//! The mouse hook only notices Shift + drag (it does nothing else and never waits). Everything the
//! wheel needs to know comes from the drag itself: the wheel's window is an OLE drop target, so the
//! drag tells it which files it carries (from Explorer or any other app), where the pointer is, when
//! it leaves and where it lets go. The wheel closes for whichever of these happens first: the drop, the
//! button going up, Escape, the drag leaving and staying away, no files ever arriving, the time limit,
//! the wheel's page closing it. One tick of this thread also asks the system whether the button is
//! still down, so a missed event (elevated window, lock screen) cannot leave the wheel on screen.

use crate::{
    settings, win,
    win::{HookEvent, Ole},
    windows,
};
use std::{
    path::PathBuf,
    sync::mpsc::{channel, RecvTimeoutError},
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter};

/// How long after the first sign of a Shift-drag the files must have arrived. A rubber-band selection
/// in Explorer or a text selection never carries any.
const FILES_WITHIN: Duration = Duration::from_millis(1000);
/// How long the drag may stay outside the wheel's window before the wheel gives up on it.
const OUTSIDE_FOR: Duration = Duration::from_millis(1500);
/// After the button went up: how long to wait for the drop that goes with it.
const DROP_GRACE: Duration = Duration::from_millis(300);
/// The longest a wheel stays up.
const LIMIT: Duration = Duration::from_secs(45);
const TICK: Duration = Duration::from_millis(40);

/// A test copy changes the waits through its environment (never read in the installed app).
fn knob(name: &str, default: Duration) -> Duration {
    match std::env::var(name).ok().and_then(|v| v.parse::<u64>().ok()) {
        Some(ms) if crate::platform::test_dir().is_some() => Duration::from_millis(ms),
        _ => default,
    }
}

/// A test copy reacts to the keyboard shortcuts only in the window it was told to watch.
fn key_target_ok() -> bool {
    match only_title() {
        None => true,
        Some(t) => win::cursor().is_some_and(|(x, y)| win::title_at(x, y) == t),
    }
}

/// A test copy answers only to drags that start in the window with this title, so that a test never
/// reacts to (or touches) what the owner does on their desktop.
fn only_title() -> Option<String> {
    crate::platform::test_dir()?;
    std::env::var("ROTAE_TEST_ONLY_TITLE").ok().filter(|t| !t.is_empty())
}

/// Why a wheel closed (for the log).
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Why {
    NoFiles,
    Escape,
    Released,
    Outside,
    Limit,
    NewDrag,
}

struct Session {
    sid: u32,
    opened: Instant,
    files: bool,
    left: Option<Instant>,
    released: Option<Instant>,
    dropped: bool,
    up_ticks: u8,
    /// the window is moved away for a moment (see `pulse`)
    away: bool,
    pulse_at: Instant,
}

/// What the clock says about a session; separate from the events so it can be tested.
pub fn due(files: bool, age: Duration, outside: Option<Duration>, since_release: Option<Duration>, dropped: bool, limit: Duration, files_within: Duration) -> Option<Why> {
    if age > limit {
        return Some(Why::Limit);
    }
    if !files && age > files_within {
        return Some(Why::NoFiles);
    }
    if dropped {
        return None; // the wheel's page closes itself; windows::hide_overlay_later is the backstop
    }
    if since_release.is_some_and(|d| d > if files { DROP_GRACE } else { Duration::ZERO }) {
        return Some(Why::Released);
    }
    if files && outside.is_some_and(|d| d > OUTSIDE_FOR) {
        return Some(Why::Outside);
    }
    None
}

/// The system looks for the window a drag is over when the pointer moves from one window to another, so
/// a window that opens under a pointer that is already there is not found until the pointer has left
/// and come back (measured: the drag's files reached the wheel only after the pointer had crossed its
/// edge). Until the files have arrived, the invisible window therefore steps aside for a moment and
/// returns, over and over; each return is a crossing the system notices on the next movement.
fn pulse(app: &AppHandle, x: &mut Session) {
    if x.files {
        return;
    }
    let since = x.pulse_at.elapsed();
    if x.away && since >= Duration::from_millis(35) {
        windows::displace(app, false);
        (x.away, x.pulse_at) = (false, Instant::now());
    } else if !x.away && since >= Duration::from_millis(90) {
        windows::displace(app, true);
        (x.away, x.pulse_at) = (true, Instant::now());
    }
}

pub fn start(app: AppHandle) {
    // files that came out of a mail or a zip last time (a test copy leaves the owner's alone)
    if crate::platform::test_dir().is_none() {
        crate::droptarget::sweep_virtual();
    }
    let (tx, rx) = channel();
    win::start_hook(tx);
    std::thread::spawn(move || {
        let mut s: Option<Session> = None;
        // a test copy: a file in its data folder takes the hook away without a word
        let kill_file = crate::platform::test_dir().map(|d| d.join("test-kill-hook"));
        let mut last_over = Instant::now();
        let mut last_pos = (0, 0);
        let close = |app: &AppHandle, s: &mut Option<Session>, why: Why| {
            let ms = s.as_ref().map(|x| (x.sid, x.opened.elapsed().as_millis()));
            if windows::wheel_open() {
                windows::hide_overlay(app);
            }
            if let Some((sid, ms)) = ms {
                crate::log(&format!("wheel {sid} closed after {ms} ms: {why:?} (number keys held back: {})", win::keys_held_back()));
            }
            *s = None;
        };
        loop {
            let ev = match rx.recv_timeout(TICK) {
                Ok(ev) => Some(ev),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            };
            if let Some(f) = kill_file.as_ref().filter(|f| f.exists()) {
                let _ = std::fs::remove_file(f);
                win::test_kill_hook();
            }
            // the page (or the safety hide) closed the wheel: the session is over
            if let Some(x) = s.as_ref().filter(|x| !windows::wheel_open() || windows::current_sid() != x.sid) {
                crate::log(&format!("wheel {} closed after {} ms: ByPage (number keys held back: {})", x.sid, x.opened.elapsed().as_millis(), win::keys_held_back()));
                s = None;
            }
            match ev {
                Some(HookEvent::ShiftDrag { ox, oy }) => {
                    if s.is_some() {
                        close(&app, &mut s, Why::NewDrag);
                    }
                    let set = settings::get(&app);
                    if !set.enabled || win::is_own_window_at(ox, oy) || (set.explorer_only && only_title().is_none() && !win::is_explorer_at(ox, oy)) {
                        continue;
                    }
                    if let Some(t) = only_title().filter(|t| win::title_at(ox, oy) != *t) {
                        crate::log(&format!("test copy: ignoring a drag from the window '{}' (it answers only to '{t}')", win::title_at(ox, oy)));
                        continue;
                    }
                    if let Some((sid, took)) = windows::open_quiet(&app, ox, oy) {
                        crate::log(&format!("shift-drag from {ox},{oy}: wheel {sid} waits for the drag's files (screen copy {} ms)", took.as_millis()));
                        s = Some(Session {
                            sid,
                            opened: Instant::now(),
                            files: false,
                            left: None,
                            released: None,
                            dropped: false,
                            up_ticks: 0,
                            pulse_at: Instant::now(),
                            away: false,
                        });
                    }
                }
                Some(HookEvent::Ole(o)) => {
                    let Some(x) = s.as_mut() else { continue };
                    match o {
                        Ole::Enter(paths) => {
                            x.left = None;
                            if !x.files && !paths.is_empty() {
                                x.files = true;
                                if x.away {
                                    windows::displace(&app, false);
                                    x.away = false;
                                }
                                let shown: Vec<PathBuf> = paths.into_iter().take(500).collect();
                                crate::log(&format!("wheel {}: the drag carries {} file(s)", x.sid, shown.len()));
                                windows::give_files(&app, x.sid, &shown);
                            }
                        }
                        Ole::Over(px, py) => {
                            x.left = None;
                            last_pos = (px, py);
                            // a mouse reports up to 1000 moves a second; the page draws once per frame
                            if x.files && last_over.elapsed() >= Duration::from_millis(6) {
                                last_over = Instant::now();
                                windows::pointer_in(&app, px, py, false);
                            }
                        }
                        Ole::Drop(px, py) => {
                            crate::log(&format!("wheel {}: drop at {px},{py} (last drag-over at {},{}; files known: {})", x.sid, last_pos.0, last_pos.1, x.files));
                            if x.files {
                                x.dropped = true;
                                windows::pointer_in(&app, px, py, true);
                            }
                        }
                        Ole::Leave => x.left = Some(Instant::now()),
                    }
                }
                Some(HookEvent::Released) => {
                    if let Some(x) = s.as_mut() {
                        x.released.get_or_insert_with(Instant::now);
                    }
                }
                Some(HookEvent::Key { n }) => {
                    let Some(x) = s.as_ref() else { continue };
                    if n == 0 {
                        close(&app, &mut s, Why::Escape);
                    } else if x.files {
                        let _ = app.emit_to("overlay", "overlay:key", n);
                    }
                }
                Some(HookEvent::Peek { root }) => {
                    if settings::get(&app).peek && key_target_ok() {
                        // reading Explorer's selection can take a while: not on this thread
                        let app = app.clone();
                        std::thread::spawn(move || {
                            if let Some(p) = crate::explorer::selection(root).first() {
                                let _ = windows::open_peek_now(app, p.display().to_string());
                            }
                        });
                    }
                }
                Some(HookEvent::Actions { root }) if settings::get(&app).peek && key_target_ok() => {
                    let app = app.clone();
                    std::thread::spawn(move || {
                        let files: Vec<String> = crate::explorer::selection(root).iter().map(|p| p.display().to_string()).collect();
                        crate::log(&format!("keyboard list: {} file(s) selected", files.len()));
                        if !files.is_empty() {
                            let _ = windows::open_hub_now(app, files, "more".into(), None);
                        }
                    });
                }
                // Actions with the shortcut switched off
                Some(HookEvent::Actions { .. }) | None => {}
            }
            // the clock
            let mut why = None;
            if let Some(x) = s.as_mut() {
                pulse(&app, x);
                // ask the system, not the hook: a button released over an elevated window or at the
                // lock screen never reaches the hook
                if win::button_down() {
                    x.up_ticks = 0;
                } else {
                    x.up_ticks = x.up_ticks.saturating_add(1);
                    if x.up_ticks >= 2 {
                        x.released.get_or_insert_with(Instant::now);
                    }
                }
                why = due(
                    x.files,
                    x.opened.elapsed(),
                    x.left.map(|t| t.elapsed()),
                    x.released.map(|t| t.elapsed()),
                    x.dropped,
                    knob("ROTAE_TEST_LIMIT_MS", LIMIT),
                    knob("ROTAE_TEST_FILES_MS", FILES_WITHIN),
                );
            }
            if let Some(why) = why {
                close(&app, &mut s, why);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    const S: Duration = Duration::from_millis(1);
    fn ms(n: u64) -> Duration {
        S * n as u32
    }

    #[test]
    fn waits_for_files_then_gives_up() {
        assert_eq!(due(false, ms(500), None, None, false, LIMIT, FILES_WITHIN), None);
        assert_eq!(due(false, ms(1100), None, None, false, LIMIT, FILES_WITHIN), Some(Why::NoFiles));
    }

    #[test]
    fn button_up_before_files_closes_at_once() {
        assert_eq!(due(false, ms(200), None, Some(ms(1)), false, LIMIT, FILES_WITHIN), Some(Why::Released));
    }

    #[test]
    fn button_up_leaves_room_for_the_drop() {
        assert_eq!(due(true, ms(900), None, Some(ms(100)), false, LIMIT, FILES_WITHIN), None);
        assert_eq!(due(true, ms(900), None, Some(ms(400)), false, LIMIT, FILES_WITHIN), Some(Why::Released));
        assert_eq!(due(true, ms(900), None, Some(ms(400)), true, LIMIT, FILES_WITHIN), None);
    }

    #[test]
    fn staying_outside_ends_it_but_a_short_trip_does_not() {
        assert_eq!(due(true, ms(5000), Some(ms(800)), None, false, LIMIT, FILES_WITHIN), None);
        assert_eq!(due(true, ms(5000), Some(ms(1600)), None, false, LIMIT, FILES_WITHIN), Some(Why::Outside));
    }

    #[test]
    fn nothing_outlives_the_limit() {
        assert_eq!(due(true, LIMIT + ms(1), None, None, true, LIMIT, FILES_WITHIN), Some(Why::Limit));
    }
}
