//! Settings → Sync: the "Sync now" button on the phone and on the computer makes their playlists the
//! same (pulse_core::playlist_sync decides how). They find each other and are encrypted as in Show
//! on Discord (discord.rs): same Wi-Fi, same 6-digit code.
//!
//! The phone always opens the door: it listens on a port and tells the computer which, and the
//! computer connects to it (Windows Firewall stops connections coming in, not going out). The
//! computer's button asks the phone to do that. The phone sends its playlists; the computer merges
//! them with its own and sends the result back.

use super::*;
use pulse_core::{playlist_sync, presence};
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};

/// the phone's playlists are ready on a port: {"port"}
pub(super) const KIND_READY: u8 = 3;
/// the computer's button: {"ask": when it was pressed}
const KIND_ASK: u8 = 4;
/// {"id", "playlists", "name"}
const KIND_PLAYLISTS: u8 = 5;

/// How long the two look for each other.
const LOOKING: Duration = Duration::from_secs(8);
/// The playlists as the last sync left them, and that sync's id (both sides have the same).
const BASE: &str = "pulse_sync_base";
const ID: &str = "pulse_sync_id";

/// This is the phone ($PULSE_PHONE: a second Pulse on a computer plays the phone, for testing).
pub(super) fn is_phone() -> bool {
    cfg!(target_os = "android") || std::env::var_os("PULSE_PHONE").is_some()
}

fn send(s: &mut TcpStream, code: &str, body: &Value) -> std::io::Result<()> {
    let p = presence::seal(code, KIND_PLAYLISTS, body);
    s.write_all(&(p.len() as u32).to_le_bytes())?;
    s.write_all(&p)
}

fn receive(s: &mut TcpStream, code: &str) -> std::io::Result<Value> {
    let mut len = [0u8; 4];
    s.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len);
    if len > 64 << 20 {
        return Err(std::io::Error::other("too big"));
    }
    let mut p = vec![0u8; len as usize];
    s.read_exact(&mut p)?;
    match presence::open::<Value>(code, &p) {
        Some((KIND_PLAYLISTS, v)) => Ok(v),
        _ => Err(std::io::Error::other("the code is different")),
    }
}

fn patient(s: &TcpStream) -> std::io::Result<()> {
    s.set_nonblocking(false)?;
    s.set_read_timeout(Some(Duration::from_secs(20)))?;
    s.set_write_timeout(Some(Duration::from_secs(20)))
}

fn shout() -> std::io::Result<UdpSocket> {
    let u = UdpSocket::bind("0.0.0.0:0")?;
    u.set_broadcast(true)?;
    Ok(u)
}

/// The phone: opens the door, calls the computer until it comes, sends `mine`, gets the result.
fn meet(code: &str, to: &[SocketAddr], mine: &Value) -> Result<Value, String> {
    let e = |e: std::io::Error| format!("Sync stopped: {e}");
    let door = TcpListener::bind("0.0.0.0:0").map_err(e)?;
    door.set_nonblocking(true).map_err(e)?;
    let port = door.local_addr().map_err(e)?.port();
    let u = shout().map_err(e)?;
    let started = Instant::now();
    let mut called: Option<Instant> = None;
    while started.elapsed() < LOOKING {
        if called.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) {
            called = Some(Instant::now());
            for a in to {
                let _ = u.send_to(&presence::seal(code, KIND_READY, &json!({ "port": port })), a);
            }
        }
        match door.accept() {
            Ok((mut s, _)) => {
                patient(&s).map_err(e)?;
                send(&mut s, code, mine).map_err(e)?;
                return receive(&mut s, code).map_err(e);
            }
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
    Err("Couldn't find Pulse on your computer. Open it there, on the same Wi-Fi, and check the code".into())
}

/// The computer: the phone at `phone` is ready. On a thread of its own.
pub(super) fn answer(code: String, phone: SocketAddr) {
    later(|a| a.sync_looking.store(false, Ordering::Release));
    let r = (|| -> std::io::Result<()> {
        let mut s = TcpStream::connect_timeout(&phone, Duration::from_secs(5))?;
        patient(&s)?;
        let theirs = receive(&mut s, &code)?;
        let (tx, rx) = std::sync::mpsc::channel();
        later(move |a| {
            let _ = tx.send(a.sync_merge(&theirs));
        });
        let (mine, merged) = rx.recv().map_err(std::io::Error::other)?;
        send(&mut s, &code, &merged)?;
        later(move |a| a.sync_adopt(&mine, &merged, "your phone"));
        Ok(())
    })();
    if let Err(e) = r {
        journal(&format!("sync: {e}"));
        later(move |a| a.sync_failed(&format!("Sync stopped: {e}")));
    }
}

/// Songs that are files on one device can't play on the other: they stay out of the sync.
fn is_file(t: &Value) -> bool {
    t.get("path").is_some() || t.get("isLocal").is_some_and(js::truthy)
}

/// The playlists as they travel: without files and pictures of this device.
fn shared(pls: &[Value]) -> Vec<Value> {
    pls.iter()
        .cloned()
        .map(|mut p| {
            p["tracks"] = js::list(p.get("tracks")).iter().filter(|t| !is_file(t)).cloned().collect();
            if js::str_or_empty(p.get("cover")).starts_with("file://")
                && let Some(o) = p.as_object_mut()
            {
                o.remove("cover");
            }
            p
        })
        .collect()
}

/// The synced playlists with this device's own files (at their places) and pictures back in.
fn with_own(merged: &[Value], old: &[Value]) -> Vec<Value> {
    let is = |p: &Value, q: &Value, k: &str| js::str_or_empty(p.get(k)).trim().to_lowercase() == js::str_or_empty(q.get(k)).trim().to_lowercase();
    merged
        .iter()
        .cloned()
        .map(|mut p| {
            // (the first sync gives a playlist the other side's id: then its name tells)
            let own = old
                .iter()
                .find(|o| is(o, &p, "id"))
                .or_else(|| old.iter().find(|o| is(o, &p, "name") && !merged.iter().any(|m| is(m, o, "id"))));
            let Some(own) = own else { return p };
            if js::str_or_empty(own.get("cover")).starts_with("file://") {
                p["cover"] = own["cover"].clone();
            }
            let mut tracks = js::list(p.get("tracks")).to_vec();
            for (i, t) in js::list(own.get("tracks")).iter().enumerate().filter(|(_, t)| is_file(t)) {
                tracks.insert(i.min(tracks.len()), t.clone());
            }
            p["tracks"] = json!(tracks);
            p
        })
        .collect()
}

impl App {
    /// The code both sides know: typed in on the phone, made on the computer.
    fn sync_code(&self) -> String {
        if is_phone() { self.discord_code() } else { presence::clean_code(self.store.get("pulse_discord_host_code").unwrap_or("")) }
    }

    /// "Sync now".
    pub(super) fn sync_playlists(&mut self) {
        let code = self.sync_code();
        if code.len() != 6 {
            self.toast("First enter the 6-digit code that Pulse on your computer shows here");
            return;
        }
        if self.syncing {
            return;
        }
        self.syncing = true;
        let to = self.link_targets();
        if is_phone() {
            self.toast("Looking for your computer…");
            let mine = shared(&self.store.list(PLAYLISTS));
            let body = json!({ "id": self.store.get(ID).unwrap_or(""), "playlists": mine });
            std::thread::spawn(move || {
                let r = meet(&code, &to, &body);
                later(move |a| match r {
                    Ok(v) => a.sync_adopt(&mine, &v, &js::str_or_empty(v.get("name"))),
                    Err(e) => a.sync_failed(&e),
                });
            });
            return;
        }
        self.toast("Looking for your phone…");
        let looking = Arc::new(AtomicBool::new(true));
        self.sync_looking = looking.clone();
        std::thread::spawn(move || {
            let body = json!({ "ask": now_ms() });
            let started = Instant::now();
            while looking.load(Ordering::Acquire) && started.elapsed() < LOOKING {
                if let Ok(u) = shout() {
                    for a in &to {
                        let _ = u.send_to(&presence::seal(&code, KIND_ASK, &body), a);
                    }
                }
                std::thread::sleep(Duration::from_secs(1));
            }
            if looking.load(Ordering::Acquire) {
                later(|a| a.sync_failed("Couldn't reach your phone. Open Pulse on it, on the same Wi-Fi, or press Sync now there"));
            }
        });
    }

    /// The phone: listens for the computer's button.
    pub(super) fn listen_for_sync(&self) {
        if !is_phone() {
            return;
        }
        std::thread::spawn(|| {
            let Ok(u) = UdpSocket::bind(("0.0.0.0", presence::PORT)) else { return };
            let mut buf = [0u8; 2048];
            loop {
                let Ok((n, from)) = u.recv_from(&mut buf) else {
                    std::thread::sleep(Duration::from_secs(1));
                    continue;
                };
                let p = buf[..n].to_vec();
                later(move |a| a.sync_asked(&p, from.ip()));
            }
        });
    }

    fn sync_asked(&mut self, packet: &[u8], from: IpAddr) {
        let Some((KIND_ASK, v)) = presence::open::<Value>(&self.sync_code(), packet) else { return };
        // it asks once a second until the phone answers: once is enough
        let ask = js::num_or_zero(v.get("ask"));
        if ask != self.sync_asked_at {
            self.sync_asked_at = ask;
            self.link.bridge = Some(SocketAddr::new(from, presence::PORT));
            self.sync_playlists();
        }
    }

    /// The computer: its playlists as they are, and what goes back to the phone.
    fn sync_merge(&mut self, theirs: &Value) -> (Vec<Value>, Value) {
        let mine = shared(&self.store.list(PLAYLISTS));
        let id = js::str_or_empty(theirs.get("id"));
        // only the sync both sides remember tells what was removed since
        let base = (!id.is_empty() && self.store.get(ID) == Some(id.as_str())).then(|| self.store.list(BASE));
        let merged = playlist_sync::merge(base.as_deref(), &mine, js::list(theirs.get("playlists")), canonical_id);
        let id = pulse_core::backup::new_playlist_id(now_ms() as u64, self.seed);
        let name = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "your computer".into());
        (mine, json!({ "id": id, "playlists": merged, "name": name }))
    }

    /// Both: the merged playlists take the place of this device's, which were `sent`.
    fn sync_adopt(&mut self, sent: &[Value], merged: &Value, who: &str) {
        let old = self.store.list(PLAYLISTS);
        if shared(&old) != sent {
            self.sync_failed("The playlists changed during the sync. Press Sync now again");
            return;
        }
        self.syncing = false;
        let open = self.playlist.and_then(|i| old.get(i)).map(|p| js::str_or_empty(p.get("id")));
        let new = js::list(merged.get("playlists")).to_vec();
        let pls = with_own(&new, &old);
        self.store.set_json(BASE, &Value::Array(new));
        self.store.set(ID, js::str_or_empty(merged.get("id")));
        self.playlist = open.and_then(|id| pls.iter().position(|p| js::str_or_empty(p.get("id")) == id));
        if self.playlist.is_none() && self.ui.get_page() == 5 {
            self.nav(0);
        }
        let n = pls.len();
        self.save_playlists(pls);
        journal(&format!("sync: {n} playlists"));
        self.toast(&format!("Synced with {who}: {}", plural(n, "playlist")));
    }

    fn sync_failed(&mut self, why: &str) {
        self.syncing = false;
        self.toast(why);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_and_pictures_stay_on_their_device() {
        let old = [json!({ "id": "1", "name": "Mix", "cover": "file:///c.img", "tracks": [{ "id": "a" }, { "id": "f", "path": "/f.mp3" }, { "id": "b" }] })];
        let sent = shared(&old);
        assert_eq!(sent[0]["tracks"], json!([{ "id": "a" }, { "id": "b" }]));
        assert!(sent[0].get("cover").is_none());
        // it comes back with another id (the first sync) and a new song
        let merged = [json!({ "id": "9", "name": "mix", "tracks": [{ "id": "a" }, { "id": "b" }, { "id": "c" }] })];
        let back = with_own(&merged, &old);
        assert_eq!(back[0]["cover"], "file:///c.img");
        assert_eq!(back[0]["tracks"], json!([{ "id": "a" }, { "id": "f", "path": "/f.mp3" }, { "id": "b" }, { "id": "c" }]));
    }
}
