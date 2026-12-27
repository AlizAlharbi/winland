//! Discord voice through its official local RPC pipe: who is talking, mute, deafen
//! and leave. Discord only accepts apps it has approved or apps used by their own
//! creator, so the user connects with a Discord application of their own.

use crate::event::{Call, Ev, Link, Peer, post};
use crate::sys;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, Sender, channel};
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::{CancelIo, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::*;
use windows::core::PCWSTR;

#[derive(Clone, Default, PartialEq)]
pub struct Creds {
    pub id: String,
    pub secret: String,
    pub token: String,
    pub refresh: String,
}

pub enum Cmd {
    /// Something hints that Discord may have just started.
    Nudge,
    /// Use these credentials. `ask` allows Discord's permission window.
    Connect { creds: Creds, ask: bool },
    Forget,
    Mute(bool),
    Deafen(bool),
    Leave,
}

#[derive(Clone)]
pub struct Discord {
    tx: Sender<Cmd>,
    wake: isize,
}

impl Discord {
    pub fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
        unsafe {
            let _ = SetEvent(HANDLE(self.wake as *mut _));
        }
    }
}

/// `save` receives fresh tokens so they can be stored.
pub fn start(save: impl Fn(&Creds) + Send + 'static) -> Discord {
    let (tx, rx) = channel();
    let wake = unsafe { CreateEventW(None, false, false, PCWSTR::null()) }.unwrap_or_default().0 as isize;
    let _ = std::thread::Builder::new().name("discord".into()).stack_size(256 << 10).spawn(move || {
        let mut s = Session { rx, wake: HANDLE(wake as *mut _), creds: None, ask: false, save: Box::new(save) };
        s.run();
    });
    Discord { tx, wake }
}

struct Pipe {
    h: HANDLE,
    ev_r: HANDLE,
    ev_w: HANDLE,
    /// Boxed: the kernel holds this address while a read is pending.
    ov: Box<OVERLAPPED>,
    chunk: Box<[u8; 8192]>,
    pending: bool,
    acc: Vec<u8>,
}

impl Pipe {
    fn open() -> Option<Pipe> {
        for i in 0..10 {
            let name = sys::wide(&format!("\\\\.\\pipe\\discord-ipc-{i}"));
            unsafe {
                let Ok(h) = CreateFileW(
                    &name,
                    GENERIC_READ.0 | GENERIC_WRITE.0,
                    FILE_SHARE_NONE,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED,
                    None,
                ) else {
                    continue;
                };
                let ev = || CreateEventW(None, true, false, PCWSTR::null()).unwrap_or_default();
                return Some(Pipe {
                    h,
                    ev_r: ev(),
                    ev_w: ev(),
                    ov: Box::default(),
                    chunk: Box::new([0; 8192]),
                    pending: false,
                    acc: vec![],
                });
            }
        }
        None
    }

    fn write(&mut self, op: u32, v: &Value) -> bool {
        let body = v.to_string();
        let mut b = Vec::with_capacity(8 + body.len());
        b.extend_from_slice(&op.to_le_bytes());
        b.extend_from_slice(&(body.len() as u32).to_le_bytes());
        b.extend_from_slice(body.as_bytes());
        unsafe {
            let mut ov = OVERLAPPED { hEvent: self.ev_w, ..Default::default() };
            let r = WriteFile(self.h, Some(&b), None, Some(&mut ov));
            if r.is_err() && GetLastError() != ERROR_IO_PENDING {
                return false;
            }
            let mut n = 0;
            GetOverlappedResult(self.h, &ov, &mut n, true).is_ok()
        }
    }

    /// Starts an asynchronous read unless one is already waiting.
    fn arm(&mut self) -> bool {
        if self.pending {
            return true;
        }
        unsafe {
            *self.ov = OVERLAPPED { hEvent: self.ev_r, ..Default::default() };
            let r = ReadFile(self.h, Some(&mut self.chunk[..]), None, Some(&mut *self.ov));
            self.pending = r.is_ok() || GetLastError() == ERROR_IO_PENDING;
        }
        self.pending
    }

    /// Finishes the read and returns the complete messages, None if Discord left.
    fn take(&mut self) -> Option<Vec<(u32, Value)>> {
        self.pending = false;
        let mut n = 0;
        unsafe { GetOverlappedResult(self.h, &*self.ov, &mut n, true).ok()? };
        if n == 0 {
            return None;
        }
        self.acc.extend_from_slice(&self.chunk[..n as usize]);
        let (msgs, used) = frames(&self.acc)?;
        self.acc.drain(..used);
        if self.acc.is_empty() && self.acc.capacity() > 32768 {
            self.acc = vec![];
        }
        Some(msgs)
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        unsafe {
            if self.pending {
                // The buffer must outlive the cancelled read.
                let _ = CancelIo(self.h);
                let mut n = 0;
                let _ = GetOverlappedResult(self.h, &*self.ov, &mut n, true);
            }
            for h in [self.h, self.ev_r, self.ev_w] {
                let _ = CloseHandle(h);
            }
        }
    }
}

/// Splits a byte stream into messages. None means the stream is not Discord's.
fn frames(b: &[u8]) -> Option<(Vec<(u32, Value)>, usize)> {
    let mut out = vec![];
    let mut at = 0;
    while b.len() - at >= 8 {
        let op = u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
        let len = u32::from_le_bytes(b[at + 4..at + 8].try_into().unwrap()) as usize;
        if op > 4 || len > 8 << 20 {
            return None;
        }
        if b.len() - at - 8 < len {
            break;
        }
        out.push((op, serde_json::from_slice(&b[at + 8..at + 8 + len]).unwrap_or(Value::Null)));
        at += 8 + len;
    }
    Some((out, at))
}

struct Session {
    rx: Receiver<Cmd>,
    wake: HANDLE,
    creds: Option<Creds>,
    ask: bool,
    save: Box<dyn Fn(&Creds) + Send>,
}

fn txt(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}

fn peer(v: &Value) -> Option<Peer> {
    let u = &v["user"];
    let id = u["id"].as_str()?.to_owned();
    let name = [&v["nick"], &u["global_name"], &u["username"]]
        .into_iter()
        .find_map(|n| n.as_str().filter(|s| !s.is_empty()))
        .unwrap_or("Someone")
        .to_owned();
    let s = &v["voice_state"];
    let on = |a: &str, b: &str| s[a].as_bool().unwrap_or(false) || s[b].as_bool().unwrap_or(false);
    Some(Peer {
        id,
        name,
        avatar: txt(&u["avatar"]),
        muted: on("mute", "self_mute"),
        deaf: on("deaf", "self_deaf"),
        speaking: false,
    })
}

/// Loads profile pictures on a thread that ends when it is done.
fn fetch_avatars(list: Vec<(String, String)>) {
    if list.is_empty() {
        return;
    }
    let _ = std::thread::Builder::new().name("avatars".into()).stack_size(256 << 10).spawn(move || {
        use windows::Win32::System::Com::*;
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        for (id, hash) in list {
            // Both parts come from the network: only plain ids and hashes go in a path.
            let ok = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
            if ok(&id) && ok(&hash) {
                let path = format!("/avatars/{id}/{hash}.png?size=64");
                if let Some((200, b)) = sys::https("GET", "cdn.discordapp.com", &path, None) {
                    if let Some(img) = sys::decode_bytes(&b, 64) {
                        post(Ev::Avatar(id, img));
                    }
                }
            }
        }
        unsafe { CoUninitialize() };
    });
}

enum End {
    Lost,
    Restart,
    Stop,
}

impl Session {
    /// Handles commands while there is no connection. False when Winland exits.
    fn idle(&mut self, c: Cmd) {
        match c {
            Cmd::Connect { creds, ask } => {
                self.creds = Some(creds);
                self.ask = ask;
            }
            Cmd::Forget => self.creds = None,
            _ => {}
        }
    }

    fn run(&mut self) {
        loop {
            let Some(creds) = self.creds.clone().filter(|c| !c.id.is_empty()) else {
                post(Ev::Link(Link::Off));
                match self.rx.recv() {
                    Ok(c) => self.idle(c),
                    Err(_) => return,
                }
                continue;
            };
            let end = match Pipe::open() {
                Some(p) => self.talk(p, creds),
                None => End::Lost,
            };
            post(Ev::Call(None));
            match end {
                End::Restart => continue,
                End::Lost => post(Ev::Link(Link::Waiting)),
                End::Stop => {}
            }
            // Sleeps until there is a reason to try again. Never polls.
            match self.rx.recv() {
                Ok(c) => self.idle(c),
                Err(_) => return,
            }
        }
    }

    fn token(&self, creds: &mut Creds, grant: &str) -> Result<(), String> {
        let form = format!(
            "client_id={}&client_secret={}&{grant}",
            sys::url_encode(&creds.id),
            sys::url_encode(&creds.secret)
        );
        let (code, b) = sys::https("POST", "discord.com", "/api/oauth2/token", Some(&form))
            .ok_or("Could not reach discord.com")?;
        let v: Value = serde_json::from_slice(&b).unwrap_or(Value::Null);
        if code != 200 {
            let e = v["error_description"].as_str().or(v["error"].as_str()).unwrap_or("Discord refused the login");
            return Err(match v["error"].as_str() {
                Some("invalid_client") => "The client secret is not right".into(),
                _ => e.to_owned(),
            });
        }
        creds.token = txt(&v["access_token"]);
        creds.refresh = txt(&v["refresh_token"]);
        (self.save)(creds);
        Ok(())
    }

    fn talk(&mut self, mut p: Pipe, mut creds: Creds) -> End {
        let fail = |m: String| {
            post(Ev::Link(Link::Failed(m)));
            End::Stop
        };
        if !p.write(0, &json!({"v": 1, "client_id": creds.id})) {
            return End::Lost;
        }
        let mut call: Option<Call> = None;
        let mut chan = String::new();
        let mut me = String::new();
        let (mut muted, mut deaf) = (false, false);
        let mut asked: Vec<(String, String)> = vec![];
        let mut refreshed = false;
        let mut out: VecDeque<Value> = VecDeque::new();
        let cmd = |c: &str, args: Value| json!({"cmd": c, "args": args, "nonce": c});
        let sub = |on: bool, evt: &str, args: Value| {
            let c = if on { "SUBSCRIBE" } else { "UNSUBSCRIBE" };
            json!({"cmd": c, "evt": evt, "args": args, "nonce": evt})
        };
        const PER_CALL: [&str; 5] =
            ["VOICE_STATE_CREATE", "VOICE_STATE_UPDATE", "VOICE_STATE_DELETE", "SPEAKING_START", "SPEAKING_STOP"];

        loop {
            while let Some(v) = out.pop_front() {
                if !p.write(1, &v) {
                    return End::Lost;
                }
            }
            if !p.arm() {
                return End::Lost;
            }
            let r = unsafe { WaitForMultipleObjects(&[p.ev_r, self.wake], false, INFINITE) };
            if r == WAIT_FAILED {
                return End::Lost;
            }
            while let Ok(c) = self.rx.try_recv() {
                match c {
                    Cmd::Nudge => {}
                    Cmd::Connect { .. } => {
                        self.idle(c);
                        return End::Restart;
                    }
                    Cmd::Forget => {
                        self.idle(c);
                        return End::Restart;
                    }
                    Cmd::Mute(m) => {
                        let mut a = json!({"mute": m});
                        // Unmuting while deafened has to lift both, as in Discord itself.
                        if !m && deaf {
                            a["deaf"] = json!(false);
                        }
                        out.push_back(cmd("SET_VOICE_SETTINGS", a));
                    }
                    Cmd::Deafen(d) => out.push_back(cmd("SET_VOICE_SETTINGS", json!({"deaf": d}))),
                    Cmd::Leave => out.push_back(cmd("SELECT_VOICE_CHANNEL", json!({"channel_id": null}))),
                }
            }
            if r != WAIT_OBJECT_0 {
                continue;
            }
            let Some(msgs) = p.take() else { return End::Lost };
            let mut changed = false;
            for (op, v) in msgs {
                if op == 2 {
                    let m = v["message"].as_str().unwrap_or("Discord closed the connection");
                    return fail(if v["code"] == 4000 { "The application ID is not right".into() } else { m.into() });
                }
                if op == 3 {
                    p.write(4, &v);
                    continue;
                }
                let d = &v["data"];
                let is_err = v["evt"] == "ERROR";
                match v["cmd"].as_str().unwrap_or_default() {
                    "DISPATCH" => match v["evt"].as_str().unwrap_or_default() {
                        "READY" => {
                            if !creds.token.is_empty() {
                                out.push_back(cmd("AUTHENTICATE", json!({"access_token": creds.token})));
                            } else if self.ask {
                                self.ask = false;
                                post(Ev::Link(Link::Asking));
                                out.push_back(cmd(
                                    "AUTHORIZE",
                                    json!({"client_id": creds.id, "scopes": ["rpc", "rpc.voice.read", "rpc.voice.write"]}),
                                ));
                            } else {
                                return fail("Press Connect to link Discord".into());
                            }
                        }
                        "VOICE_CHANNEL_SELECT" => {
                            out.push_back(cmd("GET_SELECTED_VOICE_CHANNEL", json!({})));
                        }
                        "VOICE_SETTINGS_UPDATE" => {
                            muted = d["mute"].as_bool().unwrap_or(muted);
                            deaf = d["deaf"].as_bool().unwrap_or(deaf);
                            changed = true;
                        }
                        e @ ("SPEAKING_START" | "SPEAKING_STOP") => {
                            if let Some(c) = &mut call {
                                for q in c.peers.iter_mut().filter(|q| d["user_id"] == q.id.as_str()) {
                                    q.speaking = e == "SPEAKING_START";
                                    changed = true;
                                }
                            }
                        }
                        "VOICE_STATE_DELETE" => {
                            if let Some(c) = &mut call {
                                c.peers.retain(|q| d["user"]["id"] != q.id.as_str());
                                changed = true;
                            }
                        }
                        "VOICE_STATE_CREATE" | "VOICE_STATE_UPDATE" => {
                            if let (Some(c), Some(mut q)) = (&mut call, peer(d)) {
                                match c.peers.iter_mut().find(|o| o.id == q.id) {
                                    Some(o) => {
                                        q.speaking = o.speaking && !q.muted;
                                        *o = q;
                                    }
                                    None => c.peers.push(q),
                                }
                                changed = true;
                            }
                        }
                        _ => {}
                    },
                    "AUTHORIZE" => {
                        let Some(code) = d["code"].as_str().filter(|_| !is_err) else {
                            return fail(d["message"].as_str().unwrap_or("Discord access was declined").into());
                        };
                        let grant = format!(
                            "grant_type=authorization_code&code={}&redirect_uri=http%3A%2F%2Flocalhost",
                            sys::url_encode(code)
                        );
                        if let Err(e) = self.token(&mut creds, &grant) {
                            return fail(e);
                        }
                        self.creds = Some(creds.clone());
                        out.push_back(cmd("AUTHENTICATE", json!({"access_token": creds.token})));
                    }
                    "AUTHENTICATE" if is_err => {
                        // Tokens last a week. Renew once, quietly.
                        if refreshed || creds.refresh.is_empty() {
                            creds.token.clear();
                            creds.refresh.clear();
                            self.creds = Some(creds.clone());
                            return fail("Discord login expired, press Connect".into());
                        }
                        refreshed = true;
                        let grant = format!("grant_type=refresh_token&refresh_token={}", sys::url_encode(&creds.refresh));
                        if let Err(e) = self.token(&mut creds, &grant) {
                            return fail(e);
                        }
                        self.creds = Some(creds.clone());
                        out.push_back(cmd("AUTHENTICATE", json!({"access_token": creds.token})));
                    }
                    "AUTHENTICATE" => {
                        me = txt(&d["user"]["id"]);
                        post(Ev::Link(Link::Ready));
                        out.push_back(sub(true, "VOICE_CHANNEL_SELECT", json!({})));
                        out.push_back(sub(true, "VOICE_SETTINGS_UPDATE", json!({})));
                        out.push_back(cmd("GET_VOICE_SETTINGS", json!({})));
                        out.push_back(cmd("GET_SELECTED_VOICE_CHANNEL", json!({})));
                    }
                    "GET_VOICE_SETTINGS" | "SET_VOICE_SETTINGS" if !is_err => {
                        muted = d["mute"].as_bool().unwrap_or(muted);
                        deaf = d["deaf"].as_bool().unwrap_or(deaf);
                        changed = true;
                    }
                    "GET_SELECTED_VOICE_CHANNEL" if !is_err => {
                        let id = txt(&d["id"]);
                        if id != chan {
                            if !chan.is_empty() {
                                out.extend(PER_CALL.map(|e| sub(false, e, json!({"channel_id": chan}))));
                            }
                            if !id.is_empty() {
                                out.extend(PER_CALL.map(|e| sub(true, e, json!({"channel_id": id}))));
                            }
                            chan = id;
                        }
                        call = (!chan.is_empty()).then(|| Call {
                            channel: d["name"].as_str().filter(|s| !s.is_empty()).unwrap_or("Voice call").to_owned(),
                            me: me.clone(),
                            peers: d["voice_states"].as_array().into_iter().flatten().filter_map(peer).collect(),
                            ..Default::default()
                        });
                        changed = true;
                    }
                    _ => {}
                }
            }
            if changed {
                if let Some(c) = &mut call {
                    c.muted = muted || deaf;
                    c.deaf = deaf;
                    let new: Vec<_> = c
                        .peers
                        .iter()
                        .map(|q| (q.id.clone(), q.avatar.clone()))
                        .filter(|q| !q.1.is_empty() && !asked.contains(q))
                        .take(12)
                        .collect();
                    asked.extend(new.iter().cloned());
                    fetch_avatars(new);
                } else {
                    asked.clear();
                }
                post(Ev::Call(call.clone()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(op: u32, s: &str) -> Vec<u8> {
        [&op.to_le_bytes()[..], &(s.len() as u32).to_le_bytes(), s.as_bytes()].concat()
    }

    #[test]
    fn messages_survive_any_split() {
        let all = [frame(1, r#"{"cmd":"A"}"#), frame(3, "{}"), frame(1, r#"{"x":"مرحبا"}"#)].concat();
        for cut in 0..all.len() {
            let (mut got, used) = frames(&all[..cut]).unwrap();
            let rest = [&all[used..cut], &all[cut..]].concat();
            got.extend(frames(&rest).unwrap().0);
            assert_eq!(got.len(), 3);
            assert_eq!(got[0].1["cmd"], "A");
        }
        assert!(frames(&frame(77, "{}")).is_none());
    }

    #[test]
    fn peer_uses_nick_then_display_name() {
        let v = json!({"nick": "", "user": {"id": "1", "username": "ali_z", "global_name": "Ali", "avatar": null},
                       "voice_state": {"self_mute": true, "mute": false}});
        let p = peer(&v).unwrap();
        assert_eq!((p.name.as_str(), p.muted, p.deaf, p.avatar.as_str()), ("Ali", true, false, ""));
        assert!(peer(&json!({"user": {}})).is_none());
    }
}
