//! SQLite library database. Used only from the UI thread.

use crate::meta::ComicInfo;
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;

const MIGRATIONS: &[&str] = &[
    // v1
    "CREATE TABLE series(
        id INTEGER PRIMARY KEY,
        title TEXT NOT NULL,
        source TEXT,
        source_url TEXT UNIQUE,
        publisher TEXT NOT NULL DEFAULT '',
        year TEXT NOT NULL DEFAULT '',
        description TEXT NOT NULL DEFAULT '',
        genres TEXT NOT NULL DEFAULT '',
        cover TEXT NOT NULL DEFAULT '');
     CREATE TABLE comics(
        id INTEGER PRIMARY KEY,
        series_id INTEGER REFERENCES series(id) ON DELETE SET NULL,
        number TEXT NOT NULL DEFAULT '',
        title TEXT NOT NULL,
        path TEXT NOT NULL UNIQUE,
        format TEXT NOT NULL DEFAULT '',
        page_count INTEGER NOT NULL DEFAULT 0,
        last_page INTEGER NOT NULL DEFAULT 0,
        read INTEGER NOT NULL DEFAULT 0,
        added INTEGER NOT NULL,
        read_at INTEGER,
        source_chapter_id TEXT,
        writer TEXT NOT NULL DEFAULT '',
        penciller TEXT NOT NULL DEFAULT '',
        summary TEXT NOT NULL DEFAULT '');
     CREATE INDEX comics_series ON comics(series_id);
     CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);",
    // v2: tracker (Metron cache, pulls, marks, lists) and links from the library to Metron.
    "CREATE TABLE metron_series(
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL,
        volume INTEGER NOT NULL DEFAULT 0,
        year_began INTEGER NOT NULL DEFAULT 0,
        year_end INTEGER NOT NULL DEFAULT 0,
        publisher TEXT NOT NULL DEFAULT '',
        issue_count INTEGER NOT NULL DEFAULT 0,
        description TEXT NOT NULL DEFAULT '',
        genres TEXT NOT NULL DEFAULT '',
        fetched_at INTEGER NOT NULL DEFAULT 0,
        issues_fetched_at INTEGER NOT NULL DEFAULT 0);
     CREATE TABLE metron_issues(
        id INTEGER PRIMARY KEY,
        series_id INTEGER NOT NULL,
        number TEXT NOT NULL DEFAULT '',
        title TEXT NOT NULL DEFAULT '',
        store_date TEXT NOT NULL DEFAULT '',
        cover_date TEXT NOT NULL DEFAULT '',
        image TEXT NOT NULL DEFAULT '');
     CREATE INDEX metron_issues_series ON metron_issues(series_id);
     CREATE INDEX metron_issues_store ON metron_issues(store_date);
     CREATE TABLE metron_weeks(week_start TEXT PRIMARY KEY, fetched_at INTEGER NOT NULL);
     CREATE TABLE pulls(series_id INTEGER PRIMARY KEY, added INTEGER NOT NULL, auto_download INTEGER NOT NULL DEFAULT 1);
     CREATE TABLE marks(
        kind TEXT NOT NULL,
        ref INTEGER NOT NULL,
        rating INTEGER NOT NULL DEFAULT 0,
        note TEXT NOT NULL DEFAULT '',
        want INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY(kind, ref));
     CREATE TABLE lists(id INTEGER PRIMARY KEY, name TEXT NOT NULL, created INTEGER NOT NULL);
     CREATE TABLE list_items(
        list_id INTEGER NOT NULL REFERENCES lists(id) ON DELETE CASCADE,
        position INTEGER NOT NULL,
        kind TEXT NOT NULL,
        ref INTEGER NOT NULL);
     CREATE TABLE pull_attempts(issue_id INTEGER PRIMARY KEY, last_try INTEGER NOT NULL);
     ALTER TABLE series ADD COLUMN metron_id INTEGER;
     ALTER TABLE comics ADD COLUMN metron_issue_id INTEGER;",
    // v3: per-issue credits and synopsis (Metron issue detail endpoint).
    "CREATE TABLE metron_issue_details(
        id INTEGER PRIMARY KEY,
        description TEXT NOT NULL DEFAULT '',
        credits TEXT NOT NULL DEFAULT '',
        pages INTEGER NOT NULL DEFAULT 0,
        fetched_at INTEGER NOT NULL);",
];

#[derive(Clone, Debug, Default)]
pub struct Comic {
    pub id: i64,
    pub series_id: Option<i64>,
    pub series: String,
    pub number: String,
    pub title: String,
    pub path: String,
    pub format: String,
    pub page_count: usize,
    pub last_page: usize,
    pub read: bool,
    /// When it was added to the library (unix seconds).
    pub added: i64,
    pub read_at: Option<i64>,
    /// Came from an online source (vs. imported from disk).
    pub downloaded: bool,
    pub writer: String,
    pub penciller: String,
    pub summary: String,
    pub publisher: String,
    pub year: String,
    pub genres: String,
    pub web: String,
    /// Metron issue this comic was downloaded as (or linked to).
    pub metron_issue_id: Option<i64>,
    /// Metron series the comic's series is linked to.
    pub series_metron_id: Option<i64>,
}

impl Comic {
    pub fn display_title(&self) -> String {
        match (self.series.is_empty(), self.number.is_empty()) {
            (false, false) => format!("{} #{}", self.series, self.number),
            (false, true) if self.title.is_empty() => self.series.clone(),
            _ => self.title.clone(),
        }
    }

    pub fn to_info(&self) -> ComicInfo {
        ComicInfo {
            series: self.series.clone(),
            number: self.number.clone(),
            title: self.title.clone(),
            summary: self.summary.clone(),
            year: self.year.clone(),
            publisher: self.publisher.clone(),
            writer: self.writer.clone(),
            penciller: self.penciller.clone(),
            genre: self.genres.clone(),
            web: self.web.clone(),
            page_count: self.page_count,
        }
    }
}

/// Series-level data from a source, stored alongside downloaded issues.
#[derive(Clone, Debug, Default)]
pub struct SeriesMeta {
    pub title: String,
    pub source: String,
    pub source_url: String,
    pub publisher: String,
    pub year: String,
    pub description: String,
    pub genres: String,
    pub cover: String,
}

pub struct Db(Connection);

mod tracker;

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

impl Db {
    pub fn open(path: &Path) -> rusqlite::Result<Db> {
        Self::init(Connection::open(path)?)
    }

    #[cfg(test)]
    pub fn memory() -> rusqlite::Result<Db> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> rusqlite::Result<Db> {
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;")?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(version as usize) {
            let tx = conn.unchecked_transaction()?;
            tx.execute_batch(sql)?;
            tx.execute_batch(&format!("PRAGMA user_version = {}", i + 1))?;
            tx.commit()?;
        }
        Ok(Db(conn))
    }

    pub fn setting(&self, key: &str) -> Option<String> {
        self.0.query_row("SELECT value FROM settings WHERE key=?", [key], |r| r.get(0)).optional().ok().flatten()
    }

    pub fn set_setting(&self, key: &str, value: &str) {
        let _ = self.0.execute("INSERT OR REPLACE INTO settings(key, value) VALUES (?, ?)", [key, value]);
    }

    pub fn comics(&self) -> rusqlite::Result<Vec<Comic>> {
        let mut st = self.0.prepare(
            "SELECT c.id, c.series_id, COALESCE(s.title, ''), c.number, c.title, c.path, c.format, c.page_count,
                    c.last_page, c.read, c.added, c.read_at, c.source_chapter_id IS NOT NULL, c.writer, c.penciller, c.summary,
                    COALESCE(s.publisher, ''), COALESCE(s.year, ''), COALESCE(s.genres, ''), COALESCE(s.source_url, ''),
                    c.metron_issue_id, s.metron_id
             FROM comics c LEFT JOIN series s ON s.id = c.series_id",
        )?;
        let rows = st.query_map([], |r| {
            Ok(Comic {
                id: r.get(0)?,
                series_id: r.get(1)?,
                series: r.get(2)?,
                number: r.get(3)?,
                title: r.get(4)?,
                path: r.get(5)?,
                format: r.get(6)?,
                page_count: r.get::<_, i64>(7)? as usize,
                last_page: r.get::<_, i64>(8)? as usize,
                read: r.get(9)?,
                added: r.get(10)?,
                read_at: r.get(11)?,
                downloaded: r.get(12)?,
                writer: r.get(13)?,
                penciller: r.get(14)?,
                summary: r.get(15)?,
                publisher: r.get(16)?,
                year: r.get(17)?,
                genres: r.get(18)?,
                web: r.get(19)?,
                metron_issue_id: r.get(20)?,
                series_metron_id: r.get(21)?,
            })
        })?;
        let mut v = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        v.sort_by(|a, b| {
            crate::formats::natural_cmp(&a.series, &b.series)
                .then_with(|| crate::formats::natural_cmp(&a.number, &b.number))
                .then_with(|| crate::formats::natural_cmp(&a.title, &b.title))
        });
        Ok(v)
    }

    /// Decode leftover URL escapes ("Pixar%27s") in comic and series titles. Cheap when nothing matches.
    pub fn repair_escaped_titles(&self) {
        let fix = |table: &str, col: &str| {
            let sql = format!("SELECT id, {col} FROM {table} WHERE {col} LIKE '%\\%__%' ESCAPE '\\'");
            let rows: Vec<(i64, String)> = match self.0.prepare(&sql) {
                Ok(mut st) => st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map(|r| r.filter_map(Result::ok).collect()).unwrap_or_default(),
                Err(_) => vec![],
            };
            for (id, text) in rows {
                let decoded = crate::sources::percent_decode(&text);
                if decoded != text {
                    let _ = self.0.execute(&format!("UPDATE {table} SET {col}=? WHERE id=?"), params![decoded, id]);
                }
            }
        };
        fix("comics", "title");
        fix("series", "title");
    }

    pub fn has_path(&self, path: &str) -> bool {
        self.0.query_row("SELECT 1 FROM comics WHERE path=?", [path], |_| Ok(())).optional().ok().flatten().is_some()
    }

    /// Find a series by source URL (downloads) or, for local imports, by title among local series.
    pub fn upsert_series(&self, s: &SeriesMeta) -> rusqlite::Result<i64> {
        let existing: Option<i64> = if s.source_url.is_empty() {
            self.0
                .query_row("SELECT id FROM series WHERE source_url IS NULL AND title=? COLLATE NOCASE", [&s.title], |r| r.get(0))
                .optional()?
        } else {
            self.0.query_row("SELECT id FROM series WHERE source_url=?", [&s.source_url], |r| r.get(0)).optional()?
        };
        let url = (!s.source_url.is_empty()).then_some(&s.source_url);
        let source = (!s.source.is_empty()).then_some(&s.source);
        if let Some(id) = existing {
            // Only fill blanks: never clobber metadata the user edited.
            self.0.execute(
                "UPDATE series SET
                    publisher = CASE WHEN publisher='' THEN ?2 ELSE publisher END,
                    year = CASE WHEN year='' THEN ?3 ELSE year END,
                    description = CASE WHEN description='' THEN ?4 ELSE description END,
                    genres = CASE WHEN genres='' THEN ?5 ELSE genres END,
                    cover = CASE WHEN cover='' THEN ?6 ELSE cover END
                 WHERE id=?1",
                params![id, s.publisher, s.year, s.description, s.genres, s.cover],
            )?;
            return Ok(id);
        }
        self.0.execute(
            "INSERT INTO series(title, source, source_url, publisher, year, description, genres, cover) VALUES (?,?,?,?,?,?,?,?)",
            params![s.title, source, url, s.publisher, s.year, s.description, s.genres, s.cover],
        )?;
        Ok(self.0.last_insert_rowid())
    }

    pub fn add_comic(&self, series_id: Option<i64>, info: &ComicInfo, path: &str, format: &str, chapter_id: Option<&str>) -> rusqlite::Result<i64> {
        self.0.execute(
            "INSERT INTO comics(series_id, number, title, path, format, page_count, added, source_chapter_id, writer, penciller, summary)
             VALUES (?,?,?,?,?,?,?,?,?,?,?)",
            params![series_id, info.number, info.title, path, format, info.page_count as i64, now(), chapter_id, info.writer, info.penciller, info.summary],
        )?;
        Ok(self.0.last_insert_rowid())
    }

    pub fn set_progress(&self, id: i64, page: usize, read: bool) {
        let _ = self.0.execute(
            "UPDATE comics SET last_page=?2, read = MAX(read, ?3), read_at=?4 WHERE id=?1",
            params![id, page as i64, read, now()],
        );
    }

    pub fn set_read(&self, id: i64, read: bool) {
        let _ = self.0.execute(
            "UPDATE comics SET read=?2, last_page = CASE WHEN ?2 THEN last_page ELSE 0 END, read_at=?3 WHERE id=?1",
            params![id, read, now()],
        );
    }

    pub fn set_page_count(&self, id: i64, n: usize) {
        let _ = self.0.execute("UPDATE comics SET page_count=? WHERE id=?", params![n as i64, id]);
    }

    /// Save edited metadata. Series fields go to the comic's series (created/renamed as needed).
    pub fn update_comic(&self, c: &Comic) -> rusqlite::Result<()> {
        let series_id = if c.series.trim().is_empty() {
            None
        } else {
            match c.series_id {
                Some(id) => {
                    self.0.execute(
                        "UPDATE series SET title=?2, publisher=?3, year=?4, genres=?5 WHERE id=?1",
                        params![id, c.series, c.publisher, c.year, c.genres],
                    )?;
                    Some(id)
                }
                None => Some(self.upsert_series(&SeriesMeta {
                    title: c.series.clone(),
                    publisher: c.publisher.clone(),
                    year: c.year.clone(),
                    genres: c.genres.clone(),
                    ..Default::default()
                })?),
            }
        };
        self.0.execute(
            "UPDATE comics SET series_id=?2, number=?3, title=?4, writer=?5, penciller=?6, summary=?7 WHERE id=?1",
            params![c.id, series_id, c.number, c.title, c.writer, c.penciller, c.summary],
        )?;
        Ok(())
    }

    pub fn remove_comic(&self, id: i64) {
        let _ = self.0.execute("DELETE FROM comics WHERE id=?", [id]);
        let _ = self.0.execute("DELETE FROM series WHERE id NOT IN (SELECT DISTINCT series_id FROM comics WHERE series_id IS NOT NULL)", []);
    }

    /// Library comic downloaded from a source issue (key "source:issue id"), if any.
    pub fn comic_by_source_key(&self, key: &str) -> Option<i64> {
        self.0.query_row("SELECT id FROM comics WHERE source_chapter_id=? LIMIT 1", [key], |r| r.get(0)).optional().ok().flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrating_v1_to_v2_keeps_comics() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(MIGRATIONS[0]).unwrap();
        conn.execute_batch("PRAGMA user_version = 1;
             INSERT INTO series(title) VALUES ('Saga');
             INSERT INTO comics(series_id, number, title, path, added) VALUES (1, '1', 'Saga #1', 'C:/saga1.cbz', 0);").unwrap();
        let db = Db::init(conn).unwrap();
        let c = &db.comics().unwrap()[0];
        assert_eq!((c.series.as_str(), c.metron_issue_id, c.series_metron_id), ("Saga", None, None));
        let v: i64 = db.0.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(v as usize, MIGRATIONS.len());
    }

    #[test]
    fn escaped_titles_are_repaired() {
        let db = Db::memory().unwrap();
        let info = ComicInfo { title: "Disney and Pixar%27s Cars".into(), ..Default::default() };
        let sid = db.upsert_series(&SeriesMeta { title: "Pixar%27s".into(), ..Default::default() }).unwrap();
        db.add_comic(Some(sid), &info, "C:/x.cbz", "cbz", None).unwrap();
        db.add_comic(None, &ComicInfo { title: "100% Pure".into(), ..Default::default() }, "C:/y.cbz", "cbz", None).unwrap();
        db.repair_escaped_titles();
        let titles: Vec<String> = db.comics().unwrap().into_iter().map(|c| c.title).collect();
        assert!(titles.contains(&"Disney and Pixar's Cars".to_string()));
        assert!(titles.contains(&"100% Pure".to_string()), "a lone % is left alone");
        assert_eq!(db.comics().unwrap().iter().find(|c| c.series_id == Some(sid)).unwrap().series, "Pixar's");
    }

    #[test]
    fn migrate_is_idempotent_and_versioned() {
        let path = std::env::temp_dir().join("comicreader_db_test.db");
        let _ = std::fs::remove_file(&path);
        drop(Db::open(&path).unwrap());
        let db = Db::open(&path).unwrap(); // second open runs no migrations
        let v: i64 = db.0.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(v as usize, MIGRATIONS.len());
    }

    #[test]
    fn progress_and_series_flow() {
        let db = Db::memory().unwrap();
        let meta = SeriesMeta { title: "Saga".into(), source_url: "https://x/1-saga.html".into(), ..Default::default() };
        let sid = db.upsert_series(&meta).unwrap();
        assert_eq!(db.upsert_series(&meta).unwrap(), sid);
        let info = ComicInfo { number: "2".into(), title: "Saga #2".into(), page_count: 20, ..Default::default() };
        let id = db.add_comic(Some(sid), &info, "C:/c/saga2.cbz", "cbz", Some("getcomics:77")).unwrap();
        db.set_progress(id, 19, true);
        db.set_progress(id, 3, false); // re-reading keeps it marked read
        let c = &db.comics().unwrap()[0];
        assert_eq!((c.series.as_str(), c.last_page, c.read), ("Saga", 3, true));
        assert_eq!(db.comic_by_source_key("getcomics:77"), Some(id));
        db.remove_comic(id);
        assert!(db.comics().unwrap().is_empty());
        let n: i64 = db.0.query_row("SELECT COUNT(*) FROM series", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
    }
}
