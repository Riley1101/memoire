//! The library index: every writing split into passages and kept in SQLite's
//! full-text search (FTS5, BM25 ranking), so the companion can recall what the
//! writer wrote elsewhere. It lives in `~/.memorie/ai.db` and can always be
//! rebuilt from the files: a sync re-reads only writings whose modified time
//! moved and forgets the ones that are gone, and a damaged file is thrown away
//! and begun again.
//!
//! A passage never spans two sections: each heading starts one, and a long
//! section is cut between paragraphs near `PASSAGE_LIMIT` bytes, or between
//! lines at `PASSAGE_MOST` where there are no blank ones. Front matter is
//! skipped. Search is by keyword for now; meaning-based search can join it
//! later as a vector table beside this one.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use memoire_core::library::discover_files;
use memoire_core::name;
use rusqlite::{Connection, ErrorCode, params};

use crate::error::AiError;
use crate::event::Passage;

const PASSAGE_LIMIT: usize = 1_000;
const PASSAGE_MOST: usize = 4_000;
const QUERY_WORDS: usize = 32;
const SCHEMA_VERSION: i64 = 2;

pub struct Index {
    conn: Mutex<Connection>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SyncStats {
    pub read: usize,
    pub removed: usize,
}

impl Index {
    pub fn open(path: &Path) -> Result<Self, AiError> {
        match Self::open_file(path) {
            Err(AiError::Index(error)) if is_damaged(&error) => {
                for end in ["", "-wal", "-shm"] {
                    let mut file = path.as_os_str().to_owned();
                    file.push(end);
                    let _ = std::fs::remove_file(file);
                }
                Self::open_file(path)
            }
            opened => opened,
        }
    }

    fn open_file(path: &Path) -> Result<Self, AiError> {
        let conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")?;
        Self::with(conn)
    }

    pub fn in_memory() -> Result<Self, AiError> {
        Self::with(Connection::open_in_memory()?)
    }

    pub fn default_path() -> Option<PathBuf> {
        memoire_core::paths::config_path()
            .ok()
            .and_then(|config| Some(config.parent()?.join("ai.db")))
    }

    fn with(conn: Connection) -> Result<Self, AiError> {
        let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version != SCHEMA_VERSION {
            conn.execute_batch(
                "DROP TABLE IF EXISTS writings;
                 DROP TABLE IF EXISTS passages;",
            )?;
        }
        conn.execute_batch(&format!(
            "CREATE TABLE IF NOT EXISTS writings (
                 name TEXT PRIMARY KEY,
                 modified INTEGER NOT NULL
             );
             CREATE VIRTUAL TABLE IF NOT EXISTS passages USING fts5(
                 name UNINDEXED,
                 section UNINDEXED,
                 start_line UNINDEXED,
                 end_line UNINDEXED,
                 text,
                 tokenize = 'porter unicode61'
             );
             PRAGMA user_version = {SCHEMA_VERSION};"
        ))?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn sync_dir(&self, content_dir: &Path) -> Result<SyncStats, AiError> {
        let mut files = discover_files(content_dir).map_err(|e| AiError::Agent(e.to_string()))?;
        files.retain(|file| !memoire_core::codex::is_book_name(&file.name));
        let known = self.known()?;
        let mut stats = SyncStats::default();
        for file in &files {
            if known.get(&file.name) == Some(&file.last_modified) {
                continue;
            }
            let Ok(text) = memoire_core::disk::read_to_string(&file.path) else {
                continue;
            };
            self.put(&file.name, file.last_modified, &text)?;
            stats.read += 1;
        }
        let present: HashSet<&str> = files.iter().map(|file| file.name.as_str()).collect();
        for name in known.keys().filter(|name| !present.contains(name.as_str())) {
            self.remove(name)?;
            stats.removed += 1;
        }
        Ok(stats)
    }

    fn known(&self) -> Result<HashMap<String, u64>, AiError> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT name, modified FROM writings")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        let mut known = HashMap::new();
        for row in rows {
            let (name, modified) = row?;
            known.insert(name, u64::try_from(modified).unwrap_or_default());
        }
        Ok(known)
    }

    pub fn put(&self, name: &str, modified: u64, text: &str) -> Result<(), AiError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        if tx.execute("DELETE FROM writings WHERE name = ?1", params![name])? > 0 {
            tx.execute("DELETE FROM passages WHERE name = ?1", params![name])?;
        }
        for p in split(text) {
            tx.execute(
                "INSERT INTO passages (name, section, start_line, end_line, text)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    name,
                    p.section,
                    line(p.start_line),
                    line(p.end_line),
                    p.text
                ],
            )?;
        }
        tx.execute(
            "INSERT INTO writings (name, modified) VALUES (?1, ?2)",
            params![name, i64::try_from(modified).unwrap_or(i64::MAX)],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn remove(&self, name: &str) -> Result<(), AiError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM passages WHERE name = ?1", params![name])?;
        tx.execute("DELETE FROM writings WHERE name = ?1", params![name])?;
        tx.commit()?;
        Ok(())
    }

    pub fn search(
        &self,
        query: &str,
        limit: usize,
        binder: Option<&str>,
    ) -> Result<Vec<Passage>, AiError> {
        let Some(matcher) = fts_query(query) else {
            return Ok(Vec::new());
        };
        let prefix = binder.map(|b| format!("{}/", b.trim_end_matches('/')));
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT name, section, start_line, end_line, text FROM passages
             WHERE passages MATCH ?1 AND (?2 IS NULL OR substr(name, 1, length(?2)) = ?2)
             ORDER BY bm25(passages) LIMIT ?3",
        )?;
        let rows = stmt.query_map(
            params![matcher, prefix, i64::try_from(limit).unwrap_or(i64::MAX)],
            |row| {
                Ok(Passage {
                    title: name::title(&row.get::<_, String>(0)?).to_string(),
                    writing: row.get(0)?,
                    section: row.get(1)?,
                    start_line: usize::try_from(row.get::<_, i64>(2)?).unwrap_or_default(),
                    end_line: usize::try_from(row.get::<_, i64>(3)?).unwrap_or_default(),
                    text: cut(row.get(4)?),
                })
            },
        )?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

fn cut(mut text: String) -> String {
    if text.len() > PASSAGE_MOST {
        text.truncate(text.floor_char_boundary(PASSAGE_MOST));
        text.push('…');
    }
    text
}

fn line(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn is_damaged(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)
    )
}

fn fts_query(query: &str) -> Option<String> {
    let words: Vec<String> = query
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|w| w.chars().count() > 1)
        .take(QUERY_WORDS)
        .map(|w| format!("\"{}\"", w.replace('"', "")))
        .collect();
    (!words.is_empty()).then(|| words.join(" OR "))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Piece {
    section: String,
    start_line: usize,
    end_line: usize,
    text: String,
}

fn split(text: &str) -> Vec<Piece> {
    let lines: Vec<&str> = text.lines().collect();
    let mut start = 0;
    if lines.first().is_some_and(|l| l.trim() == "---")
        && let Some(end) = lines.iter().skip(1).position(|l| l.trim() == "---")
    {
        start = end + 2;
    }

    let mut pieces = Vec::new();
    let mut headings: Vec<(usize, String)> = Vec::new();
    let mut buf = String::new();
    let mut buf_start = 0;
    let mut last = 0;
    let flush = |buf: &mut String,
                 from: usize,
                 to: usize,
                 headings: &[(usize, String)],
                 pieces: &mut Vec<Piece>| {
        if buf.trim().is_empty() {
            buf.clear();
            return;
        }
        pieces.push(Piece {
            section: headings
                .iter()
                .map(|(_, h)| h.as_str())
                .collect::<Vec<_>>()
                .join(" › "),
            start_line: from + 1,
            end_line: to + 1,
            text: buf.trim().to_string(),
        });
        buf.clear();
    };

    for (i, line) in lines.iter().enumerate().skip(start) {
        let trimmed = line.trim_start();
        let level = trimmed.chars().take_while(|&c| c == '#').count();
        if (1..=6).contains(&level) && trimmed[level..].starts_with(' ') {
            flush(&mut buf, buf_start, last, &headings, &mut pieces);
            headings.retain(|(l, _)| *l < level);
            headings.push((level, trimmed[level..].trim().to_string()));
            continue;
        }
        if line.trim().is_empty() && buf.len() >= PASSAGE_LIMIT {
            flush(&mut buf, buf_start, last, &headings, &mut pieces);
            continue;
        }
        if buf.len() + line.len() > PASSAGE_MOST {
            flush(&mut buf, buf_start, last, &headings, &mut pieces);
        }
        if buf.is_empty() {
            if line.trim().is_empty() {
                continue;
            }
            buf_start = i;
        } else {
            buf.push('\n');
        }
        buf.push_str(line);
        last = i;
    }
    flush(&mut buf, buf_start, last, &headings, &mut pieces);
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_by_heading_and_skips_front_matter() {
        let text = "---\ntitle: One\n---\n# Part One\nThe map moved.\n\n## The Turning\nIlse woke.";
        let pieces = split(text);
        assert_eq!(pieces.len(), 2);
        assert_eq!(pieces[0].section, "Part One");
        assert_eq!(pieces[0].text, "The map moved.");
        assert_eq!(pieces[0].start_line, 5);
        assert_eq!(pieces[1].section, "Part One › The Turning");
        assert_eq!(pieces[1].text, "Ilse woke.");
    }

    #[test]
    fn long_sections_split_between_paragraphs() {
        let para = "word ".repeat(150);
        let text = format!("{para}\n\n{para}\n\n{para}");
        let pieces = split(&text);
        assert!(pieces.len() >= 2);
        assert!(pieces.iter().all(|p| !p.text.contains("\n\n\n")));
    }

    #[test]
    fn a_writing_without_blank_lines_is_still_split_and_one_long_line_is_cut() {
        let lines = "a short line of verse\n".repeat(2_000);
        let pieces = split(&lines);
        assert!(pieces.len() > 5);
        assert!(pieces.iter().all(|p| p.text.len() <= PASSAGE_MOST));
        let index = Index::in_memory().unwrap();
        index.put("A.md", 1, &"gulls é ".repeat(20_000)).unwrap();
        let found = index.search("gulls", 5, None).unwrap();
        assert!(found[0].text.len() <= PASSAGE_MOST + '…'.len_utf8());
    }

    #[test]
    fn finds_by_keyword_and_binder() {
        let index = Index::in_memory().unwrap();
        index
            .put(
                "Salt Atlas/One.md",
                1,
                "# One\nThe lighthouse keeper counted gulls.",
            )
            .unwrap();
        index
            .put("Other/Two.md", 1, "# Two\nA lighthouse far away.")
            .unwrap();
        let all = index.search("lighthouse", 10, None).unwrap();
        assert_eq!(all.len(), 2);
        let one = index.search("lighthouses", 10, Some("Salt Atlas")).unwrap();
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].title, "One");
        assert_eq!(one[0].section, "One");
    }

    #[test]
    fn a_binder_is_matched_by_its_exact_name() {
        let index = Index::in_memory().unwrap();
        for name in ["Act_ One/A.md", "Acts One/B.md", "act_ one/C.md"] {
            index.put(name, 1, "A lighthouse.").unwrap();
        }
        let found = index.search("lighthouse", 10, Some("Act_ One")).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].writing, "Act_ One/A.md");
    }

    #[test]
    fn put_replaces_and_remove_forgets() {
        let index = Index::in_memory().unwrap();
        index.put("A.md", 1, "gulls").unwrap();
        index.put("A.md", 2, "terns").unwrap();
        assert!(index.search("gulls", 5, None).unwrap().is_empty());
        assert_eq!(index.search("terns", 5, None).unwrap().len(), 1);
        index.remove("A.md").unwrap();
        assert!(index.search("terns", 5, None).unwrap().is_empty());
    }

    #[test]
    fn sync_reads_changed_files_only() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("One.md"), "The harbour at dawn.").unwrap();
        let index = Index::in_memory().unwrap();
        assert_eq!(index.sync_dir(dir.path()).unwrap().read, 1);
        assert_eq!(index.sync_dir(dir.path()).unwrap().read, 0);
        std::fs::remove_file(dir.path().join("One.md")).unwrap();
        assert_eq!(index.sync_dir(dir.path()).unwrap().removed, 1);
    }

    #[test]
    fn a_damaged_index_is_begun_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ai.db");
        std::fs::write(&path, "not a database ".repeat(100)).unwrap();
        let index = Index::open(&path).unwrap();
        index.put("A.md", 1, "gulls").unwrap();
        drop(index);
        let index = Index::open(&path).unwrap();
        assert_eq!(index.search("gulls", 5, None).unwrap().len(), 1);
    }

    #[test]
    fn odd_queries_are_safe() {
        let index = Index::in_memory().unwrap();
        index.put("A.md", 1, "quote \"marks\" here").unwrap();
        assert!(index.search("\"", 5, None).unwrap().is_empty());
        assert_eq!(index.search("marks\" OR NEAR(", 5, None).unwrap().len(), 1);
    }
}
