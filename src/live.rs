use serde_json::{json, Value};
use std::{
    collections::HashSet,
    net::TcpStream,
    os::windows::io::FromRawSocket,
    path::PathBuf,
    sync::OnceLock,
    time::{Duration, Instant},
};
use tungstenite::{client::client_with_config, protocol::WebSocketConfig, Message, WebSocket};

#[link(name = "ws2_32")]
extern "system" {
    fn WSAStartup(version: u16, data: *mut u8) -> i32;
    fn socket(family: i32, kind: i32, protocol: i32) -> usize;
    fn connect(socket: usize, address: *const u8, length: i32) -> i32;
    fn closesocket(socket: usize) -> i32;
}

pub(crate) fn home() -> Result<PathBuf, String> {
    std::env::var_os("CODEX_HOME")
        .filter(|x| !x.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join(".codex")))
        .ok_or_else(|| "Codex home is unavailable".into())
}

struct Client {
    ws: WebSocket<TcpStream>,
    id: u64,
    deadline: Instant,
}
impl Client {
    fn open() -> Result<Self, String> {
        static STARTED: OnceLock<bool> = OnceLock::new();
        if !*STARTED.get_or_init(|| {
            let mut data = [0u8; 512];
            unsafe { WSAStartup(0x202, data.as_mut_ptr()) == 0 }
        }) {
            return Err("Windows socket initialization failed".into());
        }
        let path = home()?
            .join("app-server-control")
            .join("app-server-control.sock");
        let path = path.to_str().ok_or("Invalid Codex socket path")?.as_bytes();
        if path.len() >= 108 {
            return Err("Codex control socket path is too long".into());
        }
        let sock = unsafe { socket(1, 1, 0) };
        if sock == usize::MAX {
            return Err("Could not create local socket".into());
        }
        let mut addr = vec![1u8, 0];
        addr.extend_from_slice(path);
        addr.push(0);
        if unsafe { connect(sock, addr.as_ptr(), addr.len() as i32) } != 0 {
            unsafe {
                closesocket(sock);
            }
            return Err("Could not connect to Codex control socket".into());
        }
        let stream = unsafe { TcpStream::from_raw_socket(sock as _) };
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .map_err(|e| e.to_string())?;
        stream
            .set_write_timeout(Some(Duration::from_secs(2)))
            .map_err(|e| e.to_string())?;
        let config = WebSocketConfig::default()
            .max_message_size(Some(2 * 1024 * 1024))
            .max_frame_size(Some(2 * 1024 * 1024));
        let (ws, _) = client_with_config("ws://localhost/", stream, Some(config))
            .map_err(|e| format!("Codex WebSocket handshake failed: {e}"))?;
        let mut client = Self {
            ws,
            id: 0,
            deadline: Instant::now() + Duration::from_secs(8),
        };
        client.call("initialize", json!({"clientInfo":{"name":"codex-session-tray","title":"Codex Session Tray","version":env!("CARGO_PKG_VERSION")}}))?;
        client
            .ws
            .send(Message::Text(
                json!({"method":"initialized","params":{}})
                    .to_string()
                    .into(),
            ))
            .map_err(|e| e.to_string())?;
        Ok(client)
    }
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.id += 1;
        let id = self.id;
        self.ws
            .send(Message::Text(
                json!({"id":id,"method":method,"params":params})
                    .to_string()
                    .into(),
            ))
            .map_err(|e| e.to_string())?;
        for _ in 0..1000 {
            if Instant::now() >= self.deadline {
                return Err("Codex status scan timed out".into());
            }
            let msg = self
                .ws
                .read()
                .map_err(|e| format!("Codex status read failed: {e}"))?;
            if let Message::Text(text) = msg {
                let value: Value =
                    serde_json::from_str(&text).map_err(|_| "Invalid Codex response")?;
                if value.get("id").and_then(Value::as_u64) == Some(id) {
                    return value
                        .get("result")
                        .filter(|r| r.is_object())
                        .cloned()
                        .ok_or_else(|| "Codex rejected a read-only status request".into());
                }
            }
        }
        Err("Codex status response missing".into())
    }
}

fn reply_ids(item: &Value) -> Result<Option<HashSet<(String, usize)>>, String> {
    let content = item["content"]
        .as_array()
        .ok_or("Invalid user-message history")?;
    let text: String = content
        .iter()
        .filter(|v| v["type"] == "text")
        .filter_map(|v| v["text"].as_str())
        .collect();
    let text = text.trim();
    let open = "<send_user_message_question_reply>";
    let close = "</send_user_message_question_reply>";
    if !text.contains(open) && !text.contains(close) {
        return Ok(None);
    }
    let body = text
        .strip_prefix(open)
        .and_then(|v| v.strip_suffix(close))
        .ok_or("Ambiguous question reply")?;
    let parsed: Value = serde_json::from_str(body).map_err(|_| "Invalid question reply")?;
    let entries = match parsed {
        Value::Array(v) if !v.is_empty() => v,
        Value::Object(_) => vec![parsed],
        _ => return Err("Invalid question reply".into()),
    };
    let mut answered = HashSet::new();
    for entry in entries {
        let identity: Value = serde_json::from_str(
            entry["questionItemId"]
                .as_str()
                .ok_or("Invalid question identity")?,
        )
        .map_err(|_| "Invalid question identity")?;
        let parts = identity
            .as_array()
            .filter(|v| v.len() == 3 && v[0] == "request_user_input_async")
            .ok_or("Invalid question identity")?;
        let id = parts[1]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("Invalid question identity")?;
        let index = parts[2]
            .as_u64()
            .and_then(|v| usize::try_from(v).ok())
            .ok_or("Invalid question identity")?;
        answered.insert((id.to_owned(), index));
    }
    Ok(Some(answered))
}

fn inspect_question_items(
    items: &[Value],
    answered: &mut HashSet<(String, usize)>,
    completed_turns: &mut HashSet<String>,
) -> Result<Option<&'static str>, String> {
    for envelope in items {
        let item = envelope
            .get("item")
            .filter(|v| v.is_object())
            .ok_or("Invalid question history item")?;
        match item["type"].as_str() {
            Some("userMessage") => match reply_ids(item)? {
                Some(ids) => answered.extend(ids),
                None => return Ok(Some("clear")),
            },
            Some("agentMessage") if item["delivery"] == "async" => {
                if envelope["turnId"]
                    .as_str()
                    .is_some_and(|turn| completed_turns.contains(turn))
                {
                    continue;
                }
                let id = item["id"]
                    .as_str()
                    .filter(|v| !v.is_empty())
                    .ok_or("Invalid asynchronous question")?;
                let questions = item["questions"]
                    .as_array()
                    .filter(|v| !v.is_empty() && v.iter().all(Value::is_object))
                    .ok_or("Invalid asynchronous question")?;
                if (0..questions.len()).any(|i| !answered.contains(&(id.to_owned(), i))) {
                    return Ok(Some("possible"));
                }
            }
            Some("agentMessage") if item["phase"] == "final_answer" => {
                if let Some(turn) = envelope["turnId"].as_str().filter(|turn| !turn.is_empty()) {
                    completed_turns.insert(turn.to_owned());
                }
            }
            _ => (),
        }
    }
    Ok(None)
}

fn question_state(client: &mut Client, sid: &str) -> Result<&'static str, String> {
    let mut cursor = Value::Null;
    let mut seen = HashSet::new();
    let mut answered = HashSet::new();
    let mut completed_turns = HashSet::new();
    let mut total = 0;
    while total < 500 {
        let limit = 100.min(500 - total);
        let page = client.call(
            "thread/items/list",
            json!({"threadId":sid,"sortDirection":"desc","limit":limit,"cursor":cursor}),
        )?;
        let items = page["data"]
            .as_array()
            .filter(|a| a.len() <= limit)
            .ok_or("Invalid question history")?;
        total += items.len();
        if let Some(state) = inspect_question_items(items, &mut answered, &mut completed_turns)? {
            return Ok(state);
        }
        cursor = page.get("nextCursor").cloned().unwrap_or(Value::Null);
        if cursor.is_null() {
            return Ok("clear");
        }
        let next = cursor
            .as_str()
            .filter(|v| !v.is_empty())
            .ok_or("Invalid question history cursor")?;
        if !seen.insert(next.to_owned()) {
            return Err("Invalid question history cursor".into());
        }
    }
    Ok("unknown")
}

pub(crate) fn threads(include_questions: bool) -> Result<Vec<Value>, String> {
    let mut client = Client::open()?;
    let mut ids = Vec::new();
    let mut cursor = Value::Null;
    let mut seen = HashSet::new();
    loop {
        let page = client.call("thread/loaded/list", json!({"cursor":cursor,"limit":100}))?;
        for id in page["data"]
            .as_array()
            .ok_or("Invalid loaded session list")?
        {
            ids.push(id.as_str().ok_or("Invalid loaded session ID")?.to_owned());
        }
        if ids.len() > 500 {
            return Err("Too many loaded sessions".into());
        }
        cursor = page.get("nextCursor").cloned().unwrap_or(Value::Null);
        if cursor.is_null() {
            break;
        }
        let next = cursor.as_str().ok_or("Invalid loaded session cursor")?;
        if !seen.insert(next.to_owned()) {
            return Err("Invalid loaded session cursor".into());
        }
    }
    let mut threads = Vec::new();
    for id in ids {
        let result = client.call("thread/read", json!({"threadId":id,"includeTurns":false}))?;
        let mut thread = result
            .get("thread")
            .filter(|t| t["id"] == id && t["status"].is_object())
            .cloned()
            .ok_or("Invalid loaded session status")?;
        thread["question_state"] = json!("unknown");
        threads.push(thread);
    }
    if include_questions {
        for thread in &mut threads {
            if thread["sessionId"]
                .as_str()
                .is_some_and(|s| s != thread["id"].as_str().unwrap_or(""))
            {
                continue;
            }
            let flags = thread["status"]["activeFlags"].as_array();
            if flags.is_some_and(|f| {
                f.iter()
                    .any(|v| v == "waitingOnApproval" || v == "waitingOnUserInput")
            }) {
                continue;
            }
            match question_state(&mut client, thread["id"].as_str().unwrap_or("")) {
                Ok(state) => thread["question_state"] = json!(state),
                Err(_) => break,
            }
        }
    }
    Ok(threads)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recognizes_multiple_answers_and_rejects_ambiguous_replies() {
        let item = json!({"type":"userMessage","content":[{"type":"text","text":"<send_user_message_question_reply>[{\"questionItemId\":\"[\\\"request_user_input_async\\\",\\\"call-1\\\",0]\"},{\"questionItemId\":\"[\\\"request_user_input_async\\\",\\\"call-1\\\",1]\"}]</send_user_message_question_reply>"}]});
        let ids = reply_ids(&item).unwrap().unwrap();
        assert!(ids.contains(&("call-1".into(), 0)) && ids.contains(&("call-1".into(), 1)));
        let ordinary = json!({"content":[{"type":"text","text":"hello"}]});
        assert!(reply_ids(&ordinary).unwrap().is_none());
        let malformed =
            json!({"content":[{"type":"text","text":"<send_user_message_question_reply>bad"}]});
        assert!(reply_ids(&malformed).is_err());
    }

    #[test]
    fn newest_first_history_keeps_unanswered_questions_and_clears_answered_ones() {
        let question =
            json!({"item":{"type":"agentMessage","delivery":"async","id":"q","questions":[{},{}]}});
        let reply = |i| json!({"item":{"type":"userMessage","content":[{"type":"text","text":format!("<send_user_message_question_reply>[{{\"questionItemId\":\"[\\\"request_user_input_async\\\",\\\"q\\\",{i}]\"}}]</send_user_message_question_reply>")}]}});
        let mut answered = HashSet::new();
        let mut completed = HashSet::new();
        assert_eq!(
            inspect_question_items(&[question.clone()], &mut answered, &mut completed).unwrap(),
            Some("possible")
        );
        answered.clear();
        assert_eq!(
            inspect_question_items(&[reply(0), question.clone()], &mut answered, &mut completed)
                .unwrap(),
            Some("possible")
        );
        answered.clear();
        assert_eq!(
            inspect_question_items(&[reply(1), reply(0)], &mut answered, &mut completed).unwrap(),
            None
        );
        assert_eq!(
            inspect_question_items(&[question], &mut answered, &mut completed).unwrap(),
            None
        );
        let ordinary =
            json!({"item":{"type":"userMessage","content":[{"type":"text","text":"next turn"}]}});
        assert_eq!(
            inspect_question_items(&[ordinary], &mut answered, &mut completed).unwrap(),
            Some("clear")
        );
        assert!(inspect_question_items(
            &[json!({"item":{"type":"agentMessage","delivery":"async","id":"bad","questions":[]}})],
            &mut answered,
            &mut completed
        )
        .is_err());
    }

    #[test]
    fn final_answer_clears_only_questions_from_its_own_turn_across_pages() {
        let final_answer = json!({"turnId":"finished","item":{"type":"agentMessage","phase":"final_answer","delivery":null}});
        let question = |turn| json!({"turnId":turn,"item":{"type":"agentMessage","delivery":"async","phase":"final_answer","id":"q","questions":[{}]}});
        let mut answered = HashSet::new();
        let mut completed = HashSet::new();
        assert_eq!(
            inspect_question_items(&[final_answer], &mut answered, &mut completed).unwrap(),
            None
        );
        assert_eq!(
            inspect_question_items(&[question("finished")], &mut answered, &mut completed).unwrap(),
            None
        );
        assert_eq!(
            inspect_question_items(&[question("running")], &mut answered, &mut completed).unwrap(),
            Some("possible")
        );
    }

    #[test]
    #[ignore = "requires a live Codex session with a completed async question"]
    fn live_completed_question_does_not_remain_pending() {
        let session = std::env::var("CODEX_TRAY_TEST_SESSION_ID").expect("session id");
        let question = std::env::var("CODEX_TRAY_TEST_FINISHED_QUESTION_ID").expect("question id");
        let mut client = Client::open().expect("connect to local app server");
        let page = client
            .call(
                "thread/items/list",
                json!({"threadId":session,"sortDirection":"desc","limit":100,"cursor":null}),
            )
            .expect("read real session history");
        let items = page["data"].as_array().expect("history items");
        let turn = items
            .iter()
            .find(|e| e["item"]["id"] == question)
            .and_then(|e| e["turnId"].as_str())
            .expect("question turn");
        let history: Vec<_> = items
            .iter()
            .filter(|e| e["turnId"] == turn)
            .cloned()
            .collect();
        assert!(
            history.iter().any(|e| e["item"]["type"] == "agentMessage"
                && e["item"]["delivery"] != "async"
                && e["item"]["phase"] == "final_answer"),
            "completed turn must have a final answer"
        );
        let result = inspect_question_items(&history, &mut HashSet::new(), &mut HashSet::new())
            .expect("valid real history");
        assert_ne!(
            result,
            Some("possible"),
            "completed question must not be reported pending"
        );
    }
}
