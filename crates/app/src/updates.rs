// SPDX-License-Identifier: GPL-3.0-or-later
//! Asks mcaster1.com for the newest version. It sends nothing about the user or
//! this computer, and never downloads or installs anything by itself. From Mcaster1DSPEncoder2.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::thread;
use std::time::Duration;

use serde::Deserialize;

pub const PAGE: &str = "https://mcaster1.com/mcaster1dawcast/";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const SITE: &str = "https://mcaster1.com/";
const HOST: &str = "https://mcaster1.com";
const PATH: &str = "/api/updates.php?app=mcaster1dawcast";

#[derive(Deserialize)]
struct Answer {
    latest: Latest,
}

#[derive(Deserialize)]
struct Latest {
    version: String,
    #[serde(default)]
    date: String,
    #[serde(default)]
    release_notes: String,
    #[serde(default)]
    platforms: BTreeMap<String, Platform>,
}

#[derive(Default, Deserialize)]
struct Platform {
    #[serde(default)]
    arch: Vec<String>,
    #[serde(default)]
    status: String,
    #[serde(default)]
    files: Vec<File>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct File {
    #[serde(rename = "type")]
    pub kind: String,
    pub url: String,
    #[serde(default)]
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub date: String,
    pub notes: String,
    /// For this computer.
    pub files: Vec<File>,
    /// Compared with this program.
    pub order: Ordering,
}

/// 2.0.0-alpha.2 comes before 2.0.0-alpha.10, and that before 2.0.0.
fn compare(a: &str, b: &str) -> Option<Ordering> {
    #[derive(PartialEq, Eq, PartialOrd, Ord)]
    enum Part<'a> {
        Number(u32),
        Word(&'a str),
    }
    let parse = |text| {
        let (numbers, rest): (&str, &str) = str::split_once(text, '-').unwrap_or((text, ""));
        let numbers: Result<Vec<u32>, _> = numbers.split('.').map(str::parse).collect();
        let numbers = numbers.ok().filter(|n| n.len() == 3)?;
        let part = |p| str::parse(p).map_or(Part::Word(p), Part::Number);
        let parts: Vec<_> = rest.split('.').map(part).collect();
        Some((numbers, rest.is_empty(), parts))
    };
    Some(parse(a)?.cmp(&parse(b)?))
}

/// Text from the network, without anything that could break the window.
fn tidy(text: &str, most: usize) -> String {
    let plain = text.chars().filter(|c| !c.is_control() || *c == '\n');
    plain.take(most).collect()
}

fn read(status: u16, body: &str, system: &str, arch: &str) -> Result<Release, String> {
    if status != 200 {
        return Err(format!("mcaster1.com answered with error {status}."));
    }
    let mistake = || "The answer of mcaster1.com could not be read.".to_owned();
    let answer: Answer = serde_json::from_str(body).map_err(|_| mistake())?;
    let mut latest = answer.latest;
    let order = compare(&latest.version, VERSION).ok_or_else(mistake)?;
    let platform = latest.platforms.remove(system).unwrap_or_default();
    let names: &[&str] = match arch {
        "aarch64" => &["arm64", "universal"],
        "x86_64" => &["x64", "amd64", "universal"],
        _ => &[],
    };
    let fits = platform.arch.iter().any(|a| names.contains(&a.as_str()));
    let mut files = platform.files;
    files.retain(|f| fits && platform.status == "available" && f.url.starts_with(SITE));
    files.truncate(4);
    for file in &mut files {
        file.kind = tidy(&file.kind, 10);
    }
    Ok(Release {
        version: tidy(&latest.version, 30),
        date: tidy(&latest.date, 20),
        notes: tidy(&latest.release_notes, 1500),
        files,
        order,
    })
}

fn ask(host: &str) -> Found {
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(20))).http_status_as_error(false).user_agent("Mcaster1DAWCast").build().into();
    let reach = |e: ureq::Error| format!("mcaster1.com can't be reached: {e}.");
    let mut answer = agent.get(format!("{host}{PATH}")).call().map_err(reach)?;
    let body = answer.body_mut().with_config().limit(1 << 20).read_to_string().map_err(reach)?;
    read(answer.status().as_u16(), &body, std::env::consts::OS, std::env::consts::ARCH)
}

type Found = Result<Release, String>;

#[derive(Default)]
pub struct Updates {
    asking: Option<Receiver<Found>>,
    pub found: Option<Found>,
}

impl Updates {
    pub fn ask(&mut self) {
        self.ask_at(HOST.into());
    }

    fn ask_at(&mut self, host: String) {
        let (sender, receiver) = channel();
        // Fails only if the program has ended meanwhile.
        thread::spawn(move || drop(sender.send(ask(&host))));
        self.asking = Some(receiver);
        self.found = None;
    }

    pub fn is_asking(&self) -> bool {
        self.asking.is_some()
    }

    /// Call often. True once, when the answer is there.
    pub fn arrived(&mut self) -> bool {
        let Some(asking) = &self.asking else {
            return false;
        };
        let found = match asking.try_recv() {
            Ok(found) => found,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err("The check failed.".into()),
        };
        self.asking = None;
        self.found = Some(found);
        true
    }

    /// A newer version than this one.
    pub fn news(&self) -> Option<&Release> {
        let release = self.found.as_ref()?.as_ref().ok()?;
        release.order.is_gt().then_some(release)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::Instant;

    use super::*;

    const GOOD: &str = "https://mcaster1.com/mcaster1dawcast/downloads/x.dmg";

    fn answer(version: &str, url: &str) -> String {
        format!(
            r#"{{"api": 1, "latest": {{"version": "{version}", "build": 7, "date": "2027-01-02",
            "release_notes": "New.", "platforms": {{
                "macos": {{"arch": ["arm64"], "status": "available",
                    "files": [{{"type": "dmg", "name": "x", "url": "{url}", "size": 30740122}}]}},
                "linux": {{"arch": ["amd64"], "status": "planned", "files": []}}}}}}}}"#
        )
    }

    #[test]
    fn orders_versions() {
        for (a, b) in [
            ("2.0.0-alpha.2", "2.0.0-alpha.10"),
            ("2.0.0-alpha.10", "2.0.0-beta.1"),
            ("2.0.0-beta.1", "2.0.0"),
            ("2.0.9", "2.0.10"),
        ] {
            assert_eq!(compare(a, b), Some(Ordering::Less), "{a} {b}");
            assert_eq!(compare(b, a), Some(Ordering::Greater), "{a} {b}");
        }
        assert_eq!(compare(VERSION, VERSION), Some(Ordering::Equal));
        assert_eq!(compare("2.0", VERSION), None);
    }

    #[test]
    fn trusts_only_its_own_site() {
        let found = read(200, &answer("9.0.0", GOOD), "macos", "aarch64").unwrap();
        assert_eq!(found.files[0].url, GOOD);
        for (url, system, arch) in [
            ("https://mcaster1.com.evil.example/x", "macos", "aarch64"),
            ("http://mcaster1.com/x.dmg", "macos", "aarch64"),
            (GOOD, "macos", "x86_64"),
            (GOOD, "linux", "x86_64"),
        ] {
            let found = read(200, &answer("9.0.0", url), system, arch).unwrap();
            assert_eq!(found.files, [], "{url} {system} {arch}");
        }
        for (status, body) in [(404, "{}"), (200, "<html>"), (200, &answer("new", GOOD))] {
            assert!(read(status, body, "macos", "aarch64").is_err(), "{body}");
        }
    }

    #[test]
    fn asks_a_server() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let asked = thread::spawn(move || {
            let (mut stream, _) = server.accept().unwrap();
            let mut request = [0; 2000];
            let n = stream.read(&mut request).unwrap();
            let body = answer("9.0.0", GOOD);
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
            String::from_utf8_lossy(&request[..n]).into_owned()
        });
        let mut updates = Updates::default();
        updates.ask_at(format!("http://127.0.0.1:{port}"));
        let start = Instant::now();
        while !updates.arrived() {
            assert!(start.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(updates.news().unwrap().version, "9.0.0");
        assert!(
            asked
                .join()
                .unwrap()
                .starts_with(&format!("GET {PATH} HTTP/1.1\r\n"))
        );
    }

    #[test]
    #[ignore = "asks mcaster1.com"]
    fn asks_the_real_server() {
        println!("{:?}", ask(HOST).unwrap());
    }
}
