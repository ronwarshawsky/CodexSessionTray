//! Real installed executable and local Codex server. Requires a live session.
use std::{
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

fn run_installed_output(args: &[&str]) -> std::process::Output {
    let executable =
        std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").expect("LOCALAPPDATA"))
            .join("Programs")
            .join("CodexSessionTray")
            .join("codex-session-tray.exe");
    let mut child = Command::new(executable)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start installed tray executable");
    let deadline = Instant::now() + Duration::from_secs(20);
    while child
        .try_wait()
        .expect("poll installed executable")
        .is_none()
    {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("installed executable timed out");
        }
        thread::sleep(Duration::from_millis(50));
    }
    child
        .wait_with_output()
        .expect("collect installed executable output")
}
fn run_installed(args: &[&str]) -> String {
    let output = run_installed_output(args);
    assert!(
        output.status.success(),
        "installed executable failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("UTF-8 output")
}

#[test]
#[ignore = "requires an installed app and two live sessions in the same project"]
fn shared_project_matches_the_window_without_guessing_the_terminal() {
    let id = std::env::var("CODEX_TRAY_TEST_SHARED_ID").expect("set CODEX_TRAY_TEST_SHARED_ID");
    let name =
        std::env::var("CODEX_TRAY_TEST_SHARED_NAME").expect("set CODEX_TRAY_TEST_SHARED_NAME");
    let exact = run_installed_output(&["--probe-session", &id, &name]);
    assert!(
        !exact.status.success(),
        "ambiguous session was incorrectly treated as a unique terminal"
    );
    assert!(String::from_utf8_lossy(&exact.stderr).contains("Multiple Codex sessions"));
    assert!(run_installed(&["--probe-project", &id])
        .contains("Matched a unique project window; terminal not identified"));
    let missing =
        run_installed_output(&["--probe-project", "00000000-0000-0000-0000-000000000000"]);
    assert!(
        !missing.status.success(),
        "an unknown session must not open a project window"
    );
    assert!(!String::from_utf8_lossy(&missing.stdout).contains("Matched"));
}

#[test]
#[ignore = "requires the installed application and a live, explicitly selected Codex session"]
fn installed_app_reads_the_live_session_and_matches_its_terminal() {
    let session = std::env::var("CODEX_TRAY_TEST_SESSION_ID")
        .expect("set CODEX_TRAY_TEST_SESSION_ID to a live session");
    let name = std::env::var("CODEX_TRAY_TEST_SESSION_NAME")
        .expect("set CODEX_TRAY_TEST_SESSION_NAME to its name");
    assert_eq!(
        run_installed(&["--version"]).trim(),
        env!("CARGO_PKG_VERSION")
    );
    let scan = run_installed(&["--check", "--verbose"]);
    assert!(
        scan.lines()
            .any(|line| line.contains(&session) && line.contains(&name)),
        "live session absent from installed app scan"
    );
    assert!(run_installed(&["--probe-session", &session, &name])
        .contains("Matched a unique IDE terminal"));
}
