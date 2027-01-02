// SPDX-License-Identifier: GPL-3.0-or-later
//! Bringing finished files to a server by SFTP, SCP or HTTPS PUT, and into a post on WordPress or our own blog. There is no
//! unencrypted way. Servers are from Mcaster1PodBooth.
#![forbid(unsafe_code)]

mod blog;
mod https;
mod ssh;
mod wordpress;

pub use https::check_public;

use std::fmt;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

const KEYCHAIN: &str = "Mcaster1DAWCast";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Method {
    #[default]
    Sftp,
    Scp,
    Https,
    WordPress,
    /// The one of davestj.com.
    Blog,
}

impl Method {
    pub const ALL: [Self; 5] = [Self::Sftp, Self::Scp, Self::Https, Self::WordPress, Self::Blog];

    pub fn label(self) -> &'static str {
        match self {
            Self::Sftp => "SFTP",
            Self::Scp => "SCP",
            Self::Https => "HTTPS PUT",
            Self::WordPress => "WordPress",
            Self::Blog => "Mcaster1 blog",
        }
    }

    /// Files go into a post with a title and a text, which can be a draft.
    pub fn posts(self) -> bool {
        matches!(self, Self::WordPress | Self::Blog)
    }

    pub fn ssh(self) -> bool {
        matches!(self, Self::Sftp | Self::Scp)
    }
}

/// Where files go. Holds no password: that is in the system's keychain.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Server {
    /// What the user calls it.
    pub name: String,
    pub method: Method,
    /// A host name; for HTTPS the address of the folder; for posts that of the site, and for our blog that of its administration.
    pub address: String,
    /// 0 is the usual one. Not for HTTPS, where it is part of the address.
    pub port: u16,
    /// Empty with HTTPS: the secret is sent as a token.
    pub user: String,
    /// On the server. Not for HTTPS.
    pub folder: String,
    /// File of a private key, instead of a password.
    pub key: Option<PathBuf>,
    /// Where listeners find that folder; may be empty. Not for posts.
    pub public_url: String,
    /// Certificate of an authority of one's own, as a PEM file.
    pub authority: Option<PathBuf>,
    /// Which of several blogs; 0 is the main one.
    pub blog: u64,
}

impl Server {
    pub fn check(&self) -> Result<()> {
        if self.method.ssh() {
            let fine = |c: char| c.is_ascii_alphanumeric() || ".-:_".contains(c);
            ensure!(!self.address.is_empty() && self.address.chars().all(fine), "enter the name of the server, such as example.com");
        } else {
            ensure!(self.address.starts_with("https://") && self.address.len() > 8, "the address must start with https://");
            ensure!(!self.address.contains(['@', '?', '#']), "enter only the address, without a password or anything behind it");
        }
        ensure!(self.method == Method::Https || !self.user.is_empty(), "enter the user name");
        let public = self.public_url.is_empty() || self.public_url.starts_with("https://") || self.public_url.starts_with("http://");
        ensure!(public, "the public address must start with https://");
        Ok(())
    }

    pub fn public(&self, name: &str) -> String {
        format!("{}/{name}", self.public_url.trim_end_matches('/'))
    }

    fn entry(&self) -> Result<keyring::Entry> {
        let account = format!("{}:{}@{}:{}", self.method.label(), self.user, self.address, self.port);
        keyring::Entry::new(KEYCHAIN, &account).context("opening the keychain")
    }

    pub fn save_secret(&self, secret: &Secret) -> Result<()> {
        self.entry()?.set_password(&secret.0).context("saving the password in the keychain")
    }

    /// What isn't there can't be forgotten, which is fine.
    pub fn forget_secret(&self) {
        if let Ok(e) = self.entry() { let _ = e.delete_credential(); }
    }

    pub fn saved_secret(&self) -> Option<Secret> {
        self.entry().ok()?.get_password().ok().map(Secret)
    }
}

/// A password, a token, or the passphrase of a key. Can't be printed by accident.
#[derive(Clone, Default, PartialEq)]
pub struct Secret(pub String);

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("Secret(hidden)")
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Upload {
    pub path: PathBuf,
    pub name: String,
    pub mime: &'static str,
}

impl Upload {
    /// With a name that every server and address takes.
    pub fn new(path: &Path) -> Self {
        let clean = |s: &str| {
            let mut out = String::new();
            for c in s.chars() {
                if c.is_ascii_alphanumeric() || c == '_' { out.push(c) } else if !out.ends_with('-') && !out.is_empty() { out.push('-') }
            }
            out.trim_end_matches('-').to_owned()
        };
        let part = |p: Option<&std::ffi::OsStr>| clean(&p.unwrap_or_default().to_string_lossy());
        let (stem, ending) = (part(path.file_stem()), part(path.extension()).to_lowercase());
        let stem = if stem.is_empty() { "sound".into() } else { stem };
        let mime = match ending.as_str() {
            "mp3" => "audio/mpeg",
            "m4a" => "audio/mp4",
            "aac" => "audio/aac",
            "ogg" | "oga" | "opus" => "audio/ogg",
            "wav" => "audio/wav",
            "flac" => "audio/flac",
            "aif" | "aiff" => "audio/aiff",
            "jpg" | "jpeg" => "image/jpeg",
            "png" => "image/png",
            "mid" => "audio/midi",
            _ => "application/octet-stream",
        };
        Self { path: path.to_owned(), name: if ending.is_empty() { stem } else { format!("{stem}.{ending}") }, mime }
    }
}

/// What a post says beside its sound.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Post {
    pub title: String,
    /// Plain text. Empty lines part it.
    pub text: String,
    /// A JPEG or PNG file.
    pub cover: Option<PathBuf>,
    /// For everyone at once, instead of a draft.
    pub live: bool,
}

/// What a site already has. Kept between tries, so nothing arrives there twice.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Arrived {
    pub sound: Option<(u64, String)>,
    pub cover: Option<u64>,
}

/// A file on its way.
pub struct Parcel<'a> {
    pub file: Upload,
    pub post: &'a Post,
    /// Of an app that makes codes for logins; empty if none was asked for.
    pub code: &'a str,
}

#[derive(Debug)]
pub enum Failure {
    /// Never seen before. The user has to compare the fingerprint.
    UnknownHost {
        fingerprint: String,
    },
    /// The blog wants a code from the user's app as well.
    NeedsCode,
    Other(anyhow::Error),
}

impl<E: Into<anyhow::Error>> From<E> for Failure {
    fn from(e: E) -> Self {
        Self::Other(e.into())
    }
}

/// How SSH servers are recognized.
#[derive(Debug, Clone, Default)]
pub struct Trust {
    /// Our own list of known servers.
    pub known_hosts: PathBuf,
    /// The fingerprint that the user has just accepted.
    pub accepted: Option<String>,
}

/// Part of everything, from 0 to 1, and whether the connection is lost at the moment. Returning false stops the upload.
pub type Progress<'a> = &'a mut dyn FnMut(f32, bool) -> bool;

/// Seconds before each new try, as long as no try gets further than the one before.
const PAUSES: [u64; 7] = [1, 2, 5, 10, 20, 30, 60];

/// Sends a file, and returns its address only after the server has confirmed it. Empty if there is none.
/// When the connection breaks, it connects again. SFTP goes on where it was; the others send the file anew.
/// Blocks, so not for the UI thread.
pub fn send(server: &Server, secret: &Secret, trust: &Trust, parcel: &Parcel, arrived: &mut Arrived, progress: Progress) -> Result<String, Failure> {
    server.check()?;
    let cover = parcel.post.cover.as_deref().filter(|_| server.method.posts()).map(Upload::new);
    let total = size(&parcel.file.path)? + cover.as_ref().map_or(Ok(0), |c| size(&c.path))?;
    let mut count = Count { total, sent: 0, most: 0, canceled: false, progress };
    let mut tries = 0;
    loop {
        let before = count.most;
        let files = std::slice::from_ref(&parcel.file);
        let result = match server.method {
            Method::Https => https::upload(server, secret, files, &mut 0, &mut count).map_err(Failure::Other).map(|()| String::new()),
            Method::Sftp | Method::Scp => ssh::upload(server, secret, trust, files, &mut 0, &mut count).map(|()| String::new()),
            Method::WordPress => wordpress::send(server, secret, parcel, cover.as_ref(), arrived, &mut count).map_err(Failure::Other),
            Method::Blog => blog::send(server, secret, parcel, cover.as_ref(), arrived, &mut count),
        };
        let error = match result {
            Ok(link) if server.method.posts() => return Ok(link),
            Ok(_) if server.public_url.is_empty() => return Ok(String::new()),
            Ok(_) => return Ok(server.public(&parcel.file.name)),
            // Once all of it was sent, a post may be there already. Then only the user can tell.
            Err(Failure::Other(e)) if (1..total).contains(&count.most) && !count.canceled && lost(&e) => e,
            Err(Failure::Other(e)) if !server.method.posts() && count.most > 0 && !count.canceled && lost(&e) => e,
            Err(e) => return Err(e),
        };
        tries = if count.most > before { 0 } else { tries + 1 };
        let Some(pause) = PAUSES.get(tries) else { return Err(error.into()) };
        count.wait(Duration::from_secs(*pause))?;
        count.sent = 0;
    }
}

/// Whether only the connection is to blame, and not what the server thinks of us or the file.
fn lost(error: &anyhow::Error) -> bool {
    use russh_sftp::client::error::Error as Sftp;
    let sftp = |e: &Sftp| !matches!(e, Sftp::Status(_) | Sftp::Limited(_));
    error.chain().any(|e| {
        if let Some(e) = e.downcast_ref::<std::io::Error>() {
            let inner = e.get_ref().and_then(|e| e.downcast_ref::<Sftp>());
            let here = matches!(e.kind(), ErrorKind::NotFound | ErrorKind::PermissionDenied);
            return inner.map_or(!here, sftp);
        }
        if let Some(e) = e.downcast_ref::<ureq::Error>() {
            return match e {
                ureq::Error::Io(e) => !matches!(e.kind(), ErrorKind::NotFound | ErrorKind::PermissionDenied),
                ureq::Error::Timeout(_) | ureq::Error::HostNotFound | ureq::Error::ConnectionFailed => true,
                _ => false,
            };
        }
        if let Some(e) = e.downcast_ref::<russh::Error>() {
            use russh::Error as E;
            return matches!(
                e,
                E::IO(_)
                    | E::Disconnect
                    | E::HUP
                    | E::SendError
                    | E::RecvError
                    | E::ConnectionTimeout
                    | E::KeepaliveTimeout
                    | E::InactivityTimeout
            );
        }
        e.downcast_ref::<Sftp>().is_some_and(sftp)
    })
}

/// Finds out whether the server lets us in, without sending anything. Our blog tells which blogs it has.
pub fn greet(server: &Server, secret: &Secret, trust: &Trust, code: &str) -> Result<Vec<(u64, String)>, Failure> {
    server.check()?;
    match server.method {
        Method::Https => https::greet(server, secret, "index.html").map_err(Failure::Other)?,
        Method::Sftp | Method::Scp => ssh::greet(server, secret, trust)?,
        Method::WordPress => wordpress::greet(server, secret)?,
        Method::Blog => return blog::greet(server, secret, code),
    }
    Ok(Vec::new())
}

/// Plain text as paragraphs of a page.
fn paragraphs(text: &str) -> Vec<String> {
    let safe = |t: &str| t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    text.replace('\r', "").split("\n\n").map(str::trim).filter(|p| !p.is_empty()).map(|p| format!("<p>{}</p>", safe(p).replace('\n', "<br>"))).collect()
}

fn size(path: &Path) -> Result<u64> {
    Ok(std::fs::metadata(path).with_context(|| format!("reading {}", path.display()))?.len())
}

struct Count<'a> {
    total: u64,
    sent: u64,
    /// The furthest of all tries.
    most: u64,
    canceled: bool,
    progress: Progress<'a>,
}

impl Count<'_> {
    fn add(&mut self, bytes: usize) -> Result<()> {
        self.skip(bytes as u64);
        self.tell(false)
    }

    /// What the server already has.
    fn skip(&mut self, bytes: u64) {
        self.sent += bytes;
        self.most = self.most.max(self.sent);
    }

    fn tell(&mut self, lost: bool) -> Result<()> {
        // A file that grew meanwhile, or is sent anew, must not count as more than everything.
        self.canceled |= !(self.progress)((self.sent as f32 / self.total.max(1) as f32).min(1.0), lost);
        ensure!(!self.canceled, "canceled");
        Ok(())
    }

    fn wait(&mut self, pause: Duration) -> Result<()> {
        let end = Instant::now() + pause;
        while Instant::now() < end {
            self.tell(true)?;
            std::thread::sleep(Duration::from_millis(100));
        }
        Ok(())
    }
}
