use rusqlite::Connection;
use serde::Serialize;
use std::path::PathBuf;

const MAX_ENTRIES: u32 = 100;

#[derive(Serialize, Clone, Debug)]
pub struct TranslationEntry {
    pub id: i64,
    pub source_text: String,
    pub translated_text: String,
    pub target_lang: String,
    pub source_lang: String,
    pub created_at: String,
}

pub fn db_path() -> PathBuf {
    dirs::config_dir()
        .expect("Could not determine config directory")
        .join("twomatch")
        .join("history.db")
}

pub fn init_db() -> Result<Connection, String> {
    let path = db_path();
    let dir = path.parent().unwrap();
    std::fs::create_dir_all(dir).map_err(|e| format!("Failed to create DB dir: {e}"))?;

    let conn = Connection::open(&path).map_err(|e| format!("Failed to open history DB: {e}"))?;

    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS translations (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            source_text TEXT NOT NULL,
            translated_text TEXT NOT NULL,
            target_lang TEXT NOT NULL,
            source_lang TEXT NOT NULL,
            created_at TEXT NOT NULL DEFAULT (datetime('now'))
        );",
    )
    .map_err(|e| format!("Failed to create translations table: {e}"))?;

    Ok(conn)
}

pub fn save_translation(
    conn: &Connection,
    source_text: &str,
    translated_text: &str,
    target_lang: &str,
    source_lang: &str,
) -> Result<(), String> {
    conn.execute(
        "INSERT INTO translations (source_text, translated_text, target_lang, source_lang) VALUES (?1, ?2, ?3, ?4)",
        rusqlite::params![source_text, translated_text, target_lang, source_lang],
    )
    .map_err(|e| format!("Failed to insert translation: {e}"))?;

    // Prune old entries beyond the limit
    conn.execute(
        "DELETE FROM translations WHERE id NOT IN (
            SELECT id FROM translations ORDER BY created_at DESC, id DESC LIMIT ?1
        )",
        rusqlite::params![MAX_ENTRIES],
    )
    .map_err(|e| format!("Failed to prune old translations: {e}"))?;

    Ok(())
}

pub fn get_translations(conn: &Connection) -> Result<Vec<TranslationEntry>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id, source_text, translated_text, target_lang, source_lang, created_at
             FROM translations
             ORDER BY created_at DESC, id DESC",
        )
        .map_err(|e| format!("Failed to prepare query: {e}"))?;

    let entries = stmt
        .query_map([], |row| {
            Ok(TranslationEntry {
                id: row.get(0)?,
                source_text: row.get(1)?,
                translated_text: row.get(2)?,
                target_lang: row.get(3)?,
                source_lang: row.get(4)?,
                created_at: row.get(5)?,
            })
        })
        .map_err(|e| format!("Failed to query translations: {e}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("Failed to read translation row: {e}"))?;

    Ok(entries)
}

pub fn clear_translations(conn: &Connection) -> Result<(), String> {
    conn.execute("DELETE FROM translations", [])
        .map_err(|e| format!("Failed to clear translations: {e}"))?;
    Ok(())
}
