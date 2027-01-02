// SPDX-License-Identifier: GPL-3.0-or-later
//! A post with a player on any WordPress site, through its REST API and an application password.

use anyhow::{Context, Result, ensure};
use serde_json::json;

use crate::https::{Body, Site, login, understand};
use crate::{Arrived, Count, Parcel, Secret, Server, Upload, paragraphs, size};

fn site(server: &Server, secret: &Secret) -> Result<Site> {
    let mut s = Site::new(server)?;
    s.headers.extend(login(server, secret).map(|l| ("Authorization", l)));
    Ok(s)
}

pub fn greet(server: &Server, secret: &Secret) -> Result<()> {
    let me = understand(site(server, secret)?.ask("/wp-json/wp/v2/users/me?context=edit", &[], Body::None)?, "message")?;
    let can = |what: &str| me["capabilities"][what].as_bool().unwrap_or(false);
    ensure!(can("upload_files") && can("edit_posts"), "this user may not upload files or write posts there");
    Ok(())
}

fn media(site: &mut Site, f: &Upload, count: &mut Count) -> Result<(u64, String)> {
    let name = format!("attachment; filename=\"{}\"", f.name);
    let v = understand(site.ask("/wp-json/wp/v2/media", &[("Content-Type", f.mime), ("Content-Disposition", &name)], Body::File(f, "", "", count))?, "message")?;
    Ok((v["id"].as_u64().context("the site didn't tell where the file is")?, v["source_url"].as_str().unwrap_or_default().into()))
}

/// Gives the address of the post.
pub fn send(server: &Server, secret: &Secret, parcel: &Parcel, cover: Option<&Upload>, arrived: &mut Arrived, count: &mut Count) -> Result<String> {
    let mut site = site(server, secret)?;
    if arrived.sound.is_none() { arrived.sound = Some(media(&mut site, &parcel.file, count)?) } else { count.skip(size(&parcel.file.path)?) }
    if let Some(c) = cover {
        if arrived.cover.is_none() { arrived.cover = Some(media(&mut site, c, count)?.0) } else { count.skip(size(&c.path)?) }
    }
    let (id, url) = arrived.sound.clone().unwrap_or_default();
    let url = url.replace('&', "&amp;").replace('"', "&quot;");
    let mut content = format!("<!-- wp:audio {{\"id\":{id}}} -->\n<figure class=\"wp-block-audio\"><audio controls src=\"{url}\"></audio></figure>\n<!-- /wp:audio -->");
    for p in paragraphs(&parcel.post.text) { content += &format!("\n\n<!-- wp:paragraph -->\n{p}\n<!-- /wp:paragraph -->") }
    let mut post = json!({ "title": parcel.post.title, "content": content, "status": if parcel.post.live { "publish" } else { "draft" } });
    if let Some(c) = arrived.cover { post["featured_media"] = c.into() }
    let v = understand(site.ask("/wp-json/wp/v2/posts", &[], Body::Json(&post))?, "message").context("the file is there, but the post isn't")?;
    let id = v["id"].as_u64().context("the site didn't tell where the post is")?;
    Ok(match v["link"].as_str().filter(|_| parcel.post.live) {
        Some(l) => l.into(),
        None => format!("{}/wp-admin/post.php?post={id}&action=edit", server.address.trim_end_matches('/')),
    })
}
