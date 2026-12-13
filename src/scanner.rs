use serde_json::Value;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader},
    path::Path,
    time::SystemTime,
};
#[link(name = "winsqlite3")]
extern "C" {
    fn sqlite3_open_v2(
        path: *const c_char,
        db: *mut *mut c_void,
        flags: c_int,
        vfs: *const c_char,
    ) -> c_int;
    fn sqlite3_close(db: *mut c_void) -> c_int;
    fn sqlite3_busy_timeout(db: *mut c_void, ms: c_int) -> c_int;
    fn sqlite3_prepare_v2(
        db: *mut c_void,
        sql: *const c_char,
        len: c_int,
        stmt: *mut *mut c_void,
        tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_step(stmt: *mut c_void) -> c_int;
    fn sqlite3_column_text(stmt: *mut c_void, col: c_int) -> *const u8;
    fn sqlite3_finalize(stmt: *mut c_void) -> c_int;
    fn sqlite3_bind_text(
        stmt: *mut c_void,
        i: c_int,
        text: *const c_char,
        len: c_int,
        destructor: isize,
    ) -> c_int;
    fn sqlite3_reset(stmt: *mut c_void) -> c_int;
}
fn database_names(home: &Path, threads: &[Value]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let path = std::fs::read_dir(home)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let version = name
                .strip_prefix("state_")?
                .strip_suffix(".sqlite")?
                .parse::<u64>()
                .ok()?;
            Some((version, e.path()))
        })
        .max_by_key(|v| v.0)
        .map(|v| v.1);
    let Some(path) = path.and_then(|p| CString::new(p.to_string_lossy().as_bytes()).ok()) else {
        return out;
    };
    unsafe {
        let mut db = std::ptr::null_mut();
        let opened = sqlite3_open_v2(path.as_ptr(), &mut db, 1, std::ptr::null());
        if opened != 0 {
            if !db.is_null() {
                sqlite3_close(db);
            }
            return out;
        }
        sqlite3_busy_timeout(db, 500);
        let mut stmt = std::ptr::null_mut();
        for query in [
            "SELECT id, COALESCE(NULLIF(name,''),NULLIF(title,'')) FROM threads WHERE id=?1\0",
            "SELECT id, NULLIF(title,'') FROM threads WHERE id=?1\0",
        ] {
            if sqlite3_prepare_v2(db, query.as_ptr() as _, -1, &mut stmt, std::ptr::null_mut()) == 0
            {
                break;
            }
            if !stmt.is_null() {
                sqlite3_finalize(stmt);
                stmt = std::ptr::null_mut();
            }
        }
        if !stmt.is_null() {
            for thread in threads {
                if let Some(id) = thread["id"].as_str().and_then(|v| CString::new(v).ok()) {
                    sqlite3_bind_text(stmt, 1, id.as_ptr(), -1, -1);
                    if sqlite3_step(stmt) == 100 {
                        let id = sqlite3_column_text(stmt, 0);
                        let name = sqlite3_column_text(stmt, 1);
                        if !id.is_null() && !name.is_null() {
                            out.insert(
                                CStr::from_ptr(id as _).to_string_lossy().into_owned(),
                                CStr::from_ptr(name as _).to_string_lossy().into_owned(),
                            );
                        }
                    }
                    sqlite3_reset(stmt);
                }
            }
            sqlite3_finalize(stmt);
        }
        sqlite3_close(db);
    }
    out
}
type ScanLine = (String, String, String, String);
pub(crate) struct Scan {
    pub(crate) lines: Vec<ScanLine>,
    pub(crate) error: Option<String>,
}
pub(crate) fn scan() -> Scan {
    match read_sessions() {
        Ok(lines) => Scan { lines, error: None },
        Err(error) => Scan {
            lines: Vec::new(),
            error: Some(error),
        },
    }
}
fn status(thread: &Value) -> &'static str {
    let state = &thread["status"];
    let flags = state["activeFlags"].as_array();
    let has_flag = |f: &str| flags.is_some_and(|v| v.iter().any(|v| v == f));
    if has_flag("waitingOnApproval") {
        "REVIEW_REQUEST"
    } else if has_flag("waitingOnUserInput") {
        "INPUT_REQUEST"
    } else if thread["question_state"] == "possible" {
        "POSSIBLE_QUESTION"
    } else if thread["question_state"] != "clear" {
        match state["type"].as_str() {
            Some("idle") => "IDLE_INPUT_UNKNOWN",
            Some("active") => "ACTIVE_INPUT_UNKNOWN",
            _ => "INPUT_UNKNOWN",
        }
    } else {
        match state["type"].as_str() {
            Some("idle") => "IDLE",
            Some("active") => "ACTIVE",
            _ => "UNKNOWN",
        }
    }
}

fn read_sessions() -> Result<Vec<ScanLine>, String> {
    let threads = crate::live::threads(true)?;
    let home = crate::live::home()?;
    let mut names = database_names(&home, &threads);
    if let Ok(file) = std::fs::File::open(home.join("session_index.jsonl")) {
        for line in BufReader::new(file).lines().map_while(Result::ok) {
            if let Ok(value) = serde_json::from_str::<Value>(line.trim_start_matches('\u{feff}')) {
                if let (Some(id), Some(name)) =
                    (value["id"].as_str(), value["thread_name"].as_str())
                {
                    if !name.is_empty() {
                        names.insert(id.to_owned(), name.to_owned());
                    }
                }
            }
        }
    }
    let mut lines: Vec<ScanLine> = Vec::new();
    for thread in &threads {
        let Some(id) = thread["id"].as_str() else {
            continue;
        };
        if thread["sessionId"].as_str().is_some_and(|v| v != id) {
            continue;
        }
        let status = status(thread);
        let age = thread["path"]
            .as_str()
            .and_then(|p| std::fs::metadata(p).ok())
            .and_then(|m| m.modified().ok())
            .map(|t| {
                format!(
                    "{}m",
                    SystemTime::now()
                        .duration_since(t)
                        .unwrap_or_default()
                        .as_secs()
                        / 60
                )
            })
            .unwrap_or_else(|| "?".into());
        let name = thread["name"]
            .as_str()
            .filter(|v| !v.is_empty())
            .or_else(|| names.get(id).map(String::as_str))
            .unwrap_or("(untitled)");
        let name: String = name
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(100)
            .collect();
        let cwd = thread["cwd"].as_str().unwrap_or("?");
        let project = Path::new(cwd)
            .file_name()
            .and_then(|v| v.to_str())
            .unwrap_or("?");
        lines.push((status.into(), format!("{name} [{project}]"), id.into(), age));
    }
    lines.sort_by_key(|line| {
        (
            !matches!(
                line.0.as_str(),
                "REVIEW_REQUEST" | "INPUT_REQUEST" | "POSSIBLE_QUESTION"
            ),
            line.3.clone(),
        )
    });
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::status;
    use serde_json::json;
    #[test]
    fn status_prioritizes_server_requests_and_preserves_uncertainty() {
        for (state, flags, question, expected) in [
            (
                "active",
                vec!["waitingOnApproval", "waitingOnUserInput"],
                "possible",
                "REVIEW_REQUEST",
            ),
            (
                "active",
                vec!["waitingOnUserInput"],
                "possible",
                "INPUT_REQUEST",
            ),
            ("active", vec![], "possible", "POSSIBLE_QUESTION"),
            ("idle", vec![], "unknown", "IDLE_INPUT_UNKNOWN"),
            ("active", vec![], "unknown", "ACTIVE_INPUT_UNKNOWN"),
            ("other", vec![], "unknown", "INPUT_UNKNOWN"),
            ("idle", vec![], "clear", "IDLE"),
            ("active", vec![], "clear", "ACTIVE"),
            ("other", vec![], "clear", "UNKNOWN"),
        ] {
            assert_eq!(
                status(
                    &json!({"status":{"type":state,"activeFlags":flags},"question_state":question})
                ),
                expected
            );
        }
    }
}
