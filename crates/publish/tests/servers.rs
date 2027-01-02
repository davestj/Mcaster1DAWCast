// SPDX-License-Identifier: GPL-3.0-or-later
//! Uploads to real servers on this computer: OpenSSH's, and an HTTPS server with a certificate made
//! for the test. They only listen on 127.0.0.1.
#![cfg(unix)]
#![allow(clippy::unwrap_used)]

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dawcast_publish::{Arrived, Failure, Method, Parcel, Post, Progress, Secret, Server, Trust, Upload, check_public, send as send_one};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};

fn upload(server: &Server, secret: &Secret, trust: &Trust, files: &[Upload], progress: Progress) -> Result<(), Failure> {
    for file in files {
        let link = send_one(server, secret, trust, &Parcel { file: file.clone(), post: &Post::default(), code: "" }, &mut Arrived::default(), progress)?;
        assert_eq!(link, server.public(&file.name));
    }
    Ok(())
}

fn greet(server: &Server, secret: &Secret, trust: &Trust) -> Result<(), Failure> {
    dawcast_publish::greet(server, secret, trust, "").map(|_| ())
}

fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().canonicalize().unwrap().join(format!("dawcast-publish-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(folder.join("www it's")).unwrap();
    folder
}

fn run(program: &str, args: &[&str], at: &Path) {
    let done = Command::new(program).args(args).current_dir(at).output().unwrap();
    assert!(done.status.success(), "{program}: {}", String::from_utf8_lossy(&done.stderr));
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

struct Sshd(Child);

impl Drop for Sshd {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn sshd(at: &Path, host_key: &str, port: u16) -> Sshd {
    let config = format!(
        "ListenAddress 127.0.0.1\nPort {port}\nHostKey {0}/{host_key}\nPidFile none\nAuthorizedKeysFile {0}/user.pub\n\
         StrictModes no\nUsePAM no\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nSubsystem sftp internal-sftp\n",
        at.display()
    );
    fs::write(at.join("sshd_config"), config).unwrap();
    let file = at.join("sshd_config");
    let child = Command::new("/usr/sbin/sshd").args(["-D", "-e", "-f"]).arg(file).stderr(Stdio::null()).spawn().unwrap();
    let running = Sshd(child);
    for _ in 0..100 {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return running;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("the test server did not start");
}

/// Passes everything on to `to`, and cuts the first connection after so many bytes. Counts the bytes of each.
struct Cable {
    port: u16,
    sent: Arc<Mutex<Vec<usize>>>,
}

impl Cable {
    fn new(to: u16, first: usize) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let (port, sent) = (listener.local_addr().unwrap().port(), Arc::new(Mutex::new(Vec::new())));
        let counts = sent.clone();
        std::thread::spawn(move || {
            for (i, near) in listener.incoming().enumerate() {
                let (mut near, mut far) = (near.unwrap(), TcpStream::connect(("127.0.0.1", to)).unwrap());
                let (mut back, mut answers) = (near.try_clone().unwrap(), far.try_clone().unwrap());
                std::thread::spawn(move || std::io::copy(&mut answers, &mut back));
                counts.lock().unwrap().push(0);
                let counts = counts.clone();
                std::thread::spawn(move || {
                    let mut buffer = [0; 16 * 1024];
                    while let Ok(n @ 1..) = near.read(&mut buffer) {
                        let mut counts = counts.lock().unwrap();
                        counts[i] += n;
                        if (i == 0 && counts[i] > first) || far.write_all(&buffer[..n]).is_err() {
                            break;
                        }
                    }
                    let _ = near.shutdown(Shutdown::Both);
                    let _ = far.shutdown(Shutdown::Both);
                });
            }
        });
        Self { port, sent }
    }

    fn sent(&self) -> Vec<usize> {
        self.sent.lock().unwrap().clone()
    }
}

fn big(at: &Path, name: &str, seed: u32) -> Vec<Upload> {
    let film: Vec<u8> = (0..8_000_000u32).map(|i| (i.wrapping_mul(2_654_435_761).wrapping_add(seed) >> 13) as u8).collect();
    fs::write(at.join(name), film).unwrap();
    vec![Upload { path: at.join(name), name: "film.mp4".into(), mime: "video/mp4" }]
}

#[test]
fn a_broken_connection_is_continued() {
    let at = folder("cut");
    for key in ["host", "user"] {
        run("ssh-keygen", &["-q", "-t", "ed25519", "-N", "", "-f", key], &at);
    }
    let port = free_port();
    let _server = sshd(&at, "host", port);
    let www = at.join("www it's");
    let mut trust = Trust { known_hosts: at.join("known_hosts"), accepted: None };
    let mut target = Server {
        method: Method::Sftp,
        address: "127.0.0.1".into(),
        user: std::env::var("USER").unwrap(),
        folder: www.to_str().unwrap().into(),
        key: Some(at.join("user")),
        public_url: "https://example.com/show".into(),
        ..Server::default()
    };
    let none = Secret::default();
    let mut through = |target: &mut Server, cable: &Cable| {
        target.port = cable.port;
        trust.accepted = None;
        if let Err(Failure::UnknownHost { fingerprint }) = greet(target, &none, &trust) {
            trust.accepted = Some(fingerprint);
        }
        trust.clone()
    };
    let hidden = || fs::read_dir(&www).unwrap().filter(|f| f.as_ref().unwrap().file_name() != "film.mp4").count();

    // By itself. The greeting was the first connection, so each cable is cut in a later one.
    for (method, most) in [(Method::Sftp, 4_500_000), (Method::Scp, 9_000_000)] {
        target.method = method;
        let film = big(&at, "a.mp4", 1);
        let cable = Cable::new(port, usize::MAX);
        let trust = through(&mut target, &cable);
        let cable = Cable::new(port, 5_000_000);
        // The same key at another port is a server not seen before.
        let print = trust.accepted.clone();
        target.port = cable.port;
        let (mut lost, mut last) = (false, 0.0);
        upload(&target, &none, &Trust { accepted: print, ..trust }, &film, &mut |p, l| {
            (lost, last) = (lost | l, p);
            true
        })
        .unwrap();
        assert_eq!(fs::read(www.join("film.mp4")).unwrap(), fs::read(&film[0].path).unwrap());
        println!("{method:?}: bytes in each connection {:?}", cable.sent());
        assert!(lost && last == 1.0 && cable.sent().len() == 2 && cable.sent()[1] < most);
        assert_eq!(hidden(), 0);
        fs::remove_file(www.join("film.mp4")).unwrap();
    }

    // Given up while the connection is away, and published again later: the rest is enough.
    target.method = Method::Sftp;
    let film = big(&at, "a.mp4", 2);
    let stop = |target: &mut Server, film: &[Upload], print: &Option<String>| {
        let cable = Cable::new(port, 5_000_000);
        target.port = cable.port;
        let trust = Trust { known_hosts: at.join("known_hosts"), accepted: print.clone() };
        assert!(upload(target, &none, &trust, film, &mut |_, lost| !lost).is_err());
    };
    let print = through(&mut target, &Cable::new(port, usize::MAX)).accepted;
    stop(&mut target, &film, &print);
    assert_eq!((hidden(), www.join("film.mp4").exists()), (1, false));
    let cable = Cable::new(port, usize::MAX);
    target.port = cable.port;
    let trust = Trust { known_hosts: at.join("known_hosts"), accepted: print.clone() };
    upload(&target, &none, &trust, &film, &mut |_, _| true).unwrap();
    println!("later: bytes {:?}", cable.sent());
    assert!(cable.sent()[0] < 4_500_000);
    assert_eq!(fs::read(www.join("film.mp4")).unwrap(), fs::read(&film[0].path).unwrap());

    // Another file under that name never continues the old one, whose beginning goes away.
    stop(&mut target, &film, &print);
    let other = big(&at, "b.mp4", 3);
    upload(&target, &none, &trust, &other, &mut |_, _| true).unwrap();
    assert_eq!(fs::read(www.join("film.mp4")).unwrap(), fs::read(&other[0].path).unwrap());
    assert_eq!(hidden(), 0);
    fs::remove_dir_all(&at).unwrap();
}

fn files(at: &Path) -> Vec<Upload> {
    let episode: Vec<u8> = (0..700_001u32).map(|i| (i * 31 % 251) as u8).collect();
    fs::write(at.join("e.mp3"), episode).unwrap();
    fs::write(at.join("f.xml"), "<rss/>").unwrap();
    vec![
        Upload { path: at.join("e.mp3"), name: "001-pilot.mp3".into(), mime: "audio/mpeg" },
        Upload { path: at.join("f.xml"), name: "feed.xml".into(), mime: "application/rss+xml" },
    ]
}

#[test]
fn sftp_and_scp() {
    let at = folder("ssh");
    for key in ["host", "other", "user"] {
        run("ssh-keygen", &["-q", "-t", "ed25519", "-N", "", "-f", key], &at);
    }
    let port = free_port();
    let server = sshd(&at, "host", port);
    let www = at.join("www it's");
    let mut target = Server {
        method: Method::Sftp,
        address: "127.0.0.1".into(),
        port,
        user: std::env::var("USER").unwrap(),
        folder: www.to_str().unwrap().into(),
        key: Some(at.join("user")),
        public_url: "https://example.com/show".into(),
        ..Server::default()
    };
    let files = files(&at);
    let mut trust = Trust { known_hosts: at.join("known_hosts"), accepted: None };
    let send = |target: &Server, trust: &Trust| upload(target, &Secret::default(), trust, &files, &mut |_, _| true);

    // An unknown server gets nothing until its key was accepted.
    assert!(matches!(greet(&target, &Secret::default(), &trust), Err(Failure::UnknownHost { .. })));
    let Err(Failure::UnknownHost { fingerprint }) = send(&target, &trust) else { panic!("the server was not asked about") };
    assert_eq!(fs::read_dir(&www).unwrap().count(), 0);
    trust.accepted = Some("SHA256:something-else".into());
    assert!(matches!(send(&target, &trust), Err(Failure::UnknownHost { .. })));
    trust.accepted = Some(fingerprint);
    send(&target, &trust).unwrap();
    trust.accepted = None;
    greet(&target, &Secret::default(), &trust).unwrap();
    let nowhere = Server { folder: "/no/such/folder".into(), ..target.clone() };
    assert!(greet(&nowhere, &Secret::default(), &trust).is_err());

    // Twice, as files get replaced. By now the server is known.
    for method in [Method::Sftp, Method::Scp, Method::Scp] {
        target.method = method;
        let mut most = 0.0;
        upload(&target, &Secret::default(), &trust, &files, &mut |p, _| {
            most = p;
            true
        })
        .unwrap();
        assert_eq!(most, 1.0);
        for f in &files {
            assert_eq!(fs::read(www.join(&f.name)).unwrap(), fs::read(&f.path).unwrap(), "{method:?} {}", f.name);
        }
        assert_eq!(fs::read_dir(&www).unwrap().count(), 2, "{method:?} left something behind");
        fs::remove_dir_all(&www).unwrap();
        fs::create_dir(&www).unwrap();
    }

    // Canceling leaves nothing half done under the real name.
    target.method = Method::Sftp;
    assert!(upload(&target, &Secret::default(), &trust, &files, &mut |p, _| p < 0.5).is_err());
    assert_eq!(fs::read_dir(&www).unwrap().count(), 0);

    for method in [Method::Sftp, Method::Scp] {
        let missing = Server { method, folder: "/no/such/folder".into(), ..target.clone() };
        let Err(Failure::Other(e)) = send(&missing, &trust) else { panic!("a missing folder went unnoticed") };
        println!("missing folder, {method:?}: {e:#}");
    }

    // Another server at the same address is refused, even when its key was accepted.
    drop(server);
    let _server = sshd(&at, "other", port);
    let Err(Failure::Other(e)) = send(&target, &trust) else { panic!("a changed key went unnoticed") };
    assert!(e.to_string().contains("not the server it was before"), "{e:#}");
    fs::remove_dir_all(at).unwrap();
}

/// One request: method, path, head and body.
struct Asked {
    method: String,
    path: String,
    head: Vec<String>,
    body: Vec<u8>,
}

impl Asked {
    fn field(&self, name: &str) -> Option<&str> {
        self.head.iter().find_map(|l| l.split_once(": ").filter(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v))
    }

    fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).unwrap_or_default()
    }
}

/// Serves what `answer` gives: a code, lines for the head, and a text.
fn serve(at: &Path, answer: impl Fn(&Asked) -> (u16, String, String) + Send + Sync + 'static) -> u16 {
    let chain = vec![CertificateDer::from_pem_file(at.join("leaf.pem")).unwrap()];
    let key = PrivateKeyDer::from_pem_file(at.join("leaf.key")).unwrap();
    #[allow(deprecated)]
    let ring = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(ring).with_safe_default_protocol_versions().unwrap();
    let config = Arc::new(config.with_no_client_auth().with_single_cert(chain, key).unwrap());
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let answer = Arc::new(answer);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let tls = rustls::ServerConnection::new(config.clone()).unwrap();
            let mut stream = BufReader::new(rustls::StreamOwned::new(tls, stream.unwrap()));
            let answer = answer.clone();
            std::thread::spawn(move || {
                loop {
                    let mut head = Vec::new();
                    loop {
                        let mut line = String::new();
                        if stream.read_line(&mut line).unwrap_or(0) < 3 { break }
                        head.push(line.trim().to_owned());
                    }
                    let Some(first) = head.first() else { break };
                    let mut words = first.split(' ').map(str::to_owned);
                    let mut asked = Asked { method: words.next().unwrap(), path: words.next().unwrap(), head, body: Vec::new() };
                    asked.body = vec![0; asked.field("content-length").map_or(0, |l| l.parse().unwrap())];
                    if stream.read_exact(&mut asked.body).is_err() { break }
                    let (code, more, text) = answer(&asked);
                    let length = if more.contains("Content-Length") { String::new() } else { format!("Content-Length: {}\r\n", text.len()) };
                    write!(stream.get_mut(), "HTTP/1.1 {code} X\r\n{more}{length}\r\n{text}").unwrap();
                    stream.get_mut().flush().unwrap();
                }
            });
        }
    });
    port
}

/// Takes PUT with the right login, and gives the files back.
fn https_server(at: &Path) -> u16 {
    let www = at.join("www it's");
    serve(at, move |a| {
        let file = www.join(a.path.rsplit('/').next().unwrap());
        // dave:secret. Everyone may listen, but only we ask with a login.
        let (code, length) = match a.method.as_str() {
            "PUT" | "HEAD" if a.field("authorization").is_some_and(|a| !["Basic ZGF2ZTpzZWNyZXQ=", "Bearer tok"].contains(&a)) => (401, 0),
            "PUT" if a.path.starts_with("/moved/") => (302, 0),
            "PUT" => {
                fs::write(file, &a.body).unwrap();
                (201, 0)
            }
            _ => fs::metadata(file).map_or((404, 0), |m| (200, m.len())),
        };
        (code, format!("Location: https://example.com/\r\nContent-Length: {length}\r\n"), String::new())
    })
}

fn certificates(at: &Path) {
    let ec = ["-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1", "-nodes"];
    let mut ca = vec!["req", "-x509", "-days", "2", "-subj", "/CN=Test CA", "-keyout", "ca.key", "-out", "ca.pem"];
    ca.extend(ec);
    run("openssl", &ca, at);
    let mut leaf = vec!["req", "-subj", "/CN=localhost", "-keyout", "leaf.key", "-out", "leaf.csr"];
    leaf.extend(ec);
    run("openssl", &leaf, at);
    fs::write(at.join("ext"), "subjectAltName=DNS:localhost\nbasicConstraints=CA:FALSE\n").unwrap();
    let sign = "x509 -req -in leaf.csr -CA ca.pem -CAkey ca.key -CAcreateserial -days 2 -extfile ext -out leaf.pem";
    run("openssl", &sign.split(' ').collect::<Vec<_>>(), at);
}

#[test]
fn https_put() {
    let at = folder("https");
    certificates(&at);
    let port = https_server(&at);
    let target = Server {
        method: Method::Https,
        address: format!("https://localhost:{port}/show/"),
        user: "dave".into(),
        public_url: format!("https://localhost:{port}/show"),
        authority: Some(at.join("ca.pem")),
        ..Server::default()
    };
    let files = files(&at);
    let send = |target: &Server, secret: &str| {
        let result = upload(target, &Secret(secret.into()), &Trust::default(), &files, &mut |_, _| true);
        result.map_err(|e| match e {
            Failure::Other(e) => format!("{e:#}"),
            other => format!("{other:?}"),
        })
    };
    let hello = |target: &Server, secret: &str| greet(target, &Secret(secret.into()), &Trust::default()).is_ok();
    // Before the first file is there, too.
    assert!(hello(&target, "secret"));
    assert!(!hello(&target, "wrong"));
    send(&target, "secret").unwrap();
    for f in &files {
        assert_eq!(fs::read(at.join("www it's").join(&f.name)).unwrap(), fs::read(&f.path).unwrap());
    }
    let ca = target.authority.as_deref();
    check_public(&target.public("001-pilot.mp3"), 700_001, ca).unwrap();
    assert!(check_public(&target.public("001-pilot.mp3"), 5, ca).is_err());
    assert!(check_public(&target.public("nothing.mp3"), 5, ca).is_err());

    // A broken connection: PUT begins that file anew.
    let film = big(&at, "a.mp4", 1);
    let cable = Cable::new(port, 5_000_000);
    let address = format!("https://localhost:{}/show", cable.port);
    upload(&Server { address, ..target.clone() }, &Secret("secret".into()), &Trust::default(), &film, &mut |_, _| true).unwrap();
    println!("HTTPS: bytes in each connection {:?}", cable.sent());
    assert_eq!(fs::read(at.join("www it's/film.mp4")).unwrap(), fs::read(&film[0].path).unwrap());

    send(&Server { user: String::new(), ..target.clone() }, "tok").unwrap();
    assert!(send(&target, "wrong").unwrap_err().contains("refused"));
    let moved = Server { address: format!("https://localhost:{port}/moved"), ..target.clone() };
    assert!(send(&moved, "secret").unwrap_err().contains("another address"));
    // Without our authority the certificate means nothing.
    let error = send(&Server { authority: None, ..target.clone() }, "secret").unwrap_err();
    println!("unknown certificate: {error}");
    assert!(send(&Server { address: format!("http://localhost:{port}/show"), ..target }, "secret").is_err());
    fs::remove_dir_all(at).unwrap();
}

#[test]
fn secrets_are_not_printed() {
    assert!(!format!("{:?}", Secret("hunter2".into())).contains("hunter2"));
}

type Log = Arc<Mutex<Vec<Asked>>>;

fn episode(at: &Path) -> (PathBuf, PathBuf) {
    let (sound, cover) = (at.join("My Show - Folge 1.mp3"), at.join("Cover.PNG"));
    fs::write(&sound, (0..400_000u32).map(|i| (i * 7 % 253) as u8).collect::<Vec<_>>()).unwrap();
    fs::write(&cover, b"picture").unwrap();
    (sound, cover)
}

fn words(f: Failure) -> String {
    match f {
        Failure::Other(e) => format!("{e:#}"),
        other => format!("{other:?}"),
    }
}

#[test]
fn a_draft_on_wordpress() {
    let at = folder("wordpress");
    certificates(&at);
    let (log, fail): (Log, _) = (Arc::default(), Arc::new(Mutex::new(true)));
    let (seen, failing) = (log.clone(), fail.clone());
    let port = serve(&at, move |a| {
        let json = |code: u16, v: serde_json::Value| (code, "Content-Type: application/json\r\n".into(), v.to_string());
        let answer = if a.field("authorization") != Some("Basic ZGF2ZTpzZWNyZXQ=") {
            json(401, serde_json::json!({ "code": "x", "message": "Sorry, you are not allowed to do that." }))
        } else if a.path.starts_with("/wp-json/wp/v2/users/me") {
            json(200, serde_json::json!({ "capabilities": { "upload_files": true, "edit_posts": true } }))
        } else if a.path == "/wp-json/wp/v2/media" {
            let sound = a.field("content-type") == Some("audio/mpeg");
            json(201, serde_json::json!({ "id": if sound { 11 } else { 12 }, "source_url": "https://example.com/a.mp3" }))
        } else if std::mem::take(&mut *failing.lock().unwrap()) {
            json(500, serde_json::json!({ "message": "No room" }))
        } else {
            json(201, serde_json::json!({ "id": 77, "link": "https://example.com/hello/" }))
        };
        seen.lock().unwrap().push(Asked { method: a.method.clone(), path: a.path.clone(), head: a.head.clone(), body: a.body.clone() });
        answer
    });
    let base = format!("https://localhost:{port}");
    let server = Server { method: Method::WordPress, address: format!("{base}/"), user: "dave".into(), authority: Some(at.join("ca.pem")), ..Server::default() };
    let secret = Secret("secret".into());
    greet(&server, &secret, &Trust::default()).unwrap();
    assert!(words(greet(&server, &Secret("no".into()), &Trust::default()).unwrap_err()).contains("not allowed"));
    log.lock().unwrap().clear();

    let (sound, cover) = episode(&at);
    let mut post = Post { title: "Folge <1>".into(), text: "Hello & welcome\n\nBye\nfor now".into(), cover: Some(cover), live: false };
    let mut arrived = Arrived::default();
    let go = |post: &Post, arrived: &mut Arrived| send_one(&server, &secret, &Trust::default(), &Parcel { file: Upload::new(&sound), post, code: "" }, arrived, &mut |_, _| true);
    // The post fails, the files are there. They aren't sent a second time.
    assert!(words(go(&post, &mut arrived).unwrap_err()).contains("No room"));
    let link = go(&post, &mut arrived).unwrap();
    assert_eq!(link, format!("{base}/wp-admin/post.php?post=77&action=edit"));
    {
        let log = log.lock().unwrap();
        assert_eq!(log.iter().map(|a| a.path.rsplit('/').next().unwrap()).collect::<Vec<_>>(), ["media", "media", "posts", "posts"]);
        assert_eq!(log[0].body, fs::read(&sound).unwrap());
        assert_eq!(log[0].field("content-disposition"), Some("attachment; filename=\"My-Show-Folge-1.mp3\""));
        let p = log[3].json();
        assert_eq!((p["status"].as_str(), p["featured_media"].as_u64(), p["title"].as_str()), (Some("draft"), Some(12), Some("Folge <1>")));
        let c = p["content"].as_str().unwrap();
        assert!(c.contains("<!-- wp:audio {\"id\":11} -->") && c.contains("<p>Hello &amp; welcome</p>") && c.contains("<p>Bye<br>for now</p>"), "{c}");
    }
    post.live = true;
    assert_eq!(go(&post, &mut Arrived::default()).unwrap(), "https://example.com/hello/");
    assert_eq!(log.lock().unwrap().last().unwrap().json()["status"], "publish");
    fs::remove_dir_all(&at).unwrap();
}

/// Answers as the blog's own files do: every writing request needs its cookie, and the same token in the head.
#[test]
fn an_episode_on_our_blog() {
    let at = folder("blog");
    certificates(&at);
    let log: Log = Arc::default();
    let seen = log.clone();
    let port = serve(&at, move |a| {
        let cookies = a.field("cookie").unwrap_or_default();
        let json = |code: u16, v: serde_json::Value| (code, String::new(), v.to_string());
        let no = |code, why: &str| json(code, serde_json::json!({ "ok": false, "error": why }));
        seen.lock().unwrap().push(Asked { method: a.method.clone(), path: a.path.clone(), head: a.head.clone(), body: a.body.clone() });
        if a.path == "/login.php" { return (200, "Set-Cookie: BLOG_CSRF=ab12; path=/; secure; samesite=Lax\r\n".into(), "<html>".into()) }
        if !cookies.contains("BLOG_CSRF=ab12") || a.field("x-csrf-token") != Some("ab12") { return no(403, "bad csrf token") }
        let v = a.json();
        if a.path == "/api/auth/v1/" {
            return match (v["action"].as_str(), v["password"].as_str(), v["code"].as_str()) {
                (Some("logout"), ..) => json(200, serde_json::json!({ "ok": true })),
                (_, Some("secret"), Some("")) => json(200, serde_json::json!({ "ok": true, "mfa_required": true })),
                (_, Some("secret"), Some("123456")) => (200, "Set-Cookie: DAVESTJ_BLOGADM=s3; path=/\r\n".into(), "{\"ok\":true}".into()),
                (_, Some("secret"), _) => no(401, "invalid MFA code"),
                _ => no(401, "invalid credentials"),
            };
        }
        if !cookies.contains("DAVESTJ_BLOGADM=s3") { return no(401, "not signed in") }
        match a.path.as_str() {
            "/api/blogs/v1/" => json(200, serde_json::json!({ "ok": true, "blogs": [{ "id": 1, "title": "Dave" }, { "id": "4", "title": "Music" }] })),
            "/api/media/v1/?action=upload" => json(200, serde_json::json!({ "ok": true, "id": 31, "url": "https://blog.example.com/uploads/audio/x.mp3" })),
            _ => json(200, serde_json::json!({ "ok": true, "id": 9, "slug": "folge-1" })),
        }
    });
    let base = format!("https://localhost:{port}");
    let server = Server { method: Method::Blog, address: base.clone(), user: "dave".into(), authority: Some(at.join("ca.pem")), ..Server::default() };
    let secret = Secret("secret".into());
    let hello = |secret: &Secret, code: &str| dawcast_publish::greet(&server, secret, &Trust::default(), code);
    assert!(matches!(hello(&secret, ""), Err(Failure::NeedsCode)));
    assert!(words(hello(&secret, "999999").unwrap_err()).contains("invalid MFA code"));
    assert!(words(hello(&Secret("x".into()), "").unwrap_err()).contains("invalid credentials"));
    assert_eq!(hello(&secret, " 123456 ").unwrap(), [(1, "Dave".into()), (4, "Music".into())]);
    log.lock().unwrap().clear();

    let (sound, _) = episode(&at);
    let mut post = Post { title: "Folge 1".into(), text: "Hi".into(), ..Post::default() };
    let go = |server: &Server, post: &Post| send_one(server, &secret, &Trust::default(), &Parcel { file: Upload::new(&sound), post, code: "123456" }, &mut Arrived::default(), &mut |_, _| true).unwrap();
    assert_eq!(go(&server, &post), format!("{base}/post-edit.php?id=9"));
    {
        let log = log.lock().unwrap();
        let up = log.iter().find(|a| a.path.contains("upload")).unwrap();
        let (kind, body) = (up.field("content-type").unwrap(), &up.body);
        let line = kind.split_once("boundary=").unwrap().1;
        let begin = body.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        let end = body.len() - format!("\r\n--{line}--\r\n").len();
        assert!(body.starts_with(format!("--{line}\r\n").as_bytes()) && body[begin..end] == fs::read(&sound).unwrap()[..]);
        let p = log.iter().find(|a| a.path == "/api/posts/v1/").unwrap().json();
        assert_eq!((p["status"].as_str(), p["type"].as_str(), p["enclosure_media_id"].as_u64()), (Some("draft"), Some("podcast"), Some(31)));
        assert_eq!(log.last().unwrap().json()["action"], "logout");
    }
    post.live = true;
    assert_eq!(go(&server, &post), "https://blog.example.com/folge-1");
    // Another one of several blogs.
    let other = Server { blog: 4, ..server.clone() };
    assert_eq!(go(&other, &post), format!("{base}/post-edit.php?id=9"));
    assert!(log.lock().unwrap().iter().any(|a| a.path == "/api/posts/v1/" && a.field("cookie").unwrap().contains("bloga_current=4")));
    fs::remove_dir_all(&at).unwrap();
}
