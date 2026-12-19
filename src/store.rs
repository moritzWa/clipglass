use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, params};
use sha2::{Digest, Sha256};

#[derive(Clone)]
pub struct Hit {
    pub id: String,
    pub title: String,
    pub created_at: String,
    pub source: String,
    pub source_path: String,
    pub kind: String,
    pub excerpt: Option<String>,
}

pub struct Preview {
    pub entry_ids: Vec<String>,
    pub text: String,
    pub image_path: Option<PathBuf>,
    pub file_path: Option<PathBuf>,
    pub source: String,
    pub source_url: String,
    pub source_title: String,
    pub created_at: String,
    pub kind: String,
    pub bytes: Option<u64>,
}

pub struct Store {
    conn: Connection,
    files: PathBuf,
}

const IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "tiff", "tif", "heic", "heif", "webp", "bmp", "ico", "avif",
];

pub fn data_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join("Library/Application Support/Clip")
}

impl Store {
    pub fn thumbnail_path(&self, id: &str) -> Option<PathBuf> {
        let mut statement = self.conn.prepare(
            "SELECT kind, file_path FROM parts WHERE entry_id=?1 AND kind IN ('image', 'file', 'file_snapshot') AND file_path IS NOT NULL AND file_path<>'' ORDER BY CASE kind WHEN 'image' THEN 0 WHEN 'file' THEN 1 ELSE 2 END, rowid",
        ).ok()?;
        let parts = statement
            .query_map([id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .ok()?;
        parts.filter_map(Result::ok).find_map(|(kind, path)| {
            if kind == "image" {
                return Some(recovered_asset_path(&path)).filter(|p| p.is_file());
            }
            let path = recovered_file_path(Path::new(&path));
            let extension = path.extension()?.to_str()?.to_ascii_lowercase();
            IMAGE_EXTENSIONS
                .contains(&extension.as_str())
                .then_some(path).filter(|p| p.is_file())
        })
    }

    pub fn link(&self, id: &str) -> Option<crate::links::Link> {
        self.conn.prepare_cached("SELECT p.text,COALESCE(m.final_url,p.text),COALESCE(m.title,''),COALESCE(m.description,''),COALESCE(m.site,''),COALESCE(m.image_path,''),COALESCE(m.icon_path,'') FROM parts p LEFT JOIN link_metadata m ON m.entry_id=p.entry_id WHERE p.entry_id=?1 AND p.kind='link' LIMIT 1").ok()?.query_row([id], |r| Ok(crate::links::Link{url:r.get(0)?, final_url:r.get(1)?,title:r.get(2)?,description:r.get(3)?,site:r.get(4)?,image_path:r.get(5)?,icon_path:r.get(6)?,excerpt:String::new()})).ok()
    }

    pub fn list_title(&self, hit: &Hit) -> String {
        // Old clips may have stored only their first line as a title. Read a
        // bounded prefix for visible text rows, without rewriting the payload.
        if hit.kind == "text" {
            let text = self.conn.prepare_cached(
                "SELECT substr(text,1,4096) FROM parts WHERE entry_id=?1 AND kind='text' AND text<>'' ORDER BY rowid LIMIT 1",
            ).ok().and_then(|mut stmt| stmt.query_row([&hit.id], |r| r.get::<_, String>(0)).ok());
            if let Some(text) = text {
                let title = display_title(&text);
                if !title.is_empty() {
                    return title;
                }
            }
        }
        let title = display_title(&hit.title);
        if !title.is_empty() {
            return title;
        }
        let title = self
            .preview(&hit.id)
            .map(|p| display_title(&p.text))
            .unwrap_or_default();
        if !title.is_empty() {
            title
        } else {
            match hit.kind.as_str() {
                "image" => "Image",
                "file" => "File",
                "link" => "Link",
                _ => "Empty clip",
            }
            .into()
        }
    }
    pub fn selected_previews(
        &self,
        ids: &std::collections::HashSet<String>,
    ) -> Result<Vec<Preview>, String> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let placeholders = std::iter::repeat_n("?", ids.len())
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT id FROM entries WHERE id IN ({placeholders}) ORDER BY COALESCE(updated_at, created_at), rowid"
        );
        let mut statement = self.conn.prepare(&sql).map_err(|e| e.to_string())?;
        let ordered = statement
            .query_map(rusqlite::params_from_iter(ids.iter()), |row| {
                row.get::<_, String>(0)
            })
            .map_err(|e| e.to_string())?;
        let mut previews = Vec::new();
        for id in ordered {
            let id = id.map_err(|e| e.to_string())?;
            previews.push(self.preview(&id).ok_or("A selected clip is unavailable")?);
        }
        if previews.len() != ids.len() {
            return Err("A selected clip was removed".into());
        }
        Ok(previews)
    }

    pub fn open() -> Result<Self, String> {
        let dir = data_dir();
        Self::open_in(&dir)
    }

    fn open_in(dir: &Path) -> Result<Self, String> {
        std::fs::create_dir_all(dir.join("files")).map_err(|e| e.to_string())?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| e.to_string())?;
        let imported = dir.join("import/history.db");
        let live = dir.join("history.db");
        if !live.exists() && imported.exists() {
            let source =
                Connection::open_with_flags(&imported, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                    .map_err(|e| e.to_string())?;
            let staging = dir.join(format!("{}.db", new_id()));
            source
                .backup("main", &staging, None::<fn(rusqlite::backup::Progress)>)
                .map_err(|e| e.to_string())?;
            std::fs::rename(&staging, &live).map_err(|e| e.to_string())?;
        }
        let path = live;
        let conn = Connection::open(&path).map_err(|e| e.to_string())?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| e.to_string())?;
        conn.busy_timeout(std::time::Duration::from_millis(500))
            .map_err(|e| e.to_string())?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            CREATE TABLE IF NOT EXISTS entries (
                id TEXT PRIMARY KEY,
                created_at TEXT NOT NULL,
                updated_at TEXT,
                title TEXT,
                categories TEXT,
                source_name TEXT,
                source_path TEXT,
                copy_count INTEGER,
                content_hash TEXT
            );
            CREATE TABLE IF NOT EXISTS parts (
                id TEXT PRIMARY KEY,
                entry_id TEXT NOT NULL,
                kind TEXT NOT NULL,
                mime TEXT,
                text TEXT,
                file_path TEXT
            );
            CREATE INDEX IF NOT EXISTS parts_entry ON parts(entry_id);
            CREATE INDEX IF NOT EXISTS entries_created ON entries(created_at);
            CREATE INDEX IF NOT EXISTS entries_hash ON entries(content_hash);
            CREATE INDEX IF NOT EXISTS entries_recency ON entries(COALESCE(updated_at, created_at) DESC, id DESC);
            CREATE VIRTUAL TABLE IF NOT EXISTS parts_fts USING fts5(text, entry_id UNINDEXED, tokenize='unicode61');
            CREATE VIRTUAL TABLE IF NOT EXISTS entry_search USING fts5(title, text, entry_id UNINDEXED, tokenize='unicode61', prefix='2 3');
            CREATE TABLE IF NOT EXISTS entry_search_map(entry_id TEXT PRIMARY KEY, seq INTEGER NOT NULL UNIQUE);
            CREATE TABLE IF NOT EXISTS entry_origin(entry_id TEXT PRIMARY KEY, copy_token TEXT NOT NULL, url TEXT NOT NULL DEFAULT '', title TEXT NOT NULL DEFAULT '');
            CREATE TABLE IF NOT EXISTS link_metadata(entry_id TEXT PRIMARY KEY, url TEXT NOT NULL, final_url TEXT NOT NULL, title TEXT NOT NULL, description TEXT NOT NULL, site TEXT NOT NULL, image_path TEXT NOT NULL, icon_path TEXT NOT NULL, retry_after INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS linked_pages(entry_id TEXT NOT NULL, url TEXT NOT NULL, embedded INTEGER NOT NULL, metadata TEXT NOT NULL DEFAULT '', excerpt TEXT NOT NULL DEFAULT '', retry_after INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(entry_id,url));
            CREATE INDEX IF NOT EXISTS linked_pages_pending ON linked_pages(embedded,retry_after);
            CREATE INDEX IF NOT EXISTS linked_pages_url ON linked_pages(url,embedded,retry_after);
            CREATE VIRTUAL TABLE IF NOT EXISTS page_search USING fts5(excerpt, tokenize='unicode61', prefix='2 3');
            CREATE TRIGGER IF NOT EXISTS remove_page_search AFTER DELETE ON entry_search_map BEGIN
                DELETE FROM page_search WHERE rowid=old.seq;
            END;
            CREATE INDEX IF NOT EXISTS parts_links ON parts(kind,entry_id);
            ",
        )
        .map_err(|e| e.to_string())?;
        let indexed: i64 = conn
            .query_row("SELECT count(*) FROM entry_search_map", [], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        if indexed == 0 {
            let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
            {
                let mut stmt = tx
                    .prepare("SELECT id FROM entries ORDER BY COALESCE(updated_at, created_at), id")
                    .map_err(|e| e.to_string())?;
                let rows = stmt
                    .query_map([], |r| r.get::<_, String>(0))
                    .map_err(|e| e.to_string())?;
                for row in rows {
                    refresh_search_entry(&tx, &row.map_err(|e| e.to_string())?)
                        .map_err(|e| e.to_string())?;
                }
            }
            tx.commit().map_err(|e| e.to_string())?;
        }
        Ok(Self {
            conn,
            files: dir.join("files"),
        })
    }

    pub fn recent(&self, limit: usize) -> Vec<Hit> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, COALESCE(title, ''), created_at, COALESCE(source_name, ''), COALESCE(categories, ''), COALESCE(source_path, '')
                 FROM entries
                 ORDER BY COALESCE(updated_at, created_at) DESC, id DESC
                 LIMIT ?1",
            )
            .expect("recent");
        stmt.query_map([limit as i64], row_hit)
            .expect("recent")
            .filter_map(|r| r.ok())
            .collect()
    }

    pub fn search(&self, query: &str, limit: usize) -> Vec<Hit> {
        if search_terms(query).is_empty() {
            return self.recent(limit);
        }
        self.filtered(query, limit, None)
    }

    /// Apply type constraints before LIMIT, across the database rather than
    /// filtering the cached recent/search page. Image files count as images
    /// without changing their native clipboard payload type.
    pub fn filtered(&self, query: &str, limit: usize, kind: Option<&str>) -> Vec<Hit> {
        let image_files = IMAGE_EXTENSIONS
            .iter()
            .map(|extension| format!("lower(p.file_path) LIKE '%.{extension}'"))
            .collect::<Vec<_>>()
            .join(" OR ");
        let predicate = match kind {
            Some("image") => format!(
                "EXISTS (SELECT 1 FROM parts p WHERE p.entry_id=e.id AND (p.kind='image' OR (p.kind='file' AND ({image_files}))))"
            ),
            Some("file") => {
                "EXISTS (SELECT 1 FROM parts p WHERE p.entry_id=e.id AND p.kind='file')".into()
            }
            Some("link") => {
                "EXISTS (SELECT 1 FROM parts p WHERE p.entry_id=e.id AND p.kind='link')".into()
            }
            Some("text") => {
                "EXISTS (SELECT 1 FROM parts p WHERE p.entry_id=e.id AND p.kind='text')".into()
            }
            _ => "1".into(),
        };
        let terms = search_terms(query);
        if terms.is_empty() {
            let sql = format!(
                "SELECT e.id,COALESCE(e.title,''),e.created_at,COALESCE(e.source_name,''),COALESCE(e.categories,''),COALESCE(e.source_path,'') FROM entries e WHERE {predicate} ORDER BY COALESCE(e.updated_at,e.created_at) DESC,e.id DESC LIMIT ?1"
            );
            return self
                .conn
                .prepare_cached(&sql)
                .expect("filtered history")
                .query_map([limit as i64], row_hit)
                .map(|rows| rows.filter_map(Result::ok).collect())
                .unwrap_or_default();
        }
        if kind == Some("image") {
            return self.recent_image_matches(&terms, limit, &predicate);
        }
        self.ranked_search(&terms, limit, &predicate, true)
    }

    /// Image searches match OCR text and filenames, so newest-first is easier
    /// to scan than relevance tiers: exact words no longer outrank a newer
    /// screenshot that only contains a longer word such as "images".
    fn recent_image_matches(&self, terms: &[String], limit: usize, predicate: &str) -> Vec<Hit> {
        let fts = terms.iter().map(|s| format!("\"{s}\"*")).collect::<Vec<_>>().join(" AND ");
        let sql = format!(
            "SELECT e.id,COALESCE(e.title,''),e.created_at,COALESCE(e.source_name,''),COALESCE(e.categories,''),COALESCE(e.source_path,''),snippet(entry_search,-1,char(1),char(2),'…',24) FROM entry_search s JOIN entries e ON e.id=s.entry_id WHERE entry_search MATCH ?1 AND ({predicate}) ORDER BY COALESCE(e.updated_at,e.created_at) DESC,e.id DESC LIMIT ?2"
        );
        let Ok(mut stmt) = self.conn.prepare_cached(&sql) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![fts, limit as i64], |r| {
            let mut hit = row_hit(r)?;
            hit.excerpt = Some(compact_excerpt(&r.get::<_, String>(6)?));
            Ok(hit)
        }) else {
            return Vec::new();
        };
        rows.flatten().collect()
    }

    fn ranked_search(
        &self,
        terms: &[String],
        limit: usize,
        predicate: &str,
        include_page_text: bool,
    ) -> Vec<Hit> {
        if limit == 0 {
            return Vec::new();
        }
        let tiers = search_tiers(terms);
        // Keep work on the FTS index. No payload scan, per-row Rust scoring,
        // network call, embeddings or index rebuild on the typing path.
        // Separate native and OCR passes retain FTS5's descending-rowid fast
        // path. A CASE expression in ORDER BY would sort every broad match.
        // Snippets are evaluated only for the limited result rows, in the same
        // MATCH cursor, rather than reopening a broad posting list per result.
        let sql = format!(
            "SELECT e.id,COALESCE(e.title,''),e.created_at,COALESCE(e.source_name,''),COALESCE(e.categories,''),COALESCE(e.source_path,''),snippet(entry_search,-1,char(1),char(2),'…',24) FROM entry_search s JOIN entries e ON e.id=s.entry_id WHERE entry_search MATCH ?1 AND ({predicate}) AND (CASE WHEN COALESCE(e.categories,'') LIKE '%\"image\"%' THEN 1 ELSE 0 END)=?3 ORDER BY s.rowid DESC LIMIT ?2"
        );
        let Ok(mut stmt) = self.conn.prepare_cached(&sql) else {
            return Vec::new();
        };
        let mut results = Vec::with_capacity(limit.min(200));
        for fts in tiers {
            for is_ocr in [0, 1] {
                let remaining = limit - results.len();
                let rows = stmt.query_map(params![fts, remaining as i64, is_ocr], |r| {
                    let mut hit = row_hit(r)?;
                    hit.excerpt = Some(compact_excerpt(&r.get::<_, String>(6)?));
                    Ok(hit)
                });
                if let Ok(rows) = rows {
                    results.extend(rows.flatten());
                }
                if results.len() >= limit {
                    return results;
                }
            }
        }
        // Page text belongs to URL and text clips, never to image payloads or
        // image files. OCR and filenames were already searched above.
        if !include_page_text {
            return results;
        }
        // Body-only matches are always below copied text, OCR and metadata,
        // even when the body contains the exact phrase and primary text doesn't.
        let body_sql = format!(
            "SELECT e.id,COALESCE(e.title,''),e.created_at,COALESCE(e.source_name,''),COALESCE(e.categories,''),COALESCE(e.source_path,''),snippet(page_search,0,char(1),char(2),'…',24) FROM page_search p JOIN entry_search_map m ON m.seq=p.rowid JOIN entries e ON e.id=m.entry_id WHERE page_search MATCH ?1 AND ({predicate}) ORDER BY p.rowid DESC LIMIT ?2"
        );
        let Ok(mut body_stmt) = self.conn.prepare_cached(&body_sql) else {
            return results;
        };
        let mut seen: std::collections::HashSet<_> =
            results.iter().map(|hit| hit.id.clone()).collect();
        for fts in search_tiers(terms) {
            // Each indexed row maps to one clip. At most results.len() rows
            // can be duplicates, so LIMIT still leaves room for every new hit.
            let Ok(rows) = body_stmt.query_map(params![fts, limit as i64], |r| {
                let mut hit = row_hit(r)?;
                hit.excerpt = Some(format!(
                    "Page: {}",
                    compact_excerpt(&r.get::<_, String>(6)?)
                ));
                Ok(hit)
            }) else {
                continue;
            };
            for hit in rows.flatten() {
                if seen.insert(hit.id.clone()) {
                    results.push(hit);
                }
                if results.len() == limit {
                    return results;
                }
            }
        }
        results
    }

    pub fn preview(&self, id: &str) -> Option<Preview> {
        let (source, created_at, categories, source_url, source_title): (String, String, String, String, String) = self
            .conn
            .query_row(
                "SELECT COALESCE(e.source_name, ''), e.created_at, COALESCE(e.categories, ''), COALESCE(o.url, ''), COALESCE(o.title, '') FROM entries e LEFT JOIN entry_origin o ON o.entry_id=e.id WHERE e.id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .ok()?;
        let mut stmt = self
            .conn
            .prepare("SELECT kind, COALESCE(text, ''), COALESCE(file_path, '') FROM parts WHERE entry_id = ?1")
            .ok()?;
        let parts: Vec<(String, String, String)> = stmt
            .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .ok()?
            .filter_map(|r| r.ok())
            .collect();
        let text = parts
            .iter()
            .find(|p| (p.0 == "text" || p.0 == "link") && !p.1.is_empty())
            .or_else(|| parts.iter().find(|p| p.0 == "ocr" && !p.1.is_empty()))
            .map(|p| p.1.clone())
            .unwrap_or_default();
        let image_path = parts
            .iter()
            .find(|p| p.0 == "image" && !p.2.is_empty())
            .map(|p| recovered_asset_path(&p.2)).filter(|p| p.is_file());
        let file_path = parts
            .iter()
            .find(|p| p.0 == "file" && !p.2.is_empty())
            .map(|p| recovered_file_path(Path::new(&p.2)));
        let file_path = if file_path.as_ref().is_some_and(|p| p.is_file()) { file_path } else {
            parts.iter().find(|p| p.0 == "file_snapshot" && Path::new(&p.2).is_file())
                .map(|p| PathBuf::from(&p.2)).or(file_path)
        };
        let bytes = image_path
            .as_ref()
            .or(file_path.as_ref())
            .and_then(|p| std::fs::metadata(p).ok())
            .map(|m| m.len());
        let kind = if image_path.is_some() {
            "image"
        } else if file_path.is_some() {
            "file"
        } else if categories.contains("link") {
            "link"
        } else {
            "text"
        };
        Some(Preview {
            entry_ids: vec![id.to_string()],
            text,
            image_path,
            file_path,
            source,
            source_url,
            source_title,
            created_at,
            kind: kind.into(),
            bytes,
        })
    }

    /// Keep the actual source bundle on new copies and on deduplicated re-copies.
    pub fn record_text_source(
        &self,
        text: &str,
        name: &str,
        path: &str,
    ) -> Option<(String, String)> {
        if text.len() > 2_000_000 || text.trim().is_empty() {
            return None;
        }
        let tx = self.conn.unchecked_transaction().ok()?;
        let id:String=tx.query_row("SELECT id FROM entries WHERE content_hash=?1 ORDER BY COALESCE(updated_at,created_at) DESC LIMIT 1",[hex_hash(text.as_bytes())],|r|r.get(0)).ok()?;
        if !name.is_empty() {
            tx.execute(
                "UPDATE entries SET source_name=?1,source_path=?2 WHERE id=?3",
                params![name, path, id],
            )
            .ok()?;
        }
        let token = new_id();
        let had_origin: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM entry_origin WHERE entry_id=?1 AND url<>'')",
                [&id],
                |r| r.get(0),
            )
            .ok()?;
        tx.execute("INSERT INTO entry_origin(entry_id,copy_token,url,title) VALUES(?1,?2,'','') ON CONFLICT(entry_id) DO UPDATE SET copy_token=excluded.copy_token,url='',title=''",params![id,token]).ok()?;
        if crate::links::web_url(text).is_none() {
            queue_embedded_links(&tx, &id, text).ok()?;
        }
        if had_origin {
            refresh_search_entry(&tx, &id).ok()?;
        }
        tx.commit().ok()?;
        Some((id, token))
    }

    /// An old browser read can never attach to a newer copy of the same text.
    pub fn finish_origin(
        &self,
        id: &str,
        token: &str,
        url: &str,
        title: &str,
    ) -> rusqlite::Result<bool> {
        if crate::links::web_url(url).is_none() || url.len() > 8192 {
            return Ok(false);
        }
        let title: String = title.chars().take(500).collect();
        let tx = self.conn.unchecked_transaction()?;
        let count = tx.execute(
            "UPDATE entry_origin SET url=?3,title=?4 WHERE entry_id=?1 AND copy_token=?2",
            params![id, token, url, title],
        )?;
        if count == 0 {
            return Ok(false);
        }
        refresh_search_entry(&tx, id)?;
        tx.commit()?;
        Ok(true)
    }

    /// Returns true if this was a new row. A repeat of the latest same text bumps it to the top.
    pub fn insert_text(&mut self, text: &str, source: Option<&str>) -> bool {
        if text.trim().is_empty() || text.len() > 2_000_000 {
            return false;
        }
        let hash = hex_hash(text.as_bytes());
        if self.bump_hash(&hash) {
            return false;
        }
        let id = new_id();
        let now = now_rfc3339();
        let title = display_title(text);
        let kind = if crate::links::web_url(text).is_some() {
            "link"
        } else {
            "text"
        };
        let Ok(tx) = self.conn.transaction() else {
            return false;
        };
        let result = (|| -> rusqlite::Result<()> {
            tx.execute(
                "INSERT INTO entries (id, created_at, updated_at, title, categories, source_name, source_path, copy_count, content_hash)
                 VALUES (?1, ?2, ?2, ?3, ?4, ?5, '', 1, ?6)",
                params![id, now, title, format!("[\"{kind}\"]"), source.unwrap_or(""), hash],
            )?;
            tx.execute(
                "INSERT INTO parts (id, entry_id, kind, mime, text, file_path) VALUES (?1, ?2, ?3, 'text/plain', ?4, '')",
                params![format!("{id}:t"), id, kind, text],
            )?;
            tx.execute(
                "INSERT INTO parts_fts (text, entry_id) VALUES (?1, ?2)",
                params![text, id],
            )?;
            refresh_search_entry(&tx, &id)?;
            Ok(())
        })();
        result.is_ok() && tx.commit().is_ok()
    }

    #[cfg(test)]
    pub fn insert_image(&mut self, bytes: &[u8], ext: &str, source: Option<&str>) -> bool {
        self.insert_image_with_file(bytes, ext, None, source)
    }

    // A copy that carries both image data and a file URL (screenshot tools)
    // becomes one entry holding both parts, not an image entry plus a file entry.
    pub fn insert_image_with_file(
        &mut self,
        bytes: &[u8],
        ext: &str,
        file: Option<&Path>,
        source: Option<&str>,
    ) -> bool {
        if bytes.is_empty() || bytes.len() > 40_000_000 {
            return false;
        }
        let hash = hex_hash(bytes);
        if self.bump_hash(&hash) {
            return false;
        }
        let id = new_id();
        let now = now_rfc3339();
        if !matches!(ext, "png" | "tiff") {
            return false;
        }
        let name = format!("{hash}.{ext}");
        let path = self.files.join(&name);
        if std::fs::write(&path, bytes).is_err() {
            return false;
        }
        let file = file.filter(|f| f.exists());
        let title = file
            .and_then(|f| f.file_name())
            .and_then(|s| s.to_str())
            .map(str::to_string)
            .unwrap_or_else(|| name.clone());
        let categories = if file.is_some() {
            "[\"image\",\"file\"]"
        } else {
            "[\"image\"]"
        };
        let Ok(tx) = self.conn.transaction() else {
            return false;
        };
        let result = (|| -> rusqlite::Result<()> {
            tx.execute(
                "INSERT INTO entries (id, created_at, updated_at, title, categories, source_name, source_path, copy_count, content_hash)
                 VALUES (?1, ?2, ?2, ?3, ?6, ?4, '', 1, ?5)",
                params![id, now, title, source.unwrap_or(""), hash, categories],
            )?;
            tx.execute(
                "INSERT INTO parts (id, entry_id, kind, mime, text, file_path) VALUES (?1, ?2, 'image', ?3, '', ?4)",
                params![format!("{id}:i"), id, format!("image/{ext}"), path.display().to_string()],
            )?;
            if let Some(file) = file {
                tx.execute(
                    "INSERT INTO parts (id, entry_id, kind, mime, text, file_path) VALUES (?1, ?2, 'file', '', '', ?3)",
                    params![format!("{id}:f"), id, file.display().to_string()],
                )?;
            }
            refresh_search_entry(&tx, &id)?;
            Ok(())
        })();
        result.is_ok() && tx.commit().is_ok()
    }

    pub fn insert_file(&mut self, path: &Path, source: Option<&str>) -> bool {
        if !path.exists() {
            return false;
        }
        let hash = hex_hash(path.to_string_lossy().as_bytes());
        let title = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("file")
            .to_string();
        // File-only clipboard payloads can refer to disappearing app drafts.
        // Preserve image bytes while retaining the original filename and file paste type.
        let snapshot = if path.extension().and_then(|s| s.to_str()).is_some_and(|ext| IMAGE_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
            && path.metadata().is_ok_and(|m| m.len() <= 40_000_000) {
            std::fs::read(path).ok().and_then(|bytes| {
                let directory = self.files.join(hex_hash(&bytes));
                let backup = directory.join(&title);
                if std::fs::create_dir_all(&directory).is_ok() && (backup.exists() || std::fs::write(&backup, &bytes).is_ok()) { Some(backup) } else { None }
            })
        } else { None };
        if self.bump_hash(&hash) {
            if let Some(snapshot) = snapshot.as_ref() {
                let _ = self.conn.execute("INSERT OR REPLACE INTO parts (id, entry_id, kind, mime, text, file_path) SELECT id || ':backup', id, 'file_snapshot', '', '', ?1 FROM entries WHERE content_hash=?2 ORDER BY COALESCE(updated_at, created_at) DESC LIMIT 1", params![snapshot.display().to_string(), hash]);
            }
            return false;
        }
        let id = new_id();
        let now = now_rfc3339();
        let Ok(tx) = self.conn.transaction() else {
            return false;
        };
        let result = (|| -> rusqlite::Result<()> {
            tx.execute(
                "INSERT INTO entries (id, created_at, updated_at, title, categories, source_name, source_path, copy_count, content_hash)
                 VALUES (?1, ?2, ?2, ?3, '[\"file\"]', ?4, '', 1, ?5)",
                params![id, now, title, source.unwrap_or(""), hash],
            )?;
            tx.execute(
                "INSERT INTO parts (id, entry_id, kind, mime, text, file_path) VALUES (?1, ?2, 'file', '', '', ?3)",
                params![format!("{id}:f"), id, path.display().to_string()],
            )?;
            tx.execute(
                "INSERT INTO parts_fts (text, entry_id) VALUES (?1, ?2)",
                params![title, id],
            )?;
            if let Some(snapshot) = snapshot.as_ref() {
                tx.execute("INSERT INTO parts (id, entry_id, kind, mime, text, file_path) VALUES (?1, ?2, 'file_snapshot', '', '', ?3)",
                    params![format!("{id}:backup"), id, snapshot.display().to_string()])?;
            }
            refresh_search_entry(&tx, &id)?;
            Ok(())
        })();
        result.is_ok() && tx.commit().is_ok()
    }

    /// Reusing history changes recency, not the original copy time or copy count.
    pub fn record_paste(&self, ids: &[String]) -> rusqlite::Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        for id in ids {
            if tx.execute("UPDATE entries SET updated_at=?1 WHERE id=?2", params![now_rfc3339(), id])? == 0 { continue; }
            tx.execute("DELETE FROM entry_search WHERE rowid=(SELECT seq FROM entry_search_map WHERE entry_id=?1)", [id])?;
            tx.execute("DELETE FROM entry_search_map WHERE entry_id=?1", [id])?;
            refresh_search_entry(&tx, id)?;
        }
        tx.commit()
    }

    fn bump_hash(&self, hash: &str) -> bool {
        let Ok(tx) = self.conn.unchecked_transaction() else {
            return false;
        };
        let now = now_rfc3339();
        let n = self
            .conn
            .execute(
                "UPDATE entries SET updated_at = ?1, copy_count = COALESCE(copy_count, 1) + 1
                 WHERE content_hash = ?2 AND id = (
                     SELECT id FROM entries WHERE content_hash = ?2 ORDER BY COALESCE(updated_at, created_at) DESC LIMIT 1
                 )",
                params![now, hash],
            )
            .unwrap_or(0);
        if n == 0 {
            return false;
        }
        let id: rusqlite::Result<String> = tx.query_row("SELECT id FROM entries WHERE content_hash = ?1 ORDER BY COALESCE(updated_at, created_at) DESC LIMIT 1", [hash], |r| r.get(0));
        let Ok(id) = id else {
            return false;
        };
        let updated = (|| -> rusqlite::Result<()> {
            tx.execute("DELETE FROM entry_search WHERE rowid = (SELECT seq FROM entry_search_map WHERE entry_id = ?1)", [&id])?;
            tx.execute("DELETE FROM entry_search_map WHERE entry_id = ?1", [&id])?;
            refresh_search_entry(&tx, &id)
        })();
        updated.is_ok() && tx.commit().is_ok()
    }

    pub fn pending_ocr(&self) -> rusqlite::Result<Vec<crate::ocr::Job>> {
        let mut stmt = self.conn.prepare(
            "SELECT e.id, p.file_path FROM entries e JOIN parts p ON p.entry_id = e.id
             WHERE p.kind = 'image' AND p.file_path != ''
             AND NOT EXISTS (SELECT 1 FROM parts done WHERE done.entry_id = e.id AND done.kind IN ('ocr', 'ocr_error'))
             GROUP BY e.id ORDER BY COALESCE(e.updated_at, e.created_at) DESC LIMIT 8"
        )?;
        stmt.query_map([], |r| {
            let raw: String = r.get(1)?;
            Ok(crate::ocr::Job {
                id: r.get(0)?,
                path: recovered_asset_path(&raw),
            })
        })?
        .collect()
    }

    pub fn finish_ocr(&mut self, result: &crate::ocr::Completed) -> rusqlite::Result<()> {
        let tx = self.conn.transaction()?;
        let (kind, text) = match &result.text {
            Ok(text) => ("ocr", text),
            Err(error) => ("ocr_error", error),
        };
        let inserted = tx.execute(
            "INSERT OR IGNORE INTO parts (id, entry_id, kind, mime, text, file_path) VALUES (?1, ?2, ?3, 'text/plain', ?4, '')",
            params![format!("{}:ocr", result.id), result.id, kind, text],
        )?;
        if let Ok(text) = &result.text
            && inserted > 0
        {
            tx.execute(
                "INSERT INTO parts_fts (text, entry_id) VALUES (?1, ?2)",
                params![text, result.id],
            )?;
        }
        refresh_search_entry(&tx, &result.id)?;
        tx.commit()
    }
}

fn queue_embedded_links(conn: &Connection, id: &str, text: &str) -> rusqlite::Result<()> {
    for url in crate::links::embedded_urls(text) {
        conn.execute(
            "INSERT OR IGNORE INTO linked_pages(entry_id,url,embedded) VALUES (?1,?2,1)",
            params![id, url],
        )?;
    }
    Ok(())
}

pub fn save_embedded_link(
    conn: &mut Connection,
    id: &str,
    link: &crate::links::Link,
    retry: i64,
    success: bool,
) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    let metadata = [&link.title, &link.description, &link.final_url, &link.site]
        .map(String::as_str)
        .join("\n");
    tx.execute("UPDATE linked_pages SET retry_after=?3, metadata=CASE WHEN ?4 THEN ?5 ELSE metadata END, excerpt=CASE WHEN ?4 THEN ?6 ELSE excerpt END WHERE entry_id=?1 AND url=?2 AND embedded=1", params![id,link.url,retry,success,metadata,link.excerpt])?;
    if success {
        refresh_search_entry(&tx, id)?;
    }
    tx.commit()
}

pub fn save_link(
    conn: &mut Connection,
    id: &str,
    link: &crate::links::Link,
    retry: i64,
) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    tx.execute("INSERT INTO link_metadata(entry_id,url,final_url,title,description,site,image_path,icon_path,retry_after) SELECT ?1,?2,?3,?4,?5,?6,?7,?8,?9 WHERE EXISTS(SELECT 1 FROM entries WHERE id=?1) ON CONFLICT(entry_id) DO UPDATE SET url=excluded.url,final_url=excluded.final_url,title=excluded.title,description=excluded.description,site=excluded.site,image_path=excluded.image_path,icon_path=excluded.icon_path,retry_after=excluded.retry_after",params![id,link.url,link.final_url,link.title,link.description,link.site,link.image_path,link.icon_path,retry])?;
    tx.execute("INSERT INTO linked_pages(entry_id,url,embedded,excerpt) SELECT ?1,?2,0,?3 WHERE EXISTS(SELECT 1 FROM entries WHERE id=?1) AND ?3<>'' ON CONFLICT(entry_id,url) DO UPDATE SET excerpt=excluded.excerpt", params![id,link.url,link.excerpt])?;
    refresh_search_entry(&tx, id)?;
    tx.commit()
}

fn refresh_search_entry(conn: &Connection, id: &str) -> rusqlite::Result<()> {
    let previous_seq = conn
        .query_row(
            "SELECT seq FROM entry_search_map WHERE entry_id = ?1",
            [id],
            |r| r.get::<_, i64>(0),
        )
        .ok();
    conn.execute("DELETE FROM entry_search WHERE rowid = (SELECT seq FROM entry_search_map WHERE entry_id = ?1)", [id])?;
    conn.execute("DELETE FROM entry_search_map WHERE entry_id = ?1", [id])?;
    conn.execute(
        "INSERT INTO entry_search(rowid, title, text, entry_id)
         SELECT ?2, COALESCE(title, ''), COALESCE((SELECT group_concat(text, char(10)) FROM parts WHERE entry_id = e.id AND kind IN ('text', 'link', 'ocr')), '') || char(10) || COALESCE((SELECT title || char(10) || description || char(10) || final_url || char(10) || site FROM link_metadata WHERE entry_id=e.id), '') || char(10) || COALESCE((SELECT url || char(10) || title FROM entry_origin WHERE entry_id=e.id), '') || char(10) || COALESCE((SELECT group_concat(NULLIF(metadata,''), char(10)) FROM linked_pages WHERE entry_id=e.id), ''), id
         FROM entries e WHERE id = ?1", params![id, previous_seq],
    )?;
    let seq = conn.last_insert_rowid();
    conn.execute("INSERT INTO page_search(rowid, excerpt) SELECT ?1, group_concat(excerpt, char(10)) FROM linked_pages WHERE entry_id=?2 AND excerpt<>'' HAVING count(*)>0", params![seq,id])?;
    conn.execute(
        "INSERT INTO entry_search_map(entry_id, seq) VALUES (?1, ?2)",
        params![id, seq],
    )?;
    Ok(())
}

fn display_title(text: &str) -> String {
    text.split_whitespace()
        .flat_map(|word| std::iter::once(' ').chain(word.chars()))
        .skip(1)
        .take(180)
        .collect()
}

fn row_hit(r: &rusqlite::Row<'_>) -> rusqlite::Result<Hit> {
    let categories: String = r.get(4)?;
    let kind = if categories.contains("image") {
        "image"
    } else if categories.contains("file") {
        "file"
    } else if categories.contains("link") {
        "link"
    } else {
        "text"
    };
    Ok(Hit {
        id: r.get(0)?,
        title: r.get(1)?,
        created_at: r.get(2)?,
        source: r.get(3)?,
        source_path: r.get(5)?,
        kind: kind.into(),
        excerpt: None,
    })
}

fn search_terms(query: &str) -> Vec<String> {
    // unicode61 treats punctuation as token separators. Use the same boundary
    // for spaces, hyphens, dots and underscores rather than quoting accidental
    // phrases for just one spelling. Bound parser work for pasted queries.
    query
        .char_indices()
        .take_while(|(i, _)| *i < 1024)
        .map(|(_, c)| c)
        .collect::<String>()
        .split(|c: char| !c.is_alphanumeric() && !unicode_normalization::char::is_combining_mark(c))
        .filter(|s| !s.is_empty())
        .take(16)
        .map(|s| s.chars().take(128).collect())
        .collect()
}

fn search_tiers(terms: &[String]) -> Vec<String> {
    let phrase = format!("\"{}\"", terms.join(" "));
    let prefix = terms
        .iter()
        .map(|s| format!("\"{s}\"*"))
        .collect::<Vec<_>>()
        .join(" AND ");
    if terms.len() == 1 {
        return vec![phrase.clone(), format!("({prefix}) NOT ({phrase})")];
    }
    let near = format!(
        "NEAR({}, 6)",
        terms
            .iter()
            .map(|s| format!("\"{s}\""))
            .collect::<Vec<_>>()
            .join(" ")
    );
    vec![
        phrase.clone(),
        format!("({near}) NOT ({phrase})"),
        format!("({prefix}) NOT (({phrase}) OR ({near}))"),
    ]
}

fn compact_excerpt(raw: &str) -> String {
    let flat = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<_> = flat.chars().collect();
    let first = chars.iter().position(|c| *c == '\u{1}').unwrap_or(0);
    // Keep the first match visible in a narrow, single-line result row.
    let start = first.saturating_sub(20);
    let mut excerpt = String::new();
    if start > 0 {
        excerpt.push('…');
    }
    excerpt.extend(chars.iter().skip(start).take(240));
    if chars.len() > start + 240 {
        excerpt.push('…');
    }
    excerpt
}

/// Native attributed-string offsets use UTF-16, not Rust UTF-8 byte indices.
pub fn excerpt_spans(marked: &str) -> (String, Vec<(usize, usize)>) {
    let mut text = String::new();
    let mut spans = Vec::new();
    let mut start = None;
    let mut offset = 0;
    for c in marked.chars() {
        match c {
            '\u{1}' => start = Some(offset),
            '\u{2}' => {
                if let Some(s) = start.take() {
                    if offset > s {
                        spans.push((s, offset - s));
                    }
                }
            }
            _ => {
                text.push(c);
                offset += c.len_utf16();
            }
        }
    }
    if let Some(s) = start {
        if offset > s {
            spans.push((s, offset - s));
        }
    }
    (text, spans)
}

fn hex_hash(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn now_rfc3339() -> String {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let secs = elapsed.as_secs();
    let days = (secs / 86_400) as i64;
    let tod = secs % 86_400;
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:09}Z",
        tod / 3600,
        (tod / 60) % 60,
        tod % 60,
        elapsed.subsec_nanos()
    )
}

fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y as i32, m as u32, d as u32)
}

fn new_id() -> String {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    format!("c{ns:032x}-{:08x}-{sequence:016x}", std::process::id())
}

fn recovered_asset_path(raw: &str) -> PathBuf {
    let path = PathBuf::from(raw);
    if path.exists() {
        return path;
    }
    // Resolve assets moved after the first export, without editing the database
    // currently used by the running app.
    if raw.contains("/Library/Application%20Support/Clip/files/") {
        if let Some(name) = path.file_name() {
            let recovered = data_dir().join("import/files").join(name);
            if recovered.exists() {
                return recovered;
            }
        }
    }
    path
}

fn recovered_file_path(path: &Path) -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    recover_screenshot(path, &home)
}

fn recover_screenshot(path: &Path, home: &Path) -> PathBuf {
    if path.is_file() { return path.to_path_buf(); }
    // Historical app draft URLs can disappear while the original CleanShot
    // screenshot remains. Only recover exact timestamped names from known apps.
    let temporary = path.starts_with(home.join("Library/Application Support/BeeperTexts/draft_attachments"))
        || path.starts_with(home.join("Library/Application Support/CleanShot/media"));
    if temporary {
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            let bytes = name.as_bytes();
            let timestamped = bytes.len() > 19 && bytes.get(4) == Some(&b'-') && bytes.get(7) == Some(&b'-') && bytes.get(10) == Some(&b'_')
                && bytes[..19].iter().enumerate().all(|(i, c)| match i { 4 | 7 | 13 | 16 => *c == b'-', 10 => *c == b'_', _ => c.is_ascii_digit() });
            let candidate = home.join("Shots").join(name);
            if timestamped && candidate.is_file() { return candidate; }
        }
    }
    path.to_path_buf()
}

pub fn format_when(raw: &str) -> String {
    if raw.len() >= 16 && raw.as_bytes().get(10) == Some(&b'T') {
        return format!("{} {}", &raw[0..10], &raw[11..16]);
    }
    raw.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasting_moves_the_original_entry_to_front_without_recopying() {
        let mut f = Fixture::new();
        f.store.insert_image(b"older image bytes", "png", Some("Beeper"));
        let old = f.store.recent(1)[0].id.clone();
        f.store.insert_image(b"newer image bytes", "png", Some("Chrome"));
        let new = f.store.recent(1)[0].id.clone();
        let original = f.store.preview(&old).unwrap();
        f.store.record_paste(&original.entry_ids).unwrap();
        assert_eq!(f.store.recent(2).iter().map(|h| h.id.as_str()).collect::<Vec<_>>(), [old.as_str(), new.as_str()]);
        assert_eq!(f.store.filtered("", 2, Some("image"))[0].id, old);
        let after = f.store.preview(&old).unwrap();
        assert_eq!(after.created_at, original.created_at);
        assert_eq!(after.source, "Beeper");
        assert_eq!(after.image_path, original.image_path);
        let copies: i64 = f.store.conn.query_row("SELECT copy_count FROM entries WHERE id=?1", [&old], |r| r.get(0)).unwrap();
        assert_eq!(copies, 1);
        let reopened = Store::open_in(&f.dir).unwrap();
        assert_eq!(reopened.recent(1)[0].id, old);
        assert_eq!(reopened.recent(10).len(), 2);
    }

    #[test]
    fn image_file_bytes_survive_temporary_attachment_deletion() {
        let mut f = Fixture::new();
        let path = f.dir.join("draft.png");
        std::fs::write(&path, b"preserve these exact file bytes").unwrap();
        f.store.insert_file(&path, Some("Beeper"));
        let id = f.store.recent(1)[0].id.clone();
        std::fs::remove_file(&path).unwrap();
        let backup = f.store.thumbnail_path(&id).unwrap();
        assert_eq!(std::fs::read(&backup).unwrap(), b"preserve these exact file bytes");
        assert_eq!(backup.file_name().unwrap(), "draft.png");
        let preview = f.store.preview(&id).unwrap();
        assert_eq!(preview.file_path, Some(backup));
        assert_eq!(preview.kind, "file");
        assert!(preview.image_path.is_none());
        assert_eq!(preview.source, "Beeper");
        std::fs::write(&path, b"updated copy").unwrap();
        f.store.insert_file(&path, Some("Beeper"));
        std::fs::remove_file(&path).unwrap();
        assert_eq!(std::fs::read(f.store.thumbnail_path(&id).unwrap()).unwrap(), b"updated copy");
    }

    #[test]
    fn old_beeper_draft_recovers_exact_timestamped_screenshot_only() {
        let f = Fixture::new();
        let home = &f.dir;
        std::fs::create_dir(home.join("Shots")).unwrap();
        let name = "2026-12-12_16-48-06.png";
        let original = home.join("Shots").join(name);
        std::fs::write(&original, b"original screenshot").unwrap();
        let draft = home.join("Library/Application Support/BeeperTexts/draft_attachments/unique").join(name);
        assert_eq!(recover_screenshot(&draft, home), original);
        let unrelated = home.join("Downloads").join(name);
        assert_eq!(recover_screenshot(&unrelated, home), unrelated);
        let other = home.join("Library/Application Support/BeeperTexts/draft_attachments/unique/photo.png");
        std::fs::write(home.join("Shots/photo.png"), b"unrelated photo").unwrap();
        assert_eq!(recover_screenshot(&other, home), other);
    }

    #[test]
    fn phrase_and_hyphen_searches_rank_original_above_ocr_and_loose_matches() {
        let mut f = Fixture::new();
        let original = "Unrelated opening. We want to rank for Reason Pro today.";
        f.store.insert_text(original, None);
        let original_id = f.store.recent(1)[0].id.clone();
        f.store.insert_image(b"synthetic OCR fixture", "png", None);
        let image_id = f.store.recent(1)[0].id.clone();
        f.store
            .finish_ocr(&crate::ocr::Completed {
                id: image_id.clone(),
                text: Ok("Reason Pro screenshot".into()),
            })
            .unwrap();
        f.store
            .insert_text("Reason is useful for this pro project", None);
        let near_id = f.store.recent(1)[0].id.clone();
        f.store
            .insert_text("Reasoning about professional services", None);
        let loose_id = f.store.recent(1)[0].id.clone();
        let expected = vec![original_id.clone(), image_id, near_id, loose_id];
        for query in [
            "reason pro",
            "reason-pro",
            "reason—pro",
            "reason_pro",
            "reason.pro",
        ] {
            let hits = f.store.search(query, 10);
            assert_eq!(
                hits.iter().map(|h| h.id.clone()).collect::<Vec<_>>(),
                expected,
                "{query}"
            );
            let excerpt = hits[0].excerpt.as_ref().unwrap();
            let (text, spans) = excerpt_spans(excerpt);
            assert!(text.contains("Reason Pro"));
            assert!(!spans.is_empty());
            assert_eq!(f.store.preview(&hits[0].id).unwrap().text, original);
            assert_eq!(f.store.search(query, 1)[0].id, original_id);
            assert_eq!(f.store.filtered(query, 1, Some("image"))[0].kind, "image");
        }
    }

    #[test]
    fn relevance_tiers_fill_the_limit_without_duplicates_or_prefix_drops() {
        let mut f = Fixture::new();
        for i in 0..5 {
            f.store.insert_text(&format!("exact reason pro {i}"), None);
        }
        for i in 0..5 {
            f.store
                .insert_text(&format!("near reason for this pro {i}"), None);
        }
        for i in 0..5 {
            f.store
                .insert_text(&format!("loose reasoning professional {i}"), None);
        }
        let hits = f.store.search("reason pro", 12);
        assert_eq!(hits.len(), 12);
        assert_eq!(
            hits.iter()
                .map(|h| &h.id)
                .collect::<std::collections::HashSet<_>>()
                .len(),
            12
        );
        assert!(hits[..5].iter().all(|h| h.title.starts_with("exact")));
        assert!(hits[5..10].iter().all(|h| h.title.starts_with("near")));
        assert!(hits[10..].iter().all(|h| h.title.starts_with("loose")));
        assert_eq!(f.store.search("reason pr", 20).len(), 15);
        assert!(f.store.search("reason pro", 0).is_empty());
        assert!(f.store.search("(\" NOT OR ***)", 10).is_empty());
    }

    #[test]
    fn excerpt_highlights_use_utf16_and_do_not_change_unicode_text() {
        let (text, spans) = excerpt_spans("😀 café \u{1}Reason\u{2} \u{1}Pro\u{2}");
        assert_eq!(text, "😀 café Reason Pro");
        assert_eq!(spans, [(8, 6), (15, 3)]);
        let raw = format!("{}\u{1}needle\u{2}", "x".repeat(1000));
        let excerpt = compact_excerpt(&raw);
        assert!(excerpt.chars().count() < 250);
        assert!(excerpt.contains("needle"));
    }

    #[test]
    fn composed_and_decomposed_accents_remain_searchable_in_text_and_filenames() {
        let mut f = Fixture::new();
        f.store.insert_text("Résumé.pdf", None);
        let id = f.store.recent(1)[0].id.clone();
        for query in ["résumé.pdf", "Résumé.pdf", "resume pdf", "résumé-pdf"] {
            assert_eq!(f.store.search(query, 10)[0].id, id, "{query}");
        }
        f.store.insert_text("Résumé notes and café followup", None);
        for query in [
            "Résumé notes",
            "résumé notes",
            "café followup",
            "café-followup",
        ] {
            assert!(!f.store.search(query, 10).is_empty(), "{query}");
        }
    }

    #[test]
    fn source_urls_are_searchable_and_late_results_cannot_cross_copies() {
        let mut f = Fixture::new();
        let text = "A copied sentence";
        f.store.insert_text(text, Some("Google Chrome"));
        let (id, a) = f
            .store
            .record_text_source(text, "Google Chrome", "/Applications/Google Chrome.app")
            .unwrap();
        let order: Vec<_> = f.store.recent(10).iter().map(|h| h.id.clone()).collect();
        assert!(
            f.store
                .finish_origin(&id, &a, "https://docs.example/first", "First source tab")
                .unwrap()
        );
        assert_eq!(f.store.search("docs.example", 10)[0].id, id);
        assert_eq!(f.store.search("First source", 10)[0].id, id);
        assert_eq!(
            order,
            f.store
                .recent(10)
                .iter()
                .map(|h| h.id.clone())
                .collect::<Vec<_>>()
        );
        assert_eq!(f.store.preview(&id).unwrap().text, text);
        f.store.insert_text(text, Some("Google Chrome"));
        let (_, b) = f
            .store
            .record_text_source(text, "Google Chrome", "/Applications/Google Chrome.app")
            .unwrap();
        assert!(f.store.preview(&id).unwrap().source_url.is_empty());
        assert!(
            !f.store
                .finish_origin(&id, &a, "https://wrong.example/old", "Stale tab")
                .unwrap()
        );
        assert!(f.store.search("First source", 10).is_empty());
        assert!(
            f.store
                .finish_origin(&id, &b, "https://docs.example/second", "Second source tab")
                .unwrap()
        );
        assert_eq!(
            f.store.preview(&id).unwrap().source_title,
            "Second source tab"
        );
        f.store.insert_text(text, Some("Beeper"));
        let _ = f
            .store
            .record_text_source(text, "Beeper", "/Applications/Beeper Desktop.app");
        assert!(
            !f.store
                .finish_origin(&id, &b, "https://wrong.example/late", "Late tab")
                .unwrap()
        );
        assert!(f.store.preview(&id).unwrap().source_url.is_empty());
        assert!(f.store.search("Second source", 10).is_empty());
        assert!(
            !f.store
                .finish_origin(&id, &b, "file:///private/note", "Unsafe")
                .unwrap()
        );
    }

    #[test]
    fn recopy_keeps_the_actual_source_app_bundle() {
        let mut f = Fixture::new();
        f.store.insert_text("A note", Some("TextEdit"));
        f.store
            .record_text_source("A note", "TextEdit", "/System/Applications/TextEdit.app");
        assert_eq!(
            f.store.recent(1)[0].source_path,
            "/System/Applications/TextEdit.app"
        );
        f.store.insert_text("A note", Some("Beeper"));
        f.store
            .record_text_source("A note", "Beeper", "/Applications/Beeper Desktop.app");
        let hits = f.store.search("note", 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].source, "Beeper");
        assert_eq!(hits[0].source_path, "/Applications/Beeper Desktop.app");
        assert_eq!(f.store.preview(&hits[0].id).unwrap().text, "A note");
    }

    #[test]
    fn link_metadata_is_searchable_without_reordering_or_changing_paste() {
        let mut f = Fixture::new();
        let url = "https://short.example/opaque";
        f.store.insert_text(url, Some("Beeper"));
        let id = f.store.recent(1)[0].id.clone();
        f.store.insert_text("A newer clip", None);
        let before: Vec<_> = f.store.recent(10).into_iter().map(|h| h.id).collect();
        let link = crate::links::Link {
            url: url.into(),
            final_url: "https://cafe.example/blue-bottle".into(),
            title: "Blue Bottle Coffee".into(),
            description: "1227 Broadway, New York".into(),
            site: "Coffee places".into(),
            ..Default::default()
        };
        for _ in 0..2 {
            save_link(&mut f.store.conn, &id, &link, i64::MAX).unwrap();
        }
        for q in ["blue bottle", "Broadway", "cafe.example", "Coffee places"] {
            assert_eq!(f.store.search(q, 10)[0].id, id);
        }
        assert_eq!(f.store.filtered("blue bottle", 10, Some("link")).len(), 1);
        assert!(f.store.filtered("blue bottle", 10, Some("text")).is_empty());
        assert_eq!(f.store.preview(&id).unwrap().text, url);
        assert_eq!(
            before,
            f.store
                .recent(10)
                .into_iter()
                .map(|h| h.id)
                .collect::<Vec<_>>()
        );
        assert_eq!(f.store.search("blue bottle", 10).len(), 1);
        let reopened = Store::open_in(&f.dir).unwrap();
        assert_eq!(reopened.search("blue bottle", 10).len(), 1);
    }

    #[test]
    fn embedded_metadata_and_excerpts_are_searchable_but_body_matches_rank_last() {
        let mut f = Fixture::new();
        let note = "A copied post: https://www.example.com/clinic";
        assert!(f.store.insert_text(note, None));
        let (id, _) = f.store.record_text_source(note, "Example", "").unwrap();
        assert_eq!(
            f.store
                .conn
                .query_row("SELECT count(*) FROM linked_pages", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            1
        );
        let link = crate::links::Link {
            url: "https://www.example.com/clinic".into(),
            title: "Targeted Ultrasound".into(),
            description: "Noninvasive outpatient treatment".into(),
            excerpt: "The center offers histotripsy research and targeted ultrasound".into(),
            ..Default::default()
        };
        save_embedded_link(&mut f.store.conn, &id, &link, i64::MAX, true).unwrap();
        assert_eq!(f.store.search("outpatient", 10)[0].id, id);
        let body = f.store.search("histotripsy", 10);
        assert_eq!(body[0].id, id);
        assert!(body[0].excerpt.as_deref().unwrap().starts_with("Page: "));
        assert_eq!(f.store.search("targeted ultrasound", 10).len(), 1);
        assert!(f.store.filtered("histotripsy", 10, Some("link")).is_empty());
        assert_eq!(f.store.filtered("histotripsy", 10, Some("text")).len(), 1);
        assert_eq!(f.store.preview(&id).unwrap().text, note);
        f.store.insert_text("A histotripsy-focused note", None);
        let text_id = f.store.recent(1)[0].id.clone();
        f.store.insert_text(note, None);
        let hits = f.store.search("histotripsy", 10);
        assert_eq!(
            hits.into_iter().map(|h| h.id).collect::<Vec<_>>(),
            [text_id, id]
        );
    }

    struct Fixture {
        store: Store,
        dir: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("clip-test-{}", new_id()));
            let store = Store::open_in(&dir).unwrap();
            Self { store, dir }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            // Only this fixture's uniquely named directory is removed.
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn preserves_whitespace_and_link_content() {
        let mut fixture = Fixture::new();
        let text = "  indented code\n\n";
        assert!(fixture.store.insert_text(text, Some("Editor")));
        let hits = fixture.store.search("indented", 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(fixture.store.preview(&hits[0].id).unwrap().text, text);
        assert!(fixture.store.insert_text("https://example.com/path", None));
        let hits = fixture.store.search("example", 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(
            fixture.store.preview(&hits[0].id).unwrap().text,
            "https://example.com/path"
        );
    }

    #[test]
    fn image_copied_with_its_file_is_one_entry_with_both_parts() {
        let mut fixture = Fixture::new();
        let file = fixture.store.files.join("2026-01-01_00-00-00.png");
        std::fs::write(&file, b"synthetic file").unwrap();
        assert!(
            fixture
                .store
                .insert_image_with_file(b"synthetic image", "png", Some(&file), None)
        );
        let hits = fixture.store.recent(10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "2026-01-01_00-00-00.png");
        let preview = fixture.store.preview(&hits[0].id).unwrap();
        assert!(preview.image_path.is_some());
        assert_eq!(preview.file_path.as_deref(), Some(file.as_path()));
        assert_eq!(preview.kind, "image");
        assert!(!fixture.store.insert_image_with_file(
            b"synthetic image",
            "png",
            Some(&file),
            None
        ));
        assert_eq!(fixture.store.recent(10).len(), 1);
    }

    #[test]
    fn image_filter_includes_image_files_and_searches_beyond_the_recent_page() {
        let mut fixture = Fixture::new();
        let path = fixture.store.files.join("needle-screenshot.PNG");
        std::fs::write(&path, b"synthetic file").unwrap();
        fixture.store.insert_file(&path, None);
        for i in 0..220 {
            fixture.store.insert_text(&format!("needle text {i}"), None);
        }
        assert!(
            fixture
                .store
                .recent(200)
                .iter()
                .all(|hit| hit.kind == "text")
        );
        let images = fixture.store.filtered("", 80, Some("image"));
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].title, "needle-screenshot.PNG");
        assert_eq!(images[0].kind, "file");
        assert_eq!(fixture.store.filtered("needle", 80, Some("image")).len(), 1);
        assert!(
            fixture
                .store
                .filtered("absent", 80, Some("image"))
                .is_empty()
        );
    }

    #[test]
    fn image_filter_keeps_ocr_and_filenames_but_skips_page_text() {
        let mut f = Fixture::new();
        assert!(f.store.insert_image(b"synthetic image", "png", None));
        let image = f.store.recent(1)[0].id.clone();
        f.store
            .finish_ocr(&crate::ocr::Completed {
                id: image.clone(),
                text: Ok("A scan about histotripsy".into()),
            })
            .unwrap();
        let path = f.store.files.join("histotripsy.PNG");
        std::fs::write(&path, b"synthetic path fixture").unwrap();
        assert!(f.store.insert_file(&path, None));
        let file = f.store.recent(1)[0].id.clone();
        let url = "https://histosonics.com/";
        assert!(f.store.insert_text(url, None));
        let link_id = f.store.recent(1)[0].id.clone();
        let link = crate::links::Link {
            url: url.into(),
            title: "HistoSonics | Leader in Histotripsy".into(),
            excerpt: "Minimally invasive care".into(),
            ..Default::default()
        };
        save_link(&mut f.store.conn, &link_id, &link, i64::MAX).unwrap();
        for limit in [1, 200] {
            let images = f.store.filtered("histotripsy", limit, Some("image"));
            assert_eq!(
                images.iter().map(|h| &h.id).collect::<Vec<_>>(),
                [&file, &image][..limit.min(2)]
            );
        }
        assert!(f.store.filtered("minimally", 200, Some("image")).is_empty());
        assert_eq!(
            f.store.filtered("minimally", 200, Some("link"))[0].id,
            link_id
        );
        assert_eq!(f.store.search("minimally", 80)[0].id, link_id);
    }

    #[test]
    fn image_search_lists_newest_matches_first_even_for_longer_words() {
        let mut f = Fixture::new();
        let mut ids = Vec::new();
        for (bytes, text) in [(&b"one"[..], "image grid"), (b"two", "images folder"), (b"three", "unrelated")] {
            assert!(f.store.insert_image(bytes, "png", None));
            let id = f.store.recent(1)[0].id.clone();
            f.store.finish_ocr(&crate::ocr::Completed { id: id.clone(), text: Ok(text.into()) }).unwrap();
            ids.push(id);
        }
        let hits = f.store.filtered("image", 10, Some("image"));
        assert_eq!(hits.iter().map(|h| h.id.clone()).collect::<Vec<_>>(), vec![ids[1].clone(), ids[0].clone()]);
        let (_, spans) = excerpt_spans(hits[0].excerpt.as_ref().unwrap());
        assert!(!spans.is_empty());
    }

    #[test]
    fn image_files_get_thumbnails_without_changing_their_paste_type() {
        let mut fixture = Fixture::new();
        for name in [
            "screenshot.png",
            "IMG_8176.PNG",
            "photo.jpeg",
            "photo.HEIC",
            "notes.txt",
        ] {
            let path = fixture.store.files.join(name);
            std::fs::write(&path, b"synthetic path fixture").unwrap();
            assert!(fixture.store.insert_file(&path, None));
            let hit = fixture
                .store
                .search(name.split('.').next().unwrap(), 10)
                .into_iter()
                .find(|hit| hit.title == name)
                .unwrap();
            let thumbnail = fixture.store.thumbnail_path(&hit.id);
            if name.ends_with(".txt") {
                assert!(thumbnail.is_none());
            } else {
                assert_eq!(thumbnail, Some(path.clone()));
            }
            let preview = fixture.store.preview(&hit.id).unwrap();
            assert_eq!(hit.kind, "file");
            assert_eq!(preview.kind, "file");
            assert_eq!(preview.file_path, Some(path));
            assert!(preview.image_path.is_none());
        }
    }

    #[test]
    fn rapid_inserts_never_overwrite_each_other() {
        let mut fixture = Fixture::new();
        for i in 0..500 {
            assert!(fixture.store.insert_text(&format!("burst item {i}"), None));
        }
        assert_eq!(fixture.store.recent(1000).len(), 500);
        let count: i64 = fixture
            .store
            .conn
            .query_row("SELECT count(*) FROM parts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 500);
    }

    #[test]
    fn repeats_deduplicate_without_losing_content() {
        let mut fixture = Fixture::new();
        assert!(fixture.store.insert_text("repeated", None));
        assert!(!fixture.store.insert_text("repeated", None));
        assert_eq!(fixture.store.recent(10).len(), 1);
        let copies: i64 = fixture
            .store
            .conn
            .query_row("SELECT copy_count FROM entries", [], |r| r.get(0))
            .unwrap();
        assert_eq!(copies, 2);
    }

    #[test]
    fn failed_part_write_rolls_back_entry_and_search_index() {
        let mut fixture = Fixture::new();
        fixture.store.conn.execute_batch(
            "CREATE TRIGGER reject_part BEFORE INSERT ON parts BEGIN SELECT RAISE(ABORT, 'disk-write-fault'); END;"
        ).unwrap();
        assert!(
            !fixture
                .store
                .insert_text("must not survive partially", None)
        );
        assert!(fixture.store.recent(10).is_empty());
        let count: i64 = fixture
            .store
            .conn
            .query_row("SELECT count(*) FROM parts_fts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 0);
    }

    #[test]
    fn literal_underscore_does_not_match_arbitrary_titles() {
        let mut fixture = Fixture::new();
        fixture.store.insert_text("alphaXbeta", None);
        fixture.store.insert_text("alpha_beta", None);
        let hits = fixture.store.search("alpha_beta", 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "alpha_beta");
        assert!(fixture.store.search("no_such_value", 10).is_empty());
    }

    #[test]
    fn punctuation_cannot_inject_fts_syntax() {
        let mut fixture = Fixture::new();
        fixture.store.insert_text("needle document", None);
        for query in ["needle\"", "needle*", "needle)", "needle:"] {
            assert_eq!(fixture.store.search(query, 10).len(), 1, "{query}");
        }
    }

    #[test]
    fn ocr_is_searchable_without_reading_image_data() {
        let fixture = Fixture::new();
        fixture.store.conn.execute(
            "INSERT INTO entries (id, created_at, title, categories) VALUES ('scan', '2026-01-01T00:00:00Z', 'screenshot.png', '[\"image\"]')", [],
        ).unwrap();
        fixture
            .store
            .conn
            .execute(
                "INSERT INTO parts(id, entry_id, kind, text) VALUES ('scan:ocr', 'scan', 'ocr', 'Invoice asparagus')",
                [],
            )
            .unwrap();
        refresh_search_entry(&fixture.store.conn, "scan").unwrap();
        let hits = fixture.store.search("aspar", 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "scan");
    }

    #[test]
    fn recent_uses_recency_index() {
        let fixture = Fixture::new();
        let plan: String = fixture.store.conn.query_row(
            "EXPLAIN QUERY PLAN SELECT id FROM entries ORDER BY COALESCE(updated_at, created_at) DESC, id DESC LIMIT 80", [], |r| r.get(3),
        ).unwrap();
        assert!(plan.contains("entries_recency"), "{plan}");
    }

    #[test]
    fn display_titles_skip_whitespace_without_changing_pasted_text() {
        let mut fixture = Fixture::new();
        let text = " \t\n\r\n\u{2003}    first real line  \n    keep indentation\n\n";
        fixture.store.insert_text(text, None);
        let hit = fixture.store.recent(1).remove(0);
        assert_eq!(hit.title, "first real line keep indentation");
        assert_eq!(fixture.store.preview(&hit.id).unwrap().text, text);
        // Old imported entries may already have an empty/whitespace title.
        fixture
            .store
            .conn
            .execute("UPDATE entries SET title=' \t\n' WHERE id=?1", [&hit.id])
            .unwrap();
        let imported = fixture.store.recent(1).remove(0);
        assert_eq!(
            fixture.store.list_title(&imported),
            "first real line keep indentation"
        );
        assert_eq!(fixture.store.preview(&hit.id).unwrap().text, text);
        assert_eq!(display_title("\t  code\nsecond line"), "code second line");
        assert_eq!(display_title("\n\t "), "");
        assert_eq!(display_title(&"ü".repeat(300)).chars().count(), 180);
    }

    #[test]
    fn existing_template_titles_include_later_lines_but_paste_stays_verbatim() {
        let mut fixture = Fixture::new();
        let text = "- looking forward today\r\n    -\n- grateful for\n    -\n- what was good\n    -\n- what was bad\n    -";
        fixture.store.insert_text(text, None);
        let hit = fixture.store.recent(1).remove(0);
        fixture
            .store
            .conn
            .execute(
                "UPDATE entries SET title='- looking forward today' WHERE id=?1",
                [&hit.id],
            )
            .unwrap();
        let old = fixture.store.recent(1).remove(0);
        assert_eq!(
            fixture.store.list_title(&old),
            "- looking forward today - - grateful for - - what was good - - what was bad -"
        );
        assert_eq!(fixture.store.preview(&old.id).unwrap().text, text);
        let selected = fixture
            .store
            .selected_previews(&[old.id.clone()].into_iter().collect())
            .unwrap();
        assert_eq!(selected[0].text, text);
        assert_eq!(fixture.store.search("grateful", 10)[0].id, old.id);
    }

    #[test]
    fn batch_paste_orders_by_last_copy_not_selection_or_search_order() {
        let mut fixture = Fixture::new();
        for text in ["first", "second", "third"] {
            fixture.store.insert_text(text, None);
        }
        let hits = fixture.store.recent(10);
        let ids = hits.iter().map(|h| h.id.clone()).collect();
        for (i, word) in ["first", "second", "third"].into_iter().enumerate() {
            let id = &hits.iter().find(|h| h.title == word).unwrap().id;
            fixture
                .store
                .conn
                .execute(
                    "UPDATE entries SET created_at=?1, updated_at=NULL WHERE id=?2",
                    params![format!("2026-01-01T00:00:0{i}Z"), id],
                )
                .unwrap();
        }
        let texts = || {
            fixture
                .store
                .selected_previews(&ids)
                .unwrap()
                .into_iter()
                .map(|p| p.text)
                .collect::<Vec<_>>()
        };
        assert_eq!(texts(), ["first", "second", "third"]);
        let first_id = &hits.iter().find(|h| h.title == "first").unwrap().id;
        fixture
            .store
            .conn
            .execute(
                "UPDATE entries SET updated_at='2026-01-02T00:00:00Z' WHERE id=?1",
                [first_id],
            )
            .unwrap();
        assert_eq!(texts(), ["second", "third", "first"]);
        let missing = ["does-not-exist".into()].into_iter().collect();
        assert!(fixture.store.selected_previews(&missing).is_err());
    }

    #[test]
    fn opening_recovered_history_does_not_modify_the_archive() {
        let mut fixture = Fixture::new();
        fixture.store.insert_text("recovered original", None);
        let dest = fixture.dir.join("fresh-app");
        std::fs::create_dir_all(dest.join("import")).unwrap();
        let archive = dest.join("import/history.db");
        fixture
            .store
            .conn
            .backup("main", &archive, None::<fn(rusqlite::backup::Progress)>)
            .unwrap();
        let mut live = Store::open_in(&dest).unwrap();
        assert!(dest.join("history.db").exists());
        assert_eq!(live.search("recovered", 10).len(), 1);
        live.insert_text("newly captured", None);
        let source = Connection::open(&archive).unwrap();
        let count: i64 = source
            .query_row("SELECT count(*) FROM entries", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1);
        assert_eq!(live.recent(10).len(), 2);
    }

    #[test]
    fn ocr_completion_indexes_once_and_failed_jobs_do_not_loop() {
        let mut fixture = Fixture::new();
        assert!(fixture.store.insert_image(
            b"synthetic fixture, not decoded in this test",
            "png",
            None
        ));
        let job = fixture.store.pending_ocr().unwrap().remove(0);
        let completed = crate::ocr::Completed {
            id: job.id,
            text: Ok("screenshot bananas".into()),
        };
        fixture.store.finish_ocr(&completed).unwrap();
        fixture.store.finish_ocr(&completed).unwrap();
        assert!(fixture.store.pending_ocr().unwrap().is_empty());
        assert_eq!(fixture.store.search("bananas", 10).len(), 1);
        let count: i64 = fixture
            .store
            .conn
            .query_row("SELECT count(*) FROM parts_fts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1);

        assert!(
            fixture
                .store
                .insert_image(b"second synthetic fixture", "png", None)
        );
        let job = fixture.store.pending_ocr().unwrap().remove(0);
        fixture
            .store
            .finish_ocr(&crate::ocr::Completed {
                id: job.id,
                text: Err("not an image".into()),
            })
            .unwrap();
        assert!(fixture.store.pending_ocr().unwrap().is_empty());
    }

    #[test]
    fn recopy_updates_search_order_but_background_ocr_does_not() {
        let mut fixture = Fixture::new();
        fixture.store.insert_text("common first", None);
        fixture.store.insert_text("common second", None);
        assert_eq!(fixture.store.search("common", 10)[0].title, "common second");
        fixture.store.insert_text("common first", None);
        let ordered = fixture.store.search("common", 10);
        assert_eq!(ordered[0].title, "common first");
        let old_id = ordered[1].id.clone();
        fixture
            .store
            .finish_ocr(&crate::ocr::Completed {
                id: old_id,
                text: Ok("common scanned content".into()),
            })
            .unwrap();
        assert_eq!(fixture.store.search("common", 10)[0].title, "common first");
    }

    #[test]
    fn civil_dates_include_epoch_and_leap_day() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(19_782), (2024, 2, 29));
    }

    #[test]
    #[ignore = "explicit synthetic performance run"]
    fn benchmark_100k_synthetic_entries() {
        let mut fixture = Fixture::new();
        let real_links = if let Some(path) = std::env::var_os("CLIP_BENCH_LINK_DB") {
            let source =
                Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                    .unwrap();
            let mut stmt = source.prepare("SELECT p.text, COALESCE(m.title,''), COALESCE(m.description,''), COALESCE(m.final_url,''), COALESCE(m.site,'') FROM parts p LEFT JOIN link_metadata m ON m.entry_id=p.entry_id WHERE p.kind='link'").unwrap();
            let links: Vec<crate::links::Link> = stmt
                .query_map([], |r| {
                    Ok(crate::links::Link {
                        url: r.get(0)?,
                        title: r.get(1)?,
                        description: r.get(2)?,
                        final_url: r.get(3)?,
                        site: r.get(4)?,
                        ..Default::default()
                    })
                })
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            let count = links.len();
            for link in links {
                if fixture.store.insert_text(&link.url, None) {
                    let id = fixture.store.recent(1)[0].id.clone();
                    save_link(&mut fixture.store.conn, &id, &link, i64::MAX).unwrap();
                }
            }
            count
        } else {
            0
        };
        let page_stride = if std::env::var_os("CLIP_BENCH_ALL_PAGES").is_some() {
            1
        } else {
            5
        };
        println!(
            "Corpus: {real_links} local link rows plus 100000 synthetic clips ({} with metadata and page excerpts)",
            100_000 / page_stride,
        );
        let tx = fixture.store.conn.transaction().unwrap();
        {
            let mut entry = tx.prepare_cached(
                "INSERT INTO entries(id, created_at, updated_at, title, categories) VALUES (?1, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', ?2, '[\"text\"]')"
            ).unwrap();
            let mut index = tx
                .prepare_cached("INSERT INTO parts_fts(text, entry_id) VALUES (?1, ?2)")
                .unwrap();
            let mut page = "The main page excerpt explains a sample therapy, exact thresholds, and research updates. ".repeat(25);
            page.truncate(2_000);
            let mut metadata = tx.prepare_cached("INSERT INTO linked_pages(entry_id,url,embedded,metadata,excerpt,retry_after) VALUES(?1,'https://example.com/fixture',1,?2,?3,9223372036854775807)").unwrap();
            for n in 0..100_000 {
                let id = format!("synthetic-{n:06}");
                let text = format!("Synthetic clipboard record {n} project bucket{}", n % 1000);
                entry.execute(params![id, text]).unwrap();
                index.execute(params![text, id]).unwrap();
                if n % page_stride == 0 {
                    metadata
                        .execute(params![
                            id,
                            format!("Zinnia metadata metadataonly{n}"),
                            page
                        ])
                        .unwrap();
                }
                refresh_search_entry(&tx, &id).unwrap();
            }
        }
        tx.commit().unwrap();
        for (name, query) in [
            ("recent", ""),
            ("rare", "bucket999"),
            ("common", "clipboard"),
            ("phrase", "synthetic clipboard"),
            ("hyphen", "synthetic-clipboard"),
            ("near", "clipboard project"),
            ("prefix", "clipb proj"),
            ("metadata", "zinnia metadata"),
            ("body", "sample therapy"),
            ("body prefix", "sampl ther"),
            ("image filter on page text", "sample therapy"),
            ("miss", "missingvalue"),
        ] {
            let mut times = Vec::new();
            for _ in 0..40 {
                let start = std::time::Instant::now();
                let image_filter = name == "image filter on page text";
                let hits = if image_filter {
                    fixture.store.filtered(query, 200, Some("image"))
                } else {
                    fixture.store.search(query, 80)
                };
                times.push(start.elapsed().as_micros());
                if name == "miss" || image_filter {
                    assert!(hits.is_empty());
                } else {
                    assert_eq!(hits.len(), 80);
                }
            }
            times.sort_unstable();
            println!(
                "100k synthetic {name}: p50={}us p95={}us",
                times[20], times[38]
            );
        }
    }
}
