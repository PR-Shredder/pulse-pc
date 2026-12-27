//! A click on the song in Discord opens it here. Discord only takes web links, so the title leads to
//! a small page (docs/open.html of the Pulse repository) that opens `pulse://open?v=<video>` or
//! `pulse://open?sc=<artist/track>`; the installer registers those links to pulse.exe. The start
//! that gets the link leaves it in a file, which the Pulse that is open (this one, or the one
//! already running) picks up.

use super::*;

pub(super) const PAGE: &str = "https://seltenbas-lang.github.io/Pulse/open.html";
const FILE: &str = "open-link.txt";
const SOUNDCLOUD: &str = "https://soundcloud.com/";

fn soundcloud_path(p: &str) -> Option<&str> {
    let ok = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    (p.split('/').count() >= 2 && p.split('/').all(ok)).then_some(p)
}

/// The page that opens this song (its YouTube or SoundCloud address) in Pulse.
pub(super) fn page_link(song: &str) -> Option<String> {
    match song.strip_prefix(SOUNDCLOUD) {
        Some(p) => soundcloud_path(p.split('?').next()?).map(|p| format!("{PAGE}?sc={p}")),
        None => pulse_net::youtube::video_id(song).map(|id| format!("{PAGE}?v={id}")),
    }
}

/// `pulse://open?…` -> the song's address. Any web page can send one of these, so only a video id
/// or a SoundCloud path gets through.
fn song_of(link: &str) -> Option<String> {
    let query = link.trim().strip_prefix("pulse://open")?.trim_start_matches('/').strip_prefix('?')?;
    match query.split_once('=')? {
        ("v", id) if id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') => {
            Some(format!("https://music.youtube.com/watch?v={id}"))
        }
        ("sc", p) => soundcloud_path(p).map(|p| format!("{SOUNDCLOUD}{p}")),
        _ => None,
    }
}

/// Started by such a link: it is kept for the open Pulse.
pub(super) fn keep(data_dir: &Path) {
    if let Some(song) = std::env::args_os().nth(1).as_deref().and_then(|a| a.to_str()).and_then(song_of) {
        let _ = std::fs::write(data_dir.join(FILE), song);
    }
}

impl App {
    /// Shows the song of a kept link: its page when it is the one playing, else found by its address.
    pub(super) fn open_kept_link(&mut self) {
        let file = self.platform.data_dir.join(FILE);
        let Ok(song) = std::fs::read_to_string(&file) else { return };
        let _ = std::fs::remove_file(&file);
        let here = self.current.as_ref().and_then(share_link).and_then(|l| page_link(&l));
        if here.is_some() && here == page_link(&song) && !self.mirrored() {
            self.open_song_page();
        } else {
            self.search(song);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_there_and_back() {
        let yt = "https://music.youtube.com/watch?v=kXYiU_JCYtU";
        assert_eq!(page_link(yt).unwrap(), format!("{PAGE}?v=kXYiU_JCYtU"));
        assert_eq!(song_of("pulse://open?v=kXYiU_JCYtU").as_deref(), Some(yt));
        assert_eq!(song_of("pulse://open/?v=kXYiU_JCYtU").as_deref(), Some(yt));
        let sc = "https://soundcloud.com/artist/some-track";
        assert_eq!(page_link(sc).unwrap(), format!("{PAGE}?sc=artist/some-track"));
        assert_eq!(song_of("pulse://open?sc=artist/some-track").as_deref(), Some(sc));
        for bad in ["pulse://open?v=short", "pulse://open?v=kXYiU_JCYtU&x=1", "pulse://open?sc=../../x", "pulse://open?u=https://evil.example", "https://x"] {
            assert_eq!(song_of(bad), None, "{bad}");
        }
    }
}
