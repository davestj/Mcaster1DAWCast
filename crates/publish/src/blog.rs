// SPDX-License-Identifier: GPL-3.0-or-later
//! An episode on our own blog, through the same interface as its administration.

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

use crate::https::{Body, Site, understand};
use crate::{Arrived, Count, Failure, Parcel, Secret, Server, Upload, paragraphs, size};

fn ask(site: &mut Site, path: &str, body: &Value) -> Result<Value> {
    let v = understand(site.ask(path, &[], Body::Json(body))?, "error")?;
    ensure!(v["ok"] == true, "the blog says no: {}", v["error"].as_str().unwrap_or("it gives no reason"));
    Ok(v)
}

fn enter(server: &Server, secret: &Secret, code: &str) -> Result<Site, Failure> {
    let mut site = Site::new(server)?;
    let (answer, _) = site.ask("/login.php", &[], Body::None)?;
    let token = site.cookie("BLOG_CSRF").map(str::to_owned).with_context(|| format!("there is no Mcaster1 blog at this address (code {answer})"))?;
    site.headers.push(("X-CSRF-Token", token));
    let v = ask(&mut site, "/api/auth/v1/", &json!({ "action": "login", "username": server.user, "password": secret.0, "code": code.trim() }))?;
    if v["mfa_required"] == true { return Err(Failure::NeedsCode) }
    if server.blog > 0 { site.cookies.push(("bloga_current".into(), server.blog.to_string())) }
    Ok(site)
}

fn leave(mut site: Site) {
    let _ = ask(&mut site, "/api/auth/v1/", &json!({ "action": "logout" }));
}

pub fn greet(server: &Server, secret: &Secret, code: &str) -> Result<Vec<(u64, String)>, Failure> {
    let mut site = enter(server, secret, code)?;
    let all = ask(&mut site, "/api/blogs/v1/", &json!({ "action": "list" }));
    leave(site);
    let all = all?;
    Ok(all["blogs"].as_array().into_iter().flatten().filter_map(|b| Some((b["id"].as_u64().or_else(|| b["id"].as_str()?.parse().ok())?, b["title"].as_str()?.to_owned()))).collect())
}

fn media(site: &mut Site, f: &Upload, count: &mut Count) -> Result<(u64, String)> {
    const LINE: &str = "----Mcaster1DAWCast7c1e5f0a9b";
    let head = format!("--{LINE}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{}\"\r\nContent-Type: {}\r\n\r\n", f.name, f.mime);
    let kind = format!("multipart/form-data; boundary={LINE}");
    let v = understand(site.ask("/api/media/v1/?action=upload", &[("Content-Type", &kind)], Body::File(f, &head, &format!("\r\n--{LINE}--\r\n"), count))?, "error")?;
    let id = v["id"].as_u64().or_else(|| v["id"].as_str()?.parse().ok());
    Ok((id.context("the blog didn't tell where the file is")?, v["url"].as_str().unwrap_or_default().into()))
}

/// Gives the address of the post.
pub fn send(server: &Server, secret: &Secret, parcel: &Parcel, cover: Option<&Upload>, arrived: &mut Arrived, count: &mut Count) -> Result<String, Failure> {
    let mut site = enter(server, secret, parcel.code)?;
    let done = post(&mut site, server, parcel, cover, arrived, count);
    leave(site);
    Ok(done?)
}

fn post(site: &mut Site, server: &Server, parcel: &Parcel, cover: Option<&Upload>, arrived: &mut Arrived, count: &mut Count) -> Result<String> {
    if arrived.sound.is_none() { arrived.sound = Some(media(site, &parcel.file, count)?) } else { count.skip(size(&parcel.file.path)?) }
    if let Some(c) = cover {
        if arrived.cover.is_none() { arrived.cover = Some(media(site, c, count)?.0) } else { count.skip(size(&c.path)?) }
    }
    let (sound, url) = arrived.sound.clone().unwrap_or_default();
    let p = json!({
        "action": "save", "type": "podcast", "title": parcel.post.title, "body_html": paragraphs(&parcel.post.text).concat(),
        "status": if parcel.post.live { "published" } else { "draft" }, "enclosure_media_id": sound, "featured_media_id": arrived.cover.unwrap_or(0),
    });
    let v = ask(site, "/api/posts/v1/", &p).context("the file is there, but the post isn't")?;
    let id = v["id"].as_u64().or_else(|| v["id"].as_str()?.parse().ok()).context("the blog didn't tell where the post is")?;
    // Other blogs have addresses of their own, which it doesn't tell.
    let public = url.split_once("/uploads/").map(|u| u.0).zip(v["slug"].as_str()).filter(|_| parcel.post.live && server.blog == 0);
    Ok(match public {
        Some((home, slug)) => format!("{home}/{slug}"),
        None => format!("{}/post-edit.php?id={id}", server.address.trim_end_matches('/')),
    })
}
