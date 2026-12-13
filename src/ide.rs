use ::windows::Win32::{
    Foundation::HWND,
    System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
    },
    UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern,
        IUIAutomationSelectionItemPattern, TreeScope_Descendants, UIA_InvokePatternId,
        UIA_SelectionItemPatternId, UIA_TabItemControlTypeId,
    },
};
use std::{
    thread,
    time::{Duration, Instant},
};
#[link(name = "user32")]
extern "system" {
    fn EnumWindows(callback: extern "system" fn(isize, isize) -> i32, data: isize) -> i32;
    fn IsWindowVisible(hwnd: isize) -> i32;
    fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
    fn GetWindowTextW(hwnd: isize, text: *mut u16, max: i32) -> i32;
    fn GetClassNameW(hwnd: isize, class: *mut u16, max: i32) -> i32;
}
struct Search {
    project: String,
    owners: Vec<u32>,
    found: Vec<isize>,
}
fn contains_project(title: &str, project: &str) -> bool {
    let title = title.to_lowercase();
    let project = project.to_lowercase();
    title.match_indices(&project).any(|(i, _)| {
        let word = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
        !title[..i].chars().next_back().is_some_and(word)
            && !title[i + project.len()..].chars().next().is_some_and(word)
    })
}
fn is_candidate_window(title: &str, class: &str, project: &str) -> bool {
    contains_project(title, project)
        || matches!(
            class,
            "CASCADIA_HOSTING_WINDOW_CLASS" | "ConsoleWindowClass"
        )
}
extern "system" fn collect(hwnd: isize, data: isize) -> i32 {
    unsafe {
        let search = &mut *(data as *mut Search);
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if !search.owners.contains(&pid) {
            return 1;
        }
        let mut title = [0u16; 1024];
        let len = GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32);
        let mut class = [0u16; 128];
        let class_len = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
        if len > 0
            && is_candidate_window(
                &String::from_utf16_lossy(&title[..len as usize]),
                &String::from_utf16_lossy(&class[..class_len.max(0) as usize]),
                &search.project,
            )
        {
            search.found.push(hwnd);
        }
    }
    1
}
struct Com;
impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}
fn find_window(project: String, owners: Vec<u32>) -> Result<isize, String> {
    let mut search = Search {
        project,
        owners,
        found: Vec::new(),
    };
    unsafe {
        EnumWindows(collect, &mut search as *mut _ as isize);
    }
    if search.found.len() != 1 {
        return Err(format!(
            "Expected one project or terminal window; found {}.",
            search.found.len()
        ));
    }
    Ok(search.found[0])
}

#[cfg(test)]
mod tests {
    use super::{find_window, is_candidate_window};
    #[test]
    fn matches_project_windows_and_standalone_terminal_hosts() {
        assert!(is_candidate_window(
            "example-project - IDE",
            "IDEWindow",
            "example-project"
        ));
        assert!(is_candidate_window(
            "PowerShell",
            "CASCADIA_HOSTING_WINDOW_CLASS",
            "example-project"
        ));
        assert!(is_candidate_window(
            "Command Prompt",
            "ConsoleWindowClass",
            "example-project"
        ));
        assert!(!is_candidate_window(
            "other project",
            "IDEWindow",
            "example-project"
        ));
        assert!(!is_candidate_window(
            "example-project-other",
            "IDEWindow",
            "example-project"
        ));
    }
    #[test]
    #[ignore = "requires a real Windows Terminal window and owner process"]
    fn rejects_multiple_real_terminal_windows_for_the_same_owner() {
        let pid: u32 = std::env::var("CODEX_TRAY_TEST_TERMINAL_PID")
            .expect("terminal PID")
            .parse()
            .expect("valid PID");
        let count: usize = std::env::var("CODEX_TRAY_TEST_TERMINAL_WINDOW_COUNT")
            .expect("terminal window count")
            .parse()
            .expect("valid count");
        assert!(
            count > 1,
            "this scenario requires multiple real terminal windows"
        );
        assert_eq!(
            find_window("__codex_tray_nonexistent_project__".into(), vec![pid]),
            Err(format!(
                "Expected one project or terminal window; found {count}."
            ))
        );
    }
}
fn select(
    project: String,
    owners: Vec<u32>,
    session: &str,
    id: &str,
    activate: bool,
) -> Result<isize, String> {
    let hwnd = find_window(project, owners)?;
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|e| e.to_string())?;
        let _com = Com;
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_ALL).map_err(|e| e.to_string())?;
        let root = automation
            .ElementFromHandle(HWND(hwnd as *mut _))
            .map_err(|e| e.to_string())?;
        let condition = automation
            .CreateTrueCondition()
            .map_err(|e| e.to_string())?;
        let elements = root
            .FindAll(TreeScope_Descendants, &condition)
            .map_err(|e| e.to_string())?;
        let walker = automation.ControlViewWalker().map_err(|e| e.to_string())?;
        let mut tabs: Vec<(
            IUIAutomationElement,
            IUIAutomationSelectionItemPattern,
            String,
        )> = Vec::new();
        for i in 0..elements.Length().map_err(|e| e.to_string())? {
            let Ok(tab) = elements.GetElement(i) else {
                continue;
            };
            if tab.CurrentControlType().ok() != Some(UIA_TabItemControlTypeId)
                || !tab.CurrentIsEnabled().map(|v| v.as_bool()).unwrap_or(false)
            {
                continue;
            }
            let name = tab.CurrentName().map(|v| v.to_string()).unwrap_or_default();
            let Ok(pattern) = tab.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(
                UIA_SelectionItemPatternId,
            ) else {
                continue;
            };
            let mut owner = pattern.CurrentSelectionContainer().ok();
            let mut terminal = false;
            for _ in 0..8 {
                let Some(element) = owner else { break };
                let name = element
                    .CurrentName()
                    .map(|v| v.to_string().to_lowercase())
                    .unwrap_or_default();
                let aid = element
                    .CurrentAutomationId()
                    .map(|v| v.to_string().to_lowercase())
                    .unwrap_or_default();
                if name.contains("terminal") || aid.contains("terminal") {
                    terminal = true;
                    break;
                }
                owner = walker.GetParentElement(&element).ok();
            }
            if terminal {
                tabs.push((tab, pattern, name));
            }
        }
        let exact: Vec<usize> = tabs
            .iter()
            .enumerate()
            .filter(|(_, t)| t.2 == session || (!id.is_empty() && t.2.contains(id)))
            .map(|(i, _)| i)
            .collect();
        let index = if exact.len() == 1 {
            exact[0]
        } else if exact.is_empty() && tabs.len() == 1 {
            0
        } else {
            return Err(format!(
                "Cannot uniquely identify the session terminal among {} IDE tabs.",
                tabs.len()
            ));
        };
        let (tab, pattern, _) = &tabs[index];
        if activate
            && !pattern
                .CurrentIsSelected()
                .map(|v| v.as_bool())
                .unwrap_or(false)
        {
            pattern.Select().map_err(|e| e.to_string())?;
            let wait = || {
                let start = Instant::now();
                while start.elapsed() < Duration::from_millis(1200) {
                    if pattern
                        .CurrentIsSelected()
                        .map(|v| v.as_bool())
                        .unwrap_or(false)
                    {
                        return true;
                    }
                    thread::sleep(Duration::from_millis(80));
                }
                false
            };
            if !wait() {
                tab.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                    .and_then(|p| p.Invoke())
                    .map_err(|_| "The terminal tab could not be selected through accessibility")?;
                if !wait() {
                    return Err("The terminal tab did not confirm selection".into());
                }
            }
        }
        Ok(hwnd)
    }
}
pub(crate) fn focus_session(id: &str, name: &str) -> Result<isize, String> {
    session(id, name, true)
}
pub(crate) fn project_window(id: &str) -> Result<isize, String> {
    let (project, owners) = crate::locator::project_owners(id)?;
    find_window(project, owners)
}
pub(crate) fn session(id: &str, name: &str, activate: bool) -> Result<isize, String> {
    let (project, owners) = crate::locator::locate(id)?;
    select(project, owners, name, id, activate)
}
