use std::{
    collections::HashMap,
    ffi::c_void,
    mem::{size_of, zeroed},
    path::Path,
};

#[repr(C)]
struct Entry {
    size: u32,
    usage: u32,
    pid: u32,
    heap: usize,
    module: u32,
    threads: u32,
    parent: u32,
    priority: i32,
    flags: u32,
    name: [u16; 260],
}
#[repr(C)]
struct Basic {
    reserved1: usize,
    peb: usize,
    reserved2: [usize; 2],
    pid: usize,
    reserved3: usize,
}
#[link(name = "kernel32")]
extern "system" {
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> isize;
    fn Process32FirstW(snapshot: isize, entry: *mut Entry) -> i32;
    fn Process32NextW(snapshot: isize, entry: *mut Entry) -> i32;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
    fn ReadProcessMemory(
        process: isize,
        address: *const c_void,
        buffer: *mut c_void,
        len: usize,
        read: *mut usize,
    ) -> i32;
    fn CloseHandle(handle: isize) -> i32;
}
#[link(name = "ntdll")]
extern "system" {
    fn NtQueryInformationProcess(
        handle: isize,
        class: u32,
        info: *mut Basic,
        len: u32,
        returned: *mut u32,
    ) -> i32;
}
struct Handle(isize);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
fn normalized(path: &str) -> String {
    path.trim_end_matches(['\\', '/'])
        .replace('/', "\\")
        .to_lowercase()
}

fn details(pid: u32) -> Result<(String, String), String> {
    if size_of::<usize>() != 8 {
        return Err("64-bit Windows is required".into());
    }
    let raw = unsafe { OpenProcess(0x1010, 0, pid) };
    if raw == 0 {
        return Err("Could not inspect a Codex process".into());
    }
    let h = Handle(raw);
    let read = |address: usize, size: usize| -> Result<Vec<u8>, String> {
        let mut buf = vec![0; size];
        let mut count = 0;
        if unsafe { ReadProcessMemory(h.0, address as _, buf.as_mut_ptr() as _, size, &mut count) }
            == 0
            || count != size
        {
            return Err("Could not read a Codex process".into());
        }
        Ok(buf)
    };
    let pointer = |b: &[u8]| usize::from_le_bytes(b.try_into().unwrap());
    let mut info: Basic = unsafe { zeroed() };
    if unsafe {
        NtQueryInformationProcess(
            h.0,
            0,
            &mut info,
            size_of::<Basic>() as u32,
            std::ptr::null_mut(),
        )
    } != 0
    {
        return Err("Could not inspect a Codex process".into());
    }
    let params = pointer(&read(info.peb + 0x20, 8)?);
    let text = |address: usize| -> Result<String, String> {
        let raw = read(address, 16)?;
        let length = u16::from_le_bytes([raw[0], raw[1]]) as usize;
        let addr = pointer(&raw[8..16]);
        if length > 32768 || length % 2 != 0 || (length > 0 && addr == 0) {
            return Err("Invalid Codex process information".into());
        }
        let bytes = if length == 0 {
            Vec::new()
        } else {
            read(addr, length)?
        };
        String::from_utf16(
            &bytes
                .chunks_exact(2)
                .map(|v| u16::from_le_bytes([v[0], v[1]]))
                .collect::<Vec<_>>(),
        )
        .map_err(|_| "Invalid process text".into())
    };
    Ok((text(params + 0x38)?, text(params + 0x70)?))
}

struct ProjectProcesses {
    project: String,
    unique_session: bool,
    candidates: Vec<Vec<u32>>,
}

fn project_processes(id: &str) -> Result<ProjectProcesses, String> {
    let threads = crate::live::threads(false)?;
    let roots: Vec<_> = threads
        .iter()
        .filter(|t| {
            t["sessionId"]
                .as_str()
                .is_none_or(|v| Some(v) == t["id"].as_str())
        })
        .collect();
    let matches: Vec<_> = roots.iter().filter(|t| t["id"] == id).collect();
    if matches.len() != 1 {
        return Err("Session is not uniquely available on the local server".into());
    }
    let cwd = matches[0]["cwd"]
        .as_str()
        .filter(|v| !v.is_empty())
        .ok_or("Session project is unavailable")?;
    let norm = normalized(cwd);
    let unique_session = roots
        .iter()
        .filter(|t| t["cwd"].as_str().is_some_and(|v| normalized(v) == norm))
        .count()
        == 1;
    let raw = unsafe { CreateToolhelp32Snapshot(2, 0) };
    if raw == -1 {
        return Err("Could not inspect running processes".into());
    }
    let snapshot = Handle(raw);
    let mut entry: Entry = unsafe { zeroed() };
    entry.size = size_of::<Entry>() as u32;
    let mut processes = HashMap::new();
    let mut ok = unsafe { Process32FirstW(snapshot.0, &mut entry) };
    while ok != 0 {
        let end = entry
            .name
            .iter()
            .position(|c| *c == 0)
            .unwrap_or(entry.name.len());
        processes.insert(
            entry.pid,
            (entry.parent, String::from_utf16_lossy(&entry.name[..end])),
        );
        ok = unsafe { Process32NextW(snapshot.0, &mut entry) };
    }
    let mut candidates = Vec::new();
    for (&pid, (_, name)) in &processes {
        if !name.eq_ignore_ascii_case("codex.exe") {
            continue;
        }
        let (process_cwd, command) = details(pid)?;
        if command.split_whitespace().any(|v| {
            ["app-server", "exec-server", "sandbox", "mcp"]
                .iter()
                .any(|x| v.eq_ignore_ascii_case(x))
        }) {
            continue;
        }
        if normalized(&process_cwd) == norm {
            let mut ancestors = Vec::new();
            let mut parent = processes[&pid].0;
            while parent != 0 && ancestors.len() < 32 && !ancestors.contains(&parent) {
                let Some((next, name)) = processes.get(&parent) else {
                    break;
                };
                if name.eq_ignore_ascii_case("explorer.exe") {
                    break;
                }
                ancestors.push(parent);
                parent = *next;
            }
            candidates.push(ancestors);
        }
    }
    let project = Path::new(cwd)
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("Session project is unavailable")?
        .to_owned();
    Ok(ProjectProcesses {
        project,
        unique_session,
        candidates,
    })
}

pub(crate) fn locate(id: &str) -> Result<(String, Vec<u32>), String> {
    let mut found = project_processes(id)?;
    if !found.unique_session {
        return Err(
            "Multiple Codex sessions share this project; terminal identity is ambiguous".into(),
        );
    }
    if found.candidates.len() != 1 {
        return Err(format!(
            "Expected one interactive Codex process in the project; found {}",
            found.candidates.len()
        ));
    }
    Ok((found.project, found.candidates.remove(0)))
}

/// Ancestors of interactive Codex processes in the session's project. This only
/// identifies a project window; it does not identify a session's terminal tab.
pub(crate) fn project_owners(id: &str) -> Result<(String, Vec<u32>), String> {
    let found = project_processes(id)?;
    if found.candidates.is_empty() {
        return Err("No interactive Codex process was found in the project".into());
    }
    let mut owners: Vec<u32> = found.candidates.into_iter().flatten().collect();
    owners.sort_unstable();
    owners.dedup();
    if owners.is_empty() {
        return Err("No owning application was found for the project".into());
    }
    Ok((found.project, owners))
}
