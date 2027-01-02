// SPDX-License-Identifier: GPL-3.0-or-later
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail, ensure};
use base64::Engine;
use ureq::tls::{Certificate, RootCerts, TlsConfig};
use ureq::{Agent, SendBody};

use serde_json::Value;

use crate::{Count, Secret, Server, Upload};

/// Deprecated only because it can't agree on keys in the post-quantum way yet. The replacement contains more C.
#[allow(deprecated)]
fn ring() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

fn agent(authority: Option<&Path>, redirects: u32) -> Result<Agent> {
    let roots = match authority {
        None => RootCerts::PlatformVerifier,
        Some(path) => {
            let pem = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
            RootCerts::new_with_certs(&[Certificate::from_pem(&pem).context("the certificate can't be read")?])
        }
    };
    let tls = TlsConfig::builder().root_certs(roots).unversioned_rustls_crypto_provider(ring()).build();
    let config = Agent::config_builder()
        .tls_config(tls)
        .max_redirects(redirects)
        .max_redirects_will_error(false)
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(60)));
    Ok(config.build().new_agent())
}

/// A site that talks JSON, with its cookies.
pub struct Site {
    agent: Agent,
    base: String,
    pub headers: Vec<(&'static str, String)>,
    pub cookies: Vec<(String, String)>,
}

pub enum Body<'a, 'b> {
    None,
    Json(&'a Value),
    /// What is before and behind the file.
    File(&'a Upload, &'a str, &'a str, &'a mut Count<'b>),
}

impl Site {
    pub fn new(server: &Server) -> Result<Self> {
        // No redirects: the password must not travel to another server.
        Ok(Self { agent: agent(server.authority.as_deref(), 0)?, base: server.address.trim_end_matches('/').into(), headers: Vec::new(), cookies: Vec::new() })
    }

    pub fn cookie(&self, name: &str) -> Option<&str> {
        self.cookies.iter().find(|c| c.0 == name).map(|c| c.1.as_str())
    }

    /// Code and text of the answer.
    pub fn ask(&mut self, path: &str, more: &[(&str, &str)], body: Body) -> Result<(u16, String)> {
        let method = if matches!(body, Body::None) { "GET" } else { "POST" };
        let mut r = ureq::http::Request::builder().method(method).uri(format!("{}{path}", self.base)).header("Accept", "application/json, text/html");
        for (k, v) in &self.headers { r = r.header(*k, v) }
        for (k, v) in more { r = r.header(*k, *v) }
        if !self.cookies.is_empty() {
            r = r.header("Cookie", self.cookies.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; "));
        }
        let what = || format!("asking {}", self.base);
        let mut answer = match body {
            Body::None => self.agent.run(r.body(())?),
            Body::Json(v) => self.agent.run(r.header("Content-Type", "application/json").body(v.to_string())?),
            Body::File(f, head, foot, count) => {
                let all = crate::size(&f.path)? + (head.len() + foot.len()) as u64;
                let mut read = head.as_bytes().chain(Counted { file: File::open(&f.path)?, count }).chain(foot.as_bytes());
                self.agent.run(r.header("Content-Length", all.to_string()).body(SendBody::from_reader(&mut read))?)
            }
        }
        .with_context(what)?;
        for c in answer.headers().get_all("set-cookie") {
            let Some((k, v)) = c.to_str().ok().and_then(|c| c.split(';').next()?.split_once('=')) else { continue };
            self.cookies.retain(|c| c.0 != k.trim());
            self.cookies.push((k.trim().into(), v.trim().into()));
        }
        let code = answer.status().as_u16();
        ensure!(!(300..400).contains(&code), "{} points to another address. Enter that one instead", self.base);
        Ok((code, answer.body_mut().with_config().limit(1 << 20).read_to_string().context("reading the answer")?))
    }
}

/// What the answer says, or why it is a refusal. `words` is the field with the reason.
pub fn understand((code, text): (u16, String), words: &str) -> Result<Value> {
    let v: Option<Value> = serde_json::from_str(&text).ok();
    if (200..300).contains(&code) && let Some(v) = v { return Ok(v) }
    let why = v.as_ref().and_then(|v| v[words].as_str()).map(|w| w.chars().filter(|c| !c.is_control()).take(300).collect::<String>());
    match (code, why) {
        (413, None) => bail!("the file is larger than the site allows. Its owner can raise the limit"),
        (502..=504, None) => bail!("the site can't be reached at the moment (code {code})"),
        (200..300, _) => bail!("there is another kind of site at this address"),
        (_, Some(w)) => bail!("the site says: {w} (code {code})"),
        _ => bail!("the site answers with code {code}"),
    }
}

struct Counted<'a, 'b> {
    file: File,
    count: &'a mut Count<'b>,
}

impl Read for Counted<'_, '_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let n = self.file.read(buffer)?;
        self.count.add(n).map_err(std::io::Error::other)?;
        Ok(n)
    }
}

pub fn login(server: &Server, secret: &Secret) -> Option<String> {
    match (server.user.as_str(), secret.0.as_str()) {
        ("", "") => None,
        ("", token) => Some(format!("Bearer {token}")),
        (user, password) => {
            let both = base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}"));
            Some(format!("Basic {both}"))
        }
    }
}

const REFUSED: &str = "the server refused the user name, password or token";

/// Asks for a file with our login. Only a refusal counts: the file may not be there yet, and some servers don't tell.
pub fn greet(server: &Server, secret: &Secret, name: &str) -> Result<()> {
    let url = format!("{}/{name}", server.address.trim_end_matches('/'));
    let mut request = agent(server.authority.as_deref(), 0)?.head(&url);
    if let Some(login) = login(server, secret) {
        request = request.header("Authorization", login);
    }
    let status = request.call().with_context(|| format!("asking {}", server.address))?.status().as_u16();
    ensure!(status != 401, REFUSED);
    Ok(())
}

pub fn upload(server: &Server, secret: &Secret, files: &[Upload], done: &mut usize, count: &mut Count) -> Result<()> {
    // No redirects: the password must not travel to another server.
    let agent = agent(server.authority.as_deref(), 0)?;
    let login = login(server, secret);
    for file in files.iter().skip(*done) {
        let url = format!("{}/{}", server.address.trim_end_matches('/'), file.name);
        let bytes = crate::size(&file.path)?;
        let mut body = Counted { file: File::open(&file.path)?, count };
        let mut request = agent.put(&url).header("Content-Type", file.mime).header("Content-Length", bytes.to_string());
        if let Some(login) = &login {
            request = request.header("Authorization", login);
        }
        let response = request.send(SendBody::from_reader(&mut body)).with_context(|| format!("sending {}", file.name))?;
        match response.status().as_u16() {
            200 | 201 | 204 => *done += 1,
            401 | 403 => bail!(REFUSED),
            413 => bail!("{} is larger than the server allows. Its owner can raise the limit", file.name),
            405 | 501 => bail!("the server doesn't accept uploads by PUT at this address"),
            code @ 300..=399 => bail!("the server points to another address (code {code}). Enter that one instead"),
            code @ 502..=504 => {
                let busy = format!("the server can't take {} at the moment (code {code})", file.name);
                return Err(std::io::Error::other(busy).into());
            }
            code => bail!("the server didn't take {} (code {code})", file.name),
        }
    }
    Ok(())
}

/// Whether listeners get the whole file at its public address.
pub fn check_public(url: &str, bytes: u64, authority: Option<&Path>) -> Result<()> {
    let response = agent(authority, 5)?.head(url).call().with_context(|| format!("asking for {url}"))?;
    let status = response.status().as_u16();
    ensure!(status == 200, "{url} answers with code {status}");
    let length = response.headers().get("content-length").and_then(|l| l.to_str().ok()?.parse::<u64>().ok());
    match length {
        Some(n) if n != bytes => Err(anyhow!("{url} has {n} bytes instead of {bytes}")),
        _ => Ok(()),
    }
}
