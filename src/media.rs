//! Whatever is playing on the PC, through the same Windows service the lock screen
//! uses. Works with Spotify, browsers, Apple Music, VLC and so on. Event driven.

use crate::event::{Ev, Track, post};
use crate::sys;
use std::sync::mpsc::{Receiver, Sender, channel};
use windows::Foundation::TypedEventHandler;
use windows::Media::Control::*;
use windows::Win32::System::Com::IStream;
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::Win32::System::WinRT::{CreateStreamOverRandomAccessStream, RO_INIT_MULTITHREADED, RoInitialize};
use windows::core::Result;

type Session = GlobalSystemMediaTransportControlsSession;
use GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status;

pub enum Cmd {
    Toggle,
    Next,
    Prev,
    Seek(f64),
    /// Which sessions exist, or which one is current, has changed.
    Pick,
    Props,
    State,
}

pub fn start() -> Sender<Cmd> {
    let (tx, rx) = channel();
    let t = tx.clone();
    let _ = std::thread::Builder::new().name("media".into()).stack_size(256 << 10).spawn(move || {
        let _ = run(t, rx);
    });
    tx
}

/// The followed session and its event registrations. Dropping it unregisters, so
/// switching players for months does not pile up handlers.
struct Bound {
    s: Session,
    tokens: [i64; 3],
}

impl Bound {
    fn new(s: Session, tx: &Sender<Cmd>) -> Result<Bound> {
        let (a, b, c) = (tx.clone(), tx.clone(), tx.clone());
        let tokens = [
            s.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
                let _ = a.send(Cmd::Props);
                Ok(())
            }))?,
            s.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
                let _ = b.send(Cmd::Pick);
                Ok(())
            }))?,
            s.TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| {
                let _ = c.send(Cmd::State);
                Ok(())
            }))?,
        ];
        Ok(Bound { s, tokens })
    }
}

impl Drop for Bound {
    fn drop(&mut self) {
        let _ = self.s.RemoveMediaPropertiesChanged(self.tokens[0]);
        let _ = self.s.RemovePlaybackInfoChanged(self.tokens[1]);
        let _ = self.s.RemoveTimelinePropertiesChanged(self.tokens[2]);
    }
}

fn status(s: &Session) -> Status {
    s.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).unwrap_or(Status::Closed)
}

/// Prefers a session that is really playing over one that is merely "current".
fn pick(m: &GlobalSystemMediaTransportControlsSessionManager) -> Option<Session> {
    let cur = m.GetCurrentSession().ok();
    if cur.as_ref().is_some_and(|c| status(c) == Status::Playing) {
        return cur;
    }
    m.GetSessions().ok()?.into_iter().find(|s| status(s) == Status::Playing).or(cur)
}

fn read(s: &Session, t: &mut Track) -> Result<()> {
    let info = s.GetPlaybackInfo()?;
    t.playing = info.PlaybackStatus()? == Status::Playing;
    if let Ok(c) = info.Controls() {
        t.can_next = c.IsNextEnabled().unwrap_or(false);
        t.can_prev = c.IsPreviousEnabled().unwrap_or(false);
        t.can_seek = c.IsPlaybackPositionEnabled().unwrap_or(false);
    }
    if let Ok(l) = s.GetTimelineProperties() {
        let sec = |v: i64| v as f64 / 1e7;
        t.dur = sec(l.EndTime()?.Duration - l.StartTime()?.Duration);
        t.pos = sec(l.Position()?.Duration);
        let at = l.LastUpdatedTime()?.UniversalTime;
        if t.playing && at > 0 {
            let f = unsafe { GetSystemTimeAsFileTime() };
            let now = (f.dwHighDateTime as i64) << 32 | f.dwLowDateTime as i64;
            let age = sec(now - at);
            if (0.0..t.dur).contains(&(t.pos + age)) {
                t.pos += age;
            }
        }
    }
    Ok(())
}

fn props(s: &Session, t: &mut Track) -> Result<Option<crate::gfx::Image>> {
    let p = s.TryGetMediaPropertiesAsync()?.join()?;
    t.title = p.Title()?.to_string();
    t.artist = p.Artist()?.to_string();
    let img = p.Thumbnail().and_then(|r| r.OpenReadAsync()?.join()).and_then(|r| {
        let s: IStream = unsafe { CreateStreamOverRandomAccessStream(&r)? };
        let img = sys::decode(&s, 192);
        let _ = r.Close();
        img
    });
    Ok(img.ok())
}

fn run(tx: Sender<Cmd>, rx: Receiver<Cmd>) -> Result<()> {
    unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
    let m = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?.join()?;
    let (a, b) = (tx.clone(), tx.clone());
    m.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
        let _ = a.send(Cmd::Pick);
        Ok(())
    }))?;
    m.SessionsChanged(&TypedEventHandler::new(move |_, _| {
        let _ = b.send(Cmd::Pick);
        Ok(())
    }))?;

    let mut cur: Option<Bound> = None;
    let mut t = Track::default();
    let _ = tx.send(Cmd::Pick);
    while let Ok(first) = rx.recv() {
        let (mut re_pick, mut re_props, mut re_state) = (false, false, false);
        // Players fire events in bursts. Merge what is queued into one update.
        for c in std::iter::once(first).chain(std::iter::from_fn(|| rx.try_recv().ok())) {
            let s = cur.as_ref().map(|c| &c.s);
            match (c, s) {
                (Cmd::Pick, _) => re_pick = true,
                (Cmd::Props, _) => re_props = true,
                (Cmd::State, _) => re_state = true,
                (Cmd::Toggle, Some(s)) => drop(s.TryTogglePlayPauseAsync()),
                (Cmd::Next, Some(s)) => drop(s.TrySkipNextAsync()),
                (Cmd::Prev, Some(s)) => drop(s.TrySkipPreviousAsync()),
                (Cmd::Seek(p), Some(s)) => drop(s.TryChangePlaybackPositionAsync((p * 1e7) as i64)),
                _ => {}
            }
        }
        if re_pick {
            re_state = true;
            let new = pick(&m);
            if new != cur.as_ref().map(|c| c.s.clone()) {
                cur = new.and_then(|s| Bound::new(s, &tx).ok());
                t = Track::default();
                re_props = true;
                match &cur {
                    Some(c) => t.app = c.s.SourceAppUserModelId().map(|s| s.to_string()).unwrap_or_default(),
                    None => post(Ev::Track(None)),
                }
            }
        }
        let Some(c) = &cur else { continue };
        if re_state || re_props {
            let _ = read(&c.s, &mut t);
        }
        if re_props {
            let before = (t.title.clone(), t.artist.clone());
            if let Ok(cover) = props(&c.s, &mut t) {
                // Text first, the picture may arrive with a later event.
                post(Ev::Track(Some(t.clone())));
                if cover.is_some() || before != (t.title.clone(), t.artist.clone()) {
                    post(Ev::Cover(cover));
                }
            }
        } else if re_state {
            post(Ev::Track(Some(t.clone())));
        }
    }
    Ok(())
}
