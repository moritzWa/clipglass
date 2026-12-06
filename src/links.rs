//! Small, bounded HTTP metadata fetches. No browser, cookies, scripts, or network on the UI thread.
use rusqlite::{Connection, params};
use scraper::{Html, Selector};
use sha2::{Digest, Sha256};
use std::{
    io::Read,
    net::{IpAddr, ToSocketAddrs},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver, SyncSender},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use url::Url;

#[derive(Clone, Debug, Default)]
pub struct Link {
    pub url: String,
    pub final_url: String,
    pub title: String,
    pub description: String,
    pub excerpt: String,
    pub site: String,
    pub image_path: String,
    pub icon_path: String,
}
#[derive(Clone)]
pub struct Job {
    pub id: String,
    pub url: String,
    embedded: bool,
}

/// Limit automatic requests from prose. Do not send query strings (which can
/// carry tokens), fragments, or arbitrary bare domains found in copied text.
pub fn embedded_urls(text: &str) -> Vec<String> {
    let end = text.floor_char_boundary(text.len().min(16_384));
    let prefix = &text[..end];
    let text = if end == text.len() {
        prefix
    } else {
        // A sliced URL could point to an entirely different page.
        prefix
            .rsplit_once(char::is_whitespace)
            .map_or("", |(head, _)| head)
    };
    let mut urls = Vec::new();
    for token in text.split(|c: char| {
        c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\u{27}' | '`' | '[' | ']' | '(' | ')')
    }) {
        let token = token.trim_end_matches(['.', ',', ';', '!', ':']);
        if !token.starts_with("https://") || token.len() > 4096 {
            continue;
        }
        let Some(mut url) = web_url(token) else {
            continue;
        };
        if url.query().is_some() {
            continue;
        }
        url.set_fragment(None);
        let url = url.to_string();
        if !urls.contains(&url) {
            urls.push(url);
        }
        if urls.len() == 3 {
            break;
        }
    }
    urls
}
pub struct Worker {
    jobs: SyncSender<Job>,
    pub results: Receiver<String>,
}
pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

pub fn web_url(text: &str) -> Option<Url> {
    if text.trim().chars().any(char::is_whitespace) {
        return None;
    }
    let u = Url::parse(text.trim()).ok()?;
    (matches!(u.scheme(), "https" | "http")
        && u.host_str().is_some()
        && u.username().is_empty()
        && u.password().is_none())
    .then_some(u)
}
pub fn host(text: &str) -> String {
    web_url(text)
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_default()
}
fn clean(s: &str, max: usize) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max)
        .collect()
}
fn joined(base: &Url, value: &str) -> Option<String> {
    let u = base.join(value).ok()?;
    web_url(u.as_str()).map(|u| u.to_string())
}

pub fn parse(
    html: &str,
    original: &str,
    final_url: &str,
) -> (Link, Option<String>, Option<String>) {
    let doc = Html::parse_document(html);
    let mut link = Link {
        url: original.into(),
        final_url: final_url.into(),
        site: host(final_url),
        ..Link::default()
    };
    let mut image = None;
    let mut icon = None;
    let base = web_url(final_url).unwrap();
    let mut title_tag = String::new();
    let mut title = String::new();
    let mut description = String::new();
    let mut twitter_image = None;
    for node in doc.select(&Selector::parse("meta").unwrap()) {
        let key = node
            .value()
            .attr("property")
            .or_else(|| node.value().attr("name"))
            .unwrap_or("")
            .to_ascii_lowercase();
        let value = node.value().attr("content").unwrap_or("");
        match key.as_str() {
            "og:title" if link.title.is_empty() => link.title = clean(value, 500),
            "twitter:title" if title.is_empty() => title = clean(value, 500),
            "og:description" if link.description.is_empty() => {
                link.description = clean(value, 2000)
            }
            "description" | "twitter:description" if description.is_empty() => {
                description = clean(value, 2000)
            }
            "og:site_name" => link.site = clean(value, 200),
            "og:image" | "og:image:url" if image.is_none() => image = joined(&base, value),
            "twitter:image" | "twitter:image:src" if twitter_image.is_none() => {
                twitter_image = joined(&base, value)
            }
            _ => (),
        }
    }
    if let Some(t) = doc.select(&Selector::parse("title").unwrap()).next() {
        title_tag = clean(&t.text().collect::<String>(), 500);
    }
    if link.title.is_empty() {
        link.title = if title.is_empty() { title_tag } else { title };
    }
    if link.description.is_empty() {
        link.description = description;
    }
    link.excerpt = page_excerpt(&doc);
    // Maps often returns generic social tags. Its resolved place path is useful,
    // stable metadata even when the HTML needs JavaScript. Never execute that JS.
    if matches!(
        base.host_str(),
        Some("www.google.com" | "maps.google.com" | "google.com")
    ) {
        if let Some(place) = base
            .path()
            .split("/maps/place/")
            .nth(1)
            .and_then(|p| p.split('/').next())
        {
            let name = url::form_urlencoded::parse(format!("q={place}").as_bytes())
                .next()
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            if !name.is_empty() && (link.title.is_empty() || link.title == "Google Maps") {
                link.title = clean(&name, 500);
                link.description = format!("{} on Google Maps", link.title);
            }
        }
    }
    for node in doc.select(&Selector::parse("link[href]").unwrap()) {
        if node
            .value()
            .attr("rel")
            .unwrap_or("")
            .split_whitespace()
            .any(|r| r.eq_ignore_ascii_case("icon"))
        {
            icon = node.value().attr("href").and_then(|v| joined(&base, v));
            break;
        }
    }
    (link, image.or(twitter_image), icon)
}

fn page_excerpt(doc: &Html) -> String {
    let roots = Selector::parse("main, [role=main], article").unwrap();
    let blocks = Selector::parse("h1, h2, h3, h4, h5, h6, p, li").unwrap();
    let ignored = |name| {
        matches!(
            name,
            "nav"
                | "header"
                | "footer"
                | "aside"
                | "form"
                | "script"
                | "style"
                | "noscript"
                | "template"
                | "svg"
        )
    };
    let root = doc
        .select(&roots)
        .next()
        .unwrap_or_else(|| doc.root_element());
    let mut out = String::new();
    let mut remaining = 2_000;
    for block in root.select(&blocks) {
        if block
            .ancestors()
            .filter_map(scraper::ElementRef::wrap)
            .chain(std::iter::once(block))
            .any(|e| {
                ignored(e.value().name())
                    || e.value().attr("hidden").is_some()
                    || e.value().attr("aria-hidden") == Some("true")
            })
        {
            continue;
        }
        // Descendant text under a nested block is emitted by that block only.
        for node in block.descendants().filter(|n| n.value().is_text()) {
            if node
                .ancestors()
                .take_while(|a| a.id() != block.id())
                .filter_map(scraper::ElementRef::wrap)
                .any(|e| {
                    ignored(e.value().name())
                        || e.value().attr("hidden").is_some()
                        || e.value().attr("aria-hidden") == Some("true")
                        || blocks.matches(&e)
                })
            {
                continue;
            }
            for word in node.value().as_text().unwrap().split_whitespace() {
                if !out.is_empty() {
                    out.push(' ');
                    remaining -= 1;
                }
                let mut chars = word.chars();
                for c in chars.by_ref().take(remaining) {
                    out.push(c);
                    remaining -= 1;
                }
                if remaining <= 1 {
                    return out;
                }
            }
        }
    }
    out
}

fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let o = v.octets();
            !(v.is_private()
                || v.is_loopback()
                || v.is_link_local()
                || v.is_broadcast()
                || v.is_documentation()
                || v.is_unspecified()
                || v.is_multicast()
                || o[0] == 0
                || o[0] >= 240
                || (o[0] == 100 && (64..128).contains(&o[1]))
                || (o[0] == 198 && (18..20).contains(&o[1])))
        }
        IpAddr::V6(v) => v
            .to_ipv4_mapped()
            .map(|v| public_ip(IpAddr::V4(v)))
            .unwrap_or_else(|| {
                let s = v.segments();
                !v.is_loopback()
                    && !v.is_unspecified()
                    && (s[0] & 0xe000) == 0x2000
                    && !(s[0] == 0x2001 && s[1] == 0x0db8)
            }),
    }
}
struct Response {
    url: String,
    content_type: String,
    bytes: Vec<u8>,
}
fn fetch(input: &str, limit: usize, allow_local: bool, cache: &Path) -> Option<Response> {
    let mut url = web_url(input)?;
    let started = std::time::Instant::now();
    for _ in 0..6 {
        let remaining = 10.0 - started.elapsed().as_secs_f64();
        if remaining <= 0.0 {
            return None;
        }
        let host = url.host_str()?.to_string();
        let port = url.port_or_known_default()?;
        let addresses: Vec<_> = (host.as_str(), port).to_socket_addrs().ok()?.collect();
        if addresses.is_empty() || (!allow_local && addresses.iter().any(|a| !public_ip(a.ip()))) {
            return None;
        }
        let addr = addresses
            .iter()
            .find(|a| a.is_ipv4())
            .unwrap_or(&addresses[0]);
        let ip = match addr.ip() {
            IpAddr::V4(v) => v.to_string(),
            IpAddr::V6(v) => format!("[{v}]"),
        };
        let headers = cache.join("response.headers");
        let mut child = Command::new("/usr/bin/curl")
            .args([
                "-q",
                "--silent",
                "--globoff",
                "--compressed",
                "--proxy",
                "",
                "--proto",
                "=http,https",
                "--connect-timeout",
                "3",
                "--max-time",
                &format!("{remaining:.2}"),
                "--max-filesize",
                &limit.to_string(),
                "--resolve",
                &format!("{host}:{port}:{ip}"),
                "--user-agent",
                "Mozilla/5.0 (compatible; Clipglass/0.1; link preview)",
                "--dump-header",
            ])
            .arg(&headers)
            .arg("--url")
            .arg(url.as_str())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut bytes = Vec::new();
        let read = child
            .stdout
            .take()?
            .take(limit as u64 + 1)
            .read_to_end(&mut bytes);
        if read.is_err() || bytes.len() > limit {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        let status = child.wait().ok()?;
        if !status.success() {
            return None;
        }
        let raw = std::fs::read_to_string(&headers).ok()?;
        let mut code = 0;
        let mut location = None;
        let mut content_type = String::new();
        for line in raw.lines() {
            if line.starts_with("HTTP/") {
                code = line.split_whitespace().nth(1)?.parse::<u16>().ok()?;
                location = None;
                content_type.clear();
            }
            if let Some((k, v)) = line.split_once(':') {
                if k.eq_ignore_ascii_case("location") {
                    location = Some(v.trim().to_string());
                }
                if k.eq_ignore_ascii_case("content-type") {
                    content_type = v.trim().to_ascii_lowercase();
                }
            }
        }
        if (300..400).contains(&code) {
            url = web_url(&joined(&url, &location?)?)?;
            continue;
        }
        if !(200..300).contains(&code) {
            return None;
        }
        return Some(Response {
            url: url.to_string(),
            content_type,
            bytes,
        });
    }
    None
}
pub(crate) fn digest(s: &str) -> String {
    Sha256::digest(s.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn asset(url: &str, cache: &Path, local: bool, icon: bool) -> String {
    let path = cache.join(format!(
        "{}.{}",
        digest(url),
        if icon { "icon" } else { "image" }
    ));
    if path.is_file() {
        return path.to_string_lossy().into_owned();
    }
    if let Some(r) = fetch(url, if icon { 512_000 } else { 3_000_000 }, local, cache) {
        if r.content_type.starts_with("image/")
            && !r.content_type.contains("svg")
            && !r.bytes.is_empty()
            && std::fs::write(&path, &r.bytes).is_ok()
            && crate::thumbnails::decode(&path).is_some()
        {
            return path.to_string_lossy().into_owned();
        }
    }
    String::new()
}
fn trim_cache(cache: &Path) {
    let mut files: Vec<_> = std::fs::read_dir(cache)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            (m.is_file()
                && e.path()
                    .extension()
                    .is_some_and(|s| s == "image" || s == "icon"))
            .then(|| (m.modified().ok(), m.len(), e.path()))
        })
        .collect();
    let mut size: u64 = files.iter().map(|f| f.1).sum();
    files.sort_by_key(|f| f.0);
    for (_, len, path) in files {
        if size <= 128_000_000 {
            break;
        }
        if std::fs::remove_file(path).is_ok() {
            size = size.saturating_sub(len);
        }
    }
}

impl Worker {
    pub fn new(dir: PathBuf) -> Self {
        let (jobs, incoming) = mpsc::sync_channel::<Job>(16);
        let (outgoing, results) = mpsc::sync_channel(16);
        std::thread::Builder::new()
            .name("clip-links".into())
            .spawn(move || run(dir, incoming, outgoing))
            .expect("link worker");
        Self { jobs, results }
    }
    pub fn prioritize(&self, id: &str, url: &str) {
        let _ = self.jobs.try_send(Job {
            id: id.into(),
            url: url.into(),
            embedded: false,
        });
    }
}
fn run(dir: PathBuf, incoming: Receiver<Job>, outgoing: SyncSender<String>) {
    let cache = dir.join("link-cache");
    if std::fs::create_dir_all(&cache).is_err() {
        return;
    }
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(&cache, std::fs::Permissions::from_mode(0o700));
    let Ok(mut conn) = Connection::open(dir.join("history.db")) else {
        return;
    };
    let _ = conn.busy_timeout(Duration::from_millis(500));
    let local = std::env::var("CLIP_VM_TEST").as_deref() == Ok("1");
    let mut count = 0;
    trim_cache(&cache);
    loop {
        let job = match incoming.try_recv() {
            Ok(job) => Some(job),
            Err(mpsc::TryRecvError::Disconnected) => break,
            Err(mpsc::TryRecvError::Empty) => {
                let embedded = || {
                    conn.query_row("SELECT entry_id,url FROM linked_pages WHERE embedded=1 AND retry_after < ?1 ORDER BY retry_after LIMIT 1", [now()], |r| Ok(Job{id:r.get(0)?,url:r.get(1)?,embedded:true})).ok()
                };
                let standalone = || {
                    conn.query_row("SELECT p.entry_id,p.text FROM parts p JOIN entries e ON e.id=p.entry_id LEFT JOIN link_metadata m ON m.entry_id=p.entry_id WHERE p.kind='link' AND (m.entry_id IS NULL OR m.retry_after < ?1) ORDER BY COALESCE(e.updated_at,e.created_at) DESC,e.id DESC LIMIT 1",[now()],|r|Ok(Job{id:r.get(0)?,url:r.get(1)?,embedded:false})).ok()
                };
                if count % 3 == 2 {
                    embedded().or_else(standalone)
                } else {
                    standalone().or_else(embedded)
                }
            }
        };
        let job = match job {
            Some(job) => job,
            None => match incoming.recv_timeout(Duration::from_secs(5)) {
                Ok(job) => job,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(_) => continue,
            },
        };
        process(&mut conn, &cache, job, local, &outgoing);
        count += 1;
        if count % 16 == 0 {
            trim_cache(&cache);
        }
    }
}

fn process(
    conn: &mut Connection,
    cache: &Path,
    job: Job,
    local: bool,
    output: &SyncSender<String>,
) {
    if job.embedded {
        process_embedded(conn, cache, job, local, output);
        return;
    }
    let fresh: bool = conn
        .query_row(
            "SELECT retry_after > ?2 FROM link_metadata WHERE entry_id=?1",
            params![job.id, now()],
            |r| r.get(0),
        )
        .unwrap_or(false);
    if fresh {
        return;
    }
    let mut link = Link {
        url: job.url.clone(),
        final_url: job.url.clone(),
        site: host(&job.url),
        ..Link::default()
    };
    let mut success = false;
    if let Some(r) =
        fetch(&job.url, 1_500_000, local, cache).filter(|r| r.content_type.contains("html"))
    {
        let (parsed, image, icon) = parse(&String::from_utf8_lossy(&r.bytes), &job.url, &r.url);
        link = parsed;
        success = true;
        if crate::store::save_link(conn, &job.id, &link, now() + 86400).is_ok() {
            let _ = output.send(job.id.clone());
        }
        if let Some(image) = image {
            link.image_path = asset(&image, cache, local, false);
        }
        if let Some(icon) = icon {
            link.icon_path = asset(&icon, cache, local, true);
        }
    }
    if link.icon_path.is_empty() && success && web_url(&job.url).is_some() {
        let domain = host(&link.final_url);
        // The same public Google favicon service used as Cronus's fallback.
        // Only the hostname is sent, never the clipboard URL or its query.
        if !domain.is_empty() && (!local || domain != "127.0.0.1") {
            let mut u = Url::parse("https://www.google.com/s2/favicons").unwrap();
            u.query_pairs_mut()
                .append_pair("domain", &domain)
                .append_pair("sz", "64");
            link.icon_path = asset(u.as_str(), cache, local, true);
        }
    }
    let retry = now() + if success { 30 * 86400 } else { 86400 };
    if crate::store::save_link(conn, &job.id, &link, retry).is_ok() {
        let _ = output.send(job.id);
    }
}

fn process_embedded(
    conn: &mut Connection,
    cache: &Path,
    job: Job,
    local: bool,
    output: &SyncSender<String>,
) {
    // Reuse a recently processed page across clips. Embedded links do not
    // download images or favicons and never change the original clip's type.
    let cached = conn.query_row("SELECT metadata,excerpt,retry_after FROM linked_pages WHERE url=?1 AND embedded=1 AND retry_after>?2 AND metadata<>'' ORDER BY retry_after DESC LIMIT 1", params![job.url,now()], |r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,i64>(2)?))).ok();
    let (link, retry, success) = if let Some((metadata, excerpt, retry)) = cached {
        let mut fields = metadata.splitn(4, '\n');
        let field = |s: Option<&str>| s.unwrap_or_default().to_owned();
        (
            Link {
                url: job.url,
                title: field(fields.next()),
                description: field(fields.next()),
                final_url: field(fields.next()),
                site: field(fields.next()),
                excerpt,
                ..Link::default()
            },
            retry,
            true,
        )
    } else if let Some(r) =
        fetch(&job.url, 1_500_000, local, cache).filter(|r| r.content_type.contains("html"))
    {
        (
            parse(&String::from_utf8_lossy(&r.bytes), &job.url, &r.url).0,
            now() + 30 * 86400,
            true,
        )
    } else {
        (
            Link {
                url: job.url,
                ..Link::default()
            },
            now() + 86400,
            false,
        )
    };
    if crate::store::save_embedded_link(conn, &job.id, &link, retry, success).is_ok() && success {
        let _ = output.try_send(job.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn embedded_links_limit_requests_and_skip_queries() {
        assert_eq!(
            embedded_urls(
                "A [clinic](https://one.example/place#x), https://one.example/place. https://skip.example/?token=abc https://two.example/ https://three.example/ https://four.example/"
            ),
            [
                "https://one.example/place",
                "https://two.example/",
                "https://three.example/"
            ]
        );
    }

    #[test]
    fn page_excerpt_keeps_main_text_and_ignores_boilerplate() {
        let html = format!(
            "<nav><p>Navigation noise</p></nav><main><h1>Care &amp; Research</h1><p>Actual <b>page</b> text<script>secretScript</script>.</p><p hidden>hidden content</p><aside><p>Sidebar noise</p></aside><p>{}</p></main><footer><p>Footer noise</p></footer>",
            "continuation ".repeat(500)
        );
        let (page, _, _) = parse(&html, "https://example.com/", "https://example.com/");
        assert!(page.excerpt.starts_with("Care & Research Actual page text"));
        for unwanted in ["noise", "secretScript", "hidden content"] {
            assert!(!page.excerpt.contains(unwanted));
        }
        assert!((1999..=2000).contains(&page.excerpt.chars().count()));
    }
    #[test]
    fn metadata_parses_entities_attribute_order_and_relative_images() {
        let (m, image, icon) = parse(
            r#"<title>Fallback</title><meta content='Blue &amp; Bottle' property='og:title'><meta name='description' content='Coffee in New York'><meta property='og:image' content='/cafe.jpg'><link href='/icon.png' rel='shortcut icon'>"#,
            "https://short.example/abc",
            "https://cafe.example/place",
        );
        assert_eq!(m.title, "Blue & Bottle");
        assert_eq!(m.description, "Coffee in New York");
        assert_eq!(image.as_deref(), Some("https://cafe.example/cafe.jpg"));
        assert_eq!(icon.as_deref(), Some("https://cafe.example/icon.png"));
    }
    #[test]
    fn maps_short_link_uses_resolved_place_name() {
        let (m, _, _) = parse(
            "<meta property='og:title' content='Google Maps'>",
            "https://maps.app.goo.gl/abc",
            "https://www.google.com/maps/place/Blue+Bottle+Coffee/@40,-73",
        );
        assert_eq!(m.title, "Blue Bottle Coffee");
    }
    #[test]
    fn transport_follows_redirects_and_refuses_private_targets_in_production() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let end = std::time::Instant::now() + Duration::from_secs(10);
            let mut served = 0;
            while served < 2 && std::time::Instant::now() < end {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        stream
                            .set_read_timeout(Some(Duration::from_secs(1)))
                            .unwrap();
                        let mut request = [0u8; 4096];
                        let n = stream.read(&mut request).unwrap();
                        let redirect =
                            String::from_utf8_lossy(&request[..n]).starts_with("GET /short ");
                        let response = if redirect {
                            "HTTP/1.1 302 Found\r\nLocation: /cafe\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                        } else {
                            let body = "<title>Blue Bottle Coffee</title>";
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                body.len(),
                                body
                            )
                        };
                        stream.write_all(response.as_bytes()).unwrap();
                        served += 1;
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(5)),
                }
            }
            served
        });
        let dir = std::env::temp_dir().join(format!(
            "clip-http-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let url = format!("http://{address}/short");
        assert!(fetch(&url, 4096, false, &dir).is_none());
        let response = fetch(&url, 4096, true, &dir).unwrap();
        assert!(response.url.ends_with("/cafe"));
        assert!(
            String::from_utf8(response.bytes)
                .unwrap()
                .contains("Blue Bottle")
        );
        assert_eq!(server.join().unwrap(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn urls_and_private_addresses_are_rejected() {
        for u in [
            "file:///tmp/a",
            "https://u:p@example.com/",
            "https://example.com/ hello",
            "javascript:alert(1)",
        ] {
            assert!(web_url(u).is_none());
        }
        for ip in [
            "127.0.0.1",
            "10.0.0.1",
            "169.254.169.254",
            "192.168.1.2",
            "100.64.0.1",
            "::1",
            "::ffff:127.0.0.1",
            "fc00::1",
        ] {
            assert!(!public_ip(ip.parse().unwrap()));
        }
        assert!(public_ip("8.8.8.8".parse().unwrap()));
    }
}
