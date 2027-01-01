//! Settings > About > Updates: new versions are published as releases of the app's GitHub
//! repository. Pulse looks at the latest one (quietly once a day, or on "Check now"), and when it
//! is newer, downloads its installer and runs it: the APK on Android, Pulse-Setup-<version>.exe
//! on Windows, the distribution's package or the AppImage on Linux,
//! Pulse-<version>-mac.dmg on a Mac.

use super::*;

/// Where releases are published; full releases and betas (pre-releases) alike. The repository by its
/// number: the account can be renamed without cutting off installed apps.
/// Every system's files are in the same releases, of the Pulse repository.
pub const ALL_RELEASES: &str = "https://api.github.com/repositories/1447827089/releases?per_page=20";
/// What this build installs: the APK, the Windows installer or a Linux package.
fn package() -> (&'static str, &'static str) {
    #[cfg(target_os = "android")]
    return ("", ".apk");
    #[cfg(windows)]
    return ("Setup", ".exe");
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    match installed() {
        #[cfg(target_os = "macos")]
        _ => ("", ".dmg"),
        #[cfg(target_os = "linux")]
        Installed::AppImage(_) => ("", ".AppImage"),
        #[cfg(target_os = "linux")]
        Installed::Pacman => ("", ".pkg.tar.zst"),
        #[cfg(target_os = "linux")]
        Installed::Apt | Installed::Other => ("", ".deb"),
    }
}

/// How this Pulse got onto the computer, so an update goes the same way.
#[cfg(any(target_os = "linux", target_os = "macos"))]
enum Installed {
    /// Pulse.app
    #[cfg(target_os = "macos")]
    App(PathBuf),
    #[cfg(target_os = "linux")]
    AppImage(PathBuf),
    #[cfg(target_os = "linux")]
    Pacman,
    #[cfg(target_os = "linux")]
    Apt,
    Other,
}

#[cfg(target_os = "linux")]
const BIN: &str = "/usr/bin/pulse";

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn installed() -> &'static Installed {
    static HOW: std::sync::OnceLock<Installed> = std::sync::OnceLock::new();
    #[cfg(target_os = "macos")]
    return HOW.get_or_init(|| {
        // Pulse.app/Contents/MacOS/pulse; opened from the disk image or straight from Downloads (macOS
        // then runs a hidden copy) there's nothing to replace
        let app = std::env::current_exe().ok().and_then(|p| p.ancestors().nth(3).map(Path::to_path_buf));
        match app {
            Some(p) if p.extension().is_some_and(|e| e == "app") && !p.starts_with("/Volumes") && !p.to_string_lossy().contains("/AppTranslocation/") => {
                Installed::App(p)
            }
            _ => Installed::Other,
        }
    });
    #[cfg(target_os = "linux")]
    HOW.get_or_init(|| {
        if let Some(p) = std::env::var_os("APPIMAGE") {
            return Installed::AppImage(p.into());
        }
        let owns = |cmd: &str, ask: &str| std::process::Command::new(cmd).args([ask, BIN]).output().is_ok_and(|o| o.status.success());
        if std::env::current_exe().is_ok_and(|p| p == Path::new(BIN)) {
            if owns("pacman", "-Qo") {
                return Installed::Pacman;
            }
            if owns("dpkg", "-S") {
                return Installed::Apt;
            }
        }
        Installed::Other
    })
}

/// Puts the downloaded version in place. A package needs the administrator: the system asks for the
/// password, so not on the UI thread. An empty error: the person said no.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn install(file: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let Installed::App(app) = installed() else {
            return Err("drag Pulse into Applications first".into());
        };
        // copied next to it and then swapped, so there's always a whole Pulse
        let script = r#"set -e
m=$(mktemp -d); trap 'hdiutil detach -quiet "$m" || true; rmdir "$m"' EXIT
hdiutil attach -quiet -nobrowse -readonly -mountpoint "$m" "$1"
rm -rf "$2.new" "$2.old"; ditto "$m/Pulse.app" "$2.new"
mv "$2" "$2.old"; mv "$2.new" "$2"; rm -rf "$2.old""#;
        let o = std::process::Command::new("sh").args(["-c", script, "sh"]).arg(file).arg(app).output().map_err(|e| e.to_string())?;
        if o.status.success() {
            return Ok(());
        }
        return Err(String::from_utf8_lossy(&o.stderr).lines().rfind(|l| !l.trim().is_empty()).unwrap_or("it didn't work").to_string());
    }
    #[cfg(target_os = "linux")]
    install_package(file)
}

#[cfg(target_os = "linux")]
fn install_package(file: &Path) -> Result<(), String> {
    let cmd: &[&str] = match installed() {
        Installed::AppImage(old) => {
            // next to it and then renamed: never half a file, and the running one isn't disturbed
            use std::os::unix::fs::PermissionsExt;
            let new = old.with_extension("new");
            return std::fs::copy(file, &new)
                .and_then(|_| std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755)))
                .and_then(|()| std::fs::rename(&new, old))
                .map_err(|e| e.to_string());
        }
        Installed::Pacman => &["pacman", "-U", "--noconfirm"],
        Installed::Apt => &["apt-get", "install", "-y"],
        Installed::Other => return Err("this copy wasn't installed from a package".into()),
    };
    let o = std::process::Command::new("pkexec").args(cmd).arg(file).output().map_err(|e| format!("pkexec: {e}"))?;
    match o.status.code() {
        Some(0) => Ok(()),
        Some(126) => Err(String::new()),
        Some(127) => Err("your desktop couldn't ask for the password".into()),
        _ => Err(String::from_utf8_lossy(&o.stderr).lines().rfind(|l| !l.trim().is_empty()).unwrap_or("it didn't work").to_string()),
    }
}
#[cfg(target_os = "android")]
const AGENT: &str = "Pulse-Android";
#[cfg(not(target_os = "android"))]
const AGENT: &str = "Pulse-PC";
const DAY_MS: f64 = 24.0 * 3600.0 * 1000.0;

/// What a question shown with `App::ask` is about.
pub(super) enum Ask {
    /// install this beta: version, APK url, APK size
    InstallBeta(String, String, u64),
    /// a playlist's new name (typed into the box), by playlist id
    RenamePlaylist(String),
    DescribePlaylist(String),
    DeletePlaylist(String),
}

#[derive(Default)]
pub(super) struct State {
    /// what the Updates row says
    pub status: String,
    /// a newer version and its APK
    pub found: Option<(String, String, u64)>,
    pub busy: bool,
    /// this one goes in by itself (nobody pressed Update)
    pub auto: bool,
    /// it's in place and waits for a restart
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub installed: bool,
}

/// "v2.0.10" / "2.0.10" -> (2, 0, 10); anything unreadable is (0, 0, 0).
pub(super) fn version_of(s: &str) -> (u32, u32, u32) {
    let mut n = s.trim().trim_start_matches(['v', 'V']).split(['.', '-']).map(|p| p.parse().unwrap_or(0));
    (n.next().unwrap_or(0), n.next().unwrap_or(0), n.next().unwrap_or(0))
}

fn apk_of(release: &Value) -> Option<(String, String, u64)> {
    let version = js::str_or_empty(release.get("tag_name"));
    let package = package();
    let apk = js::list(release.get("assets"))
        .iter()
        .find(|a| {
            let name = js::str_or_empty(a.get("name"));
            name.contains(package.0) && name.ends_with(package.1)
        })
        .cloned()?;
    Some((
        version.trim_start_matches(['v', 'V']).to_string(),
        js::str_or_empty(apk.get("browser_download_url")),
        apk.get("size").and_then(Value::as_u64).unwrap_or(0),
    ))
}

/// A release that can be installed: version, APK url, APK size, beta (pre-release)?
type Release = (String, String, u64, bool);

/// Every published release with an APK (drafts and the original app's untagged builds left out).
/// An error with every cause under it ("error sending request" alone says nothing: the reason, such
/// as no network yet, a name that doesn't resolve or a refused connection, is in its sources).
pub(super) fn why(e: &dyn std::error::Error) -> String {
    let mut out = e.to_string();
    let mut cause = e.source();
    while let Some(c) = cause {
        let text = c.to_string();
        if !out.contains(&text) {
            out.push_str(": ");
            out.push_str(&text);
        }
        cause = c.source();
    }
    // the address is long and always the same: keep the reason
    if let Some(rest) = out.strip_prefix("error sending request for url (").and_then(|r| r.split_once("): ")) {
        out = format!("no connection to GitHub ({})", rest.1);
    }
    out
}

/// The releases' page, and the file there for a version.
const PAGE: &str = "https://github.com/PR-Shredder/Pulse/releases";
fn file_of(v: &str) -> String {
    match package().1 {
        ".exe" => format!("Pulse-Setup-{v}.exe"),
        ".dmg" => format!("Pulse-{v}-mac.dmg"),
        ".AppImage" => format!("Pulse-{v}-x86_64.AppImage"),
        ".pkg.tar.zst" => format!("pulse-{v}-1-x86_64.pkg.tar.zst"),
        ".deb" => format!("pulse_{v}_amd64.deb"),
        _ => format!("pulse-{v}.apk"),
    }
}

/// The newest full release by way of its page, which has no such limit: /latest leads to /tag/v<version>.
async fn latest_page(net: &Net) -> Result<Vec<Release>, String> {
    // (tests: see `releases`)
    let page = std::env::var("PULSE_PAGE").ok().filter(|_| cfg!(debug_assertions)).unwrap_or_else(|| PAGE.into());
    let r = net.client.get(format!("{page}/latest")).header("User-Agent", AGENT).send().await.map_err(|e| why(&e))?;
    let Some(v) = r.url().path().rsplit_once("/tag/v").map(|(_, v)| v.to_string()) else {
        return Err("GitHub wants a break from update checks. Try again in an hour".into());
    };
    let url = format!("{page}/download/v{v}/{}", file_of(&v));
    // a release may still be waiting for this system's file
    let there = net.client.head(&url).header("User-Agent", AGENT).send().await.map_err(|e| why(&e))?;
    let size = there.headers().get("content-length").and_then(|l| l.to_str().ok()?.parse().ok()).unwrap_or(0);
    Ok(if there.status().is_success() { vec![(v, url, size, false)] } else { Vec::new() })
}

async fn releases(net: &Net) -> Result<Vec<Release>, String> {
    // tests on a computer bring their own list; released builds don't look
    let list = std::env::var("PULSE_RELEASES").ok().filter(|_| cfg!(debug_assertions)).unwrap_or_else(|| ALL_RELEASES.into());
    // three tries a few seconds apart: right after the app opens (or the phone wakes) the network
    // is often not ready yet
    let mut tries = 0;
    let r = loop {
        tries += 1;
        match net
            .client
            .get(&list)
            .header("User-Agent", AGENT)
            .header("Accept", "application/vnd.github+json")
            .send()
            .await
        {
            Ok(r) => break r,
            Err(e) if tries < 3 => {
                journal(&format!("update check, try {tries}: {}", why(&e)));
                tokio::time::sleep(Duration::from_secs(3 * tries)).await;
            }
            Err(e) => return Err(why(&e)),
        }
    };
    match r.status().as_u16() {
        200 => {}
        // GitHub answers only so many checks an hour from one network
        403 | 429 => return latest_page(net).await,
        404 => return Err("no releases can be seen (the repository may be private)".into()),
        s => return Err(format!("GitHub answered {s}")),
    }
    let v: Value = r.json().await.map_err(|e| e.to_string())?;
    Ok(js::list(Some(&v))
        .iter()
        .filter(|r| !r.get("draft").is_some_and(js::truthy))
        .filter_map(|r| apk_of(r).map(|(ver, url, size)| (ver, url, size, r.get("prerelease").is_some_and(js::truthy))))
        .filter(|(ver, ..)| version_of(ver) > (0, 0, 0))
        .collect())
}

/// The newest full release and the newest beta.
fn newest(list: &[Release]) -> (Option<Release>, Option<Release>) {
    let pick = |beta: bool| list.iter().filter(|r| r.3 == beta).max_by_key(|r| version_of(&r.0)).cloned();
    (pick(false), pick(true))
}

impl App {
    /// Looks for a newer version. `manual`: the person pressed "Check now" (otherwise at most once
    /// a day, and quietly unless there is one).
    pub(super) fn check_updates(&mut self, manual: bool) {
        let last = self.store.number("pulse_update_last", 0.0);
        // with automatic updates at every start, so a new version is there the next time
        if !manual && now_ms() - last < DAY_MS && !self.auto_update() {
            return;
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if self.update.installed {
            return;
        }
        if self.update.busy {
            return;
        }
        self.update.busy = true;
        self.update.status = "Checking…".into();
        self.show_settings_groups();
        let net = self.net.clone();
        let beta_on = self.store.get("pulse_update_beta") == Some("1");
        self.rt.spawn(async move {
            let r = releases(&net).await;
            later(move |a| {
                a.update.busy = false;
                a.store.set("pulse_update_last", js::num_to_string(now_ms().round()));
                let mine = version_of(APP_VERSION);
                match r {
                    Ok(list) => {
                        let (stable, beta) = newest(&list);
                        let stable = stable.filter(|s| version_of(&s.0) > mine);
                        // a beta counts when it is newer than both this version and the newest full one
                        let beta = beta.filter(|b| {
                            version_of(&b.0) > mine && stable.as_ref().is_none_or(|s| version_of(&b.0) > version_of(&s.0))
                        });
                        a.update.found = stable.as_ref().map(|s| (s.0.clone(), s.1.clone(), s.2));
                        a.update.status = match &stable {
                            Some(s) => format!("Pulse {} is available", s.0),
                            None => format!("You have the latest version ({APP_VERSION})"),
                        };
                        match (beta, manual, beta_on) {
                            // "Check now": ask, with a warning, before a beta
                            (Some(b), true, _) => {
                                a.ask(
                                    "Beta version available",
                                    &format!(
                                        "Pulse {} (beta) is available. Betas bring bug fixes sooner but are tested less, so something may not work right. Do you want to install it?",
                                        b.0
                                    ),
                                    "Install beta",
                                    "Decline",
                                    Ask::InstallBeta(b.0.clone(), b.1.clone(), b.2),
                                );
                            }
                            // the daily check, "Get beta versions" on: offer it on the row
                            (Some(b), false, true) => {
                                a.update.found = Some((format!("{} (beta)", b.0), b.1.clone(), b.2));
                                a.update.status = format!("Pulse {} (beta) is available", b.0);
                                a.toast(&format!("Pulse {} (beta) is available: Settings → About → Update", b.0));
                            }
                            _ => {
                                if let Some(s) = &stable {
                                    journal(&format!("update: {} available", s.0));
                                    a.toast(&format!("Pulse {} is available: Settings → About → Update", s.0));
                                } else if manual {
                                    a.toast("Pulse is up to date");
                                }
                            }
                        }
                        match &a.update.found {
                            Some((v, ..)) => a.store.set("pulse_update_found", v.split(' ').next().unwrap_or(v).to_string()),
                            None => a.store.remove("pulse_update_found"),
                        }
                    }
                    Err(e) => {
                        journal(&format!("update check: {e}"));
                        if manual {
                            a.update.status = format!("Couldn't check: {e}");
                            a.toast(&format!("Couldn't check for updates: {e}"));
                        } else {
                            // the quiet daily check: nothing on the row, and it tries again soon
                            a.update.status.clear();
                            a.store.remove("pulse_update_last");
                        }
                    }
                }
                a.persist();
                a.show_settings_groups();
                let new = a.update.found.as_ref().map(|f| f.0.clone());
                if !manual && a.auto_update() && new.is_some_and(|v| a.store.get("pulse_update_skip") != Some(v.as_str())) {
                    a.update.auto = true;
                    a.start_update();
                }
            });
        });
    }

    /// Settings > About > Update automatically: on a computer, on unless switched off. Android asks
    /// for every install anyway.
    pub(super) fn auto_update(&self) -> bool {
        cfg!(not(target_os = "android")) && self.store.get("pulse_update_auto") != Some("0")
    }

    /// Closes Pulse and opens the version just installed.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn reopen(&mut self) {
        #[cfg(target_os = "linux")]
        let (open, bin) = match installed() {
            Installed::AppImage(p) => ("exec", p.as_path()),
            _ => ("exec", Path::new(BIN)),
        };
        #[cfg(target_os = "macos")]
        let (open, bin) = match installed() {
            Installed::App(p) => ("open", p.as_path()),
            Installed::Other => return,
        };
        // after this one has ended: only one Pulse runs at a time
        let r = std::process::Command::new("sh").args(["-c", &format!("sleep 1; {open} \"$0\"")]).arg(bin).spawn();
        if let Err(e) = r {
            self.toast(&format!("Open Pulse again yourself: {e}"));
        }
        let _ = slint::invoke_from_event_loop(close_now);
    }

    /// Installs the download and opens the new version, or leaves that for later while music plays.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn install_here(&mut self, version: String, file: PathBuf) {
        self.update.busy = true;
        self.update.status = format!("Installing Pulse {version}…");
        self.show_settings_groups();
        std::thread::spawn(move || {
            let r = install(&file);
            later(move |a| {
                a.update.busy = false;
                let auto = std::mem::take(&mut a.update.auto);
                match r {
                    Ok(()) => {
                        journal(&format!("update: {version} installed"));
                        a.update.installed = true;
                        if !a.p_is_playing() {
                            a.reopen();
                            return;
                        }
                        a.update.status = format!("Pulse {version} is installed. It opens the next time Pulse starts");
                        a.toast(&a.update.status.clone());
                    }
                    Err(e) if e.is_empty() => {
                        journal(&format!("update: {version} declined"));
                        a.update.status = format!("Pulse {version} is available");
                        // not the same question at every start
                        if auto {
                            a.store.set("pulse_update_skip", version);
                            a.persist();
                        }
                    }
                    Err(e) => {
                        journal(&format!("update install: {e}"));
                        a.update.status = format!("Couldn't install Pulse {version}: {e}");
                        a.toast(&a.update.status.clone());
                    }
                }
                a.show_settings_groups();
            });
        });
    }

    /// Shows a question with two answers; the answer comes back to `answered`.
    pub(super) fn ask(&mut self, title: &str, text: &str, yes: &str, no: &str, what: Ask) {
        self.ui.set_ask_title(title.into());
        self.ui.set_ask_text(text.into());
        self.ui.set_ask_yes(yes.into());
        self.ui.set_ask_no(no.into());
        self.asking = Some(what);
        self.ui.set_ask_input_shown(false);
        self.ui.set_ask_shown(true);
    }

    pub(super) fn answered(&mut self, yes: bool) {
        self.ui.set_ask_shown(false);
        match self.asking.take() {
            Some(Ask::InstallBeta(v, url, size)) if yes => {
                journal(&format!("update: installing beta {v}"));
                self.update.found = Some((format!("{v} (beta)"), url, size));
                self.start_update();
            }
            Some(Ask::InstallBeta(v, ..)) => {
                journal(&format!("update: beta {v} declined"));
                if self.update.found.is_none() {
                    self.update.status = format!("You have Pulse {APP_VERSION}. A beta ({v}) is available; you declined it");
                }
                self.show_settings_groups();
            }
            Some(Ask::RenamePlaylist(id)) if yes => {
                let name = self.ui.get_ask_input();
                self.rename_playlist(&id, &name);
            }
            Some(Ask::DescribePlaylist(id)) if yes => {
                let text = self.ui.get_ask_input();
                self.describe_playlist(&id, &text);
            }
            Some(Ask::DeletePlaylist(id)) if yes => self.delete_playlist(&id),
            Some(Ask::RenamePlaylist(_) | Ask::DescribePlaylist(_) | Ask::DeletePlaylist(_)) | None => {}
        }
    }

    /// Downloads the new version's APK into files/updates and opens the installer.
    pub(super) fn start_update(&mut self) {
        let Some((version, url, size)) = self.update.found.clone() else {
            self.check_updates(true);
            return;
        };
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if self.update.installed {
            self.reopen();
            return;
        }
        // a copy no package manager knows (built by hand): its page opens instead
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if matches!(installed(), Installed::Other)
            && let Some((page, _)) = url.split_once("/download/")
        {
            self.update.status = match std::process::Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" }).arg(page).spawn() {
                Ok(_) => format!("Pulse {version}: download it from the page that opened"),
                Err(_) => format!("Pulse {version} is at {page}"),
            };
            self.show_settings_groups();
            return;
        }
        if self.update.busy {
            return;
        }
        self.update.busy = true;
        self.update.status = format!("Downloading Pulse {version}…");
        self.show_settings_groups();
        let dir = self.platform.data_dir.join("updates");
        let net = self.net.clone();
        self.rt.spawn(async move {
            let file_version = version.split(' ').next().unwrap_or(&version).to_string();
            let path = dir.join(format!("pulse-{file_version}{}", package().1));
            let r: Result<(), String> = async {
                // only this one: older downloads go
                let _ = std::fs::remove_dir_all(&dir);
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                let mut resp = net
                    .client
                    .get(&url)
                    .header("User-Agent", AGENT)
                    .send()
                    .await
                    .map_err(|e| why(&e))?;
                if !resp.status().is_success() {
                    return Err(format!("download failed: {}", resp.status().as_u16()));
                }
                use std::io::Write;
                let mut f = std::fs::File::create(&path).map_err(|e| e.to_string())?;
                let (mut got, mut shown) = (0u64, 0u64);
                while let Some(chunk) = resp.chunk().await.map_err(|e| why(&e))? {
                    f.write_all(&chunk).map_err(|e| e.to_string())?;
                    got += chunk.len() as u64;
                    if size > 0 && got * 10 / size > shown {
                        shown = got * 10 / size;
                        let pct = shown * 10;
                        later(move |a| {
                            a.update.status = format!("Downloading… {pct}%");
                            a.show_settings_groups();
                        });
                    }
                }
                if size > 0 && got != size {
                    return Err(format!("the download was incomplete ({got} of {size} bytes)"));
                }
                Ok(())
            }
            .await;
            later(move |a| {
                a.update.busy = false;
                match r {
                    #[cfg(any(target_os = "linux", target_os = "macos"))]
                    Ok(()) => a.install_here(version, path),
                    // Windows closes Pulse to install: not in the middle of a song
                    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
                    Ok(()) if std::mem::take(&mut a.update.auto) && a.p_is_playing() => {
                        a.update.status = format!("Pulse {version} is available. It installs the next time Pulse starts");
                    }
                    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
                    Ok(()) => {
                        journal(&format!("update: {version} downloaded, opening the installer"));
                        match (a.platform.install_apk)(&path).as_str() {
                            "ok" => a.update.status = format!("Install Pulse {version} in the window that opened"),
                            // a PC: the installer runs on its own and opens Pulse again
                            "quit" => {
                                a.save_queue();
                                let _ = a.store.save();
                                journal(&format!("update: installing {version}, closing"));
                                #[cfg(not(target_os = "android"))]
                                end_process();
                            }
                            "permission" => {
                                a.update.status = "Allow \"Install unknown apps\" for Pulse, then come back and press Update".into();
                                a.toast("Allow Pulse to install apps, then press Update again");
                            }
                            other => {
                                a.update.status = format!("Couldn't open the installer: {other}");
                                a.toast(&a.update.status.clone());
                            }
                        }
                    }
                    Err(e) => {
                        a.update.auto = false;
                        a.update.status = format!("Couldn't download the update: {e}");
                        a.toast(&a.update.status.clone());
                        journal(&format!("update download: {e}"));
                    }
                }
                a.show_settings_groups();
            });
        });
    }

    /// The Updates row in Settings > About.
    pub(super) fn updates_row(&self) -> (String, String) {
        let desc = if self.update.status.is_empty() {
            match self.store.get("pulse_update_found") {
                Some(v) if version_of(v) > version_of(APP_VERSION) => format!("Pulse {v} is available"),
                _ => format!("Version {APP_VERSION}. New versions come from the Pulse releases on GitHub"),
            }
        } else {
            self.update.status.clone()
        };
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if self.update.installed {
            return (desc, "Restart Pulse".into());
        }
        let button = match &self.update.found {
            Some((v, ..)) => format!("Update to {v}"),
            None => "Check now".into(),
        };
        (desc, button)
    }
}

#[cfg(test)]
mod tests {
    use super::version_of;

    #[test]
    fn versions_compare_by_number() {
        assert!(version_of("v2.0.10") > version_of("2.0.9"));
        assert!(version_of("2.1.0") > version_of("2.0.10"));
        assert_eq!(version_of("v2.0.5"), (2, 0, 5));
        assert_eq!(version_of("Release"), (0, 0, 0));
    }
}
