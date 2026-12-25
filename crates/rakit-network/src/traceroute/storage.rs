use super::{HistoryEntry, Snapshot};
use rakit_core::{DataDir, layout};

pub(super) fn save(data: &DataDir, result: &Snapshot) -> Result<i64, String> {
    require_write(data)?;
    result.validate_saved()?;
    let json = serde_json::to_string(result).map_err(|e| e.to_string())?;
    if json.len() > 65536 {
        return Err("Invalid saved traceroute result.".into());
    }
    let mut db = layout::open(data)?;
    let tx = db.transaction().map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO traceroute_results(result_json) VALUES (?1)",
        [json],
    )
    .map_err(|e| e.to_string())?;
    let id = tx.last_insert_rowid();
    tx.execute("DELETE FROM traceroute_results WHERE id NOT IN (SELECT id FROM traceroute_results ORDER BY id DESC LIMIT 100)", [])
        .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(id)
}

pub fn history(data: &DataDir) -> Result<Vec<HistoryEntry>, String> {
    let Some(db) = layout::open_read(data)? else {
        return Ok(vec![]);
    };
    let mut query = db.prepare(
        "SELECT id, completed_at, CASE WHEN length(CAST(result_json AS BLOB)) <= 65536 THEN result_json END,
                strftime('%Y-%m-%d %H:%M UTC', completed_at / 1000, 'unixepoch')
         FROM traceroute_results ORDER BY id DESC LIMIT 100"
    ).map_err(|e| e.to_string())?;
    let rows = query
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    rows.map(|row| {
        let (id, completed_at, json, completed_label) = row.map_err(|e| e.to_string())?;
        if id <= 0 || !(0..=8_640_000_000_000_000).contains(&completed_at) {
            return Err("Invalid saved traceroute result.".into());
        }
        let mut result: Snapshot =
            serde_json::from_str(&json).map_err(|_| "Invalid saved traceroute result.")?;
        result.validate_saved()?;
        result.history_id = Some(id);
        Ok(HistoryEntry {
            id,
            completed_at: completed_at as u64,
            completed_label: completed_label.unwrap_or_else(|| "—".into()),
            result,
        })
    })
    .collect()
}

pub fn remove_history(data: &DataDir, id: Option<i64>) -> Result<(), String> {
    require_write(data)?;
    if id.is_some_and(|id| id <= 0) {
        return Err("Invalid traceroute result ID.".into());
    }
    let db = layout::open(data)?;
    match id {
        Some(id) => db.execute("DELETE FROM traceroute_results WHERE id = ?1", [id]),
        None => db.execute("DELETE FROM traceroute_results", []),
    }
    .map(|_| ())
    .map_err(|e| e.to_string())
}

fn require_write(data: &DataDir) -> Result<(), String> {
    if !data.is_isolated() {
        return Err("This profile is read-only.".into());
    }
    Ok(())
}
