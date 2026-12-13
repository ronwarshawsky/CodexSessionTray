# Codex Session Tray

A Windows tray monitor for sessions loaded by the local Codex app-server. It
uses read-only live status and session logs, refreshing every two seconds while
the list is open and every ten seconds in the background; opening the list or
pressing Refresh also starts an immediate scan. It shows loaded idle sessions
and excludes unloaded history. Loaded does not necessarily mean a window is
currently open, and sessions on other app-servers are not included.

`REVIEW_REQUEST` and `INPUT_REQUEST` indicate a request reported by the server.
`POSSIBLE_QUESTION` indicates an unanswered asynchronous question inferred
from recent thread history; it does not mean the agent has stopped working.
The client can dismiss questions without a recorded answer, so this indicator
is not authoritative. A later ordinary user message clears earlier inferred
questions. A final answer also clears inferred questions from the same turn,
whose selectable controls no longer survive turn completion in the Codex TUI.
`ACTIVE / INPUT?` or `IDLE / INPUT?` means the bounded history
could not establish whether a question is pending; activity is still shown.
Some other prompts may still not be exposed.
The tray does not answer requests. If the live source is unavailable, the list reports incomplete
visibility instead of treating old logs as live sessions.

By default, the list opens without taking keyboard focus when a session newly
requests approval or input, or appears to have an unanswered question. It does
not reopen for the same unresolved session. Right-click the tray icon and turn
off **Automatically show requests** to disable this behavior.

The session window appears on all Windows virtual desktops by default. To change
this, right-click the tray icon and toggle **Show on all virtual desktops**; the
setting is remembered. This uses a Windows Shell interface that Microsoft does
not document, so Windows updates may change its availability.

## Build and run

Building requires the Windows Rust MSVC toolchain and the dependencies in Cargo.lock.

    cargo test --locked
    cargo build --release --locked
    .\target\release\codex-session-tray.exe

To build the per-user Windows installer, install WiX 5 and put `wix` on PATH,
then run `build-msi.cmd`. Alternatively, pass its executable to
`build-msi.ps1 -Wix <path>`. The
MSI is written to `target\installer`. The installed app is a native Rust executable
and does not require Python or PowerShell.

Use **Exit** on an older tray build first; only one tray instance runs at a time.
There is no need to close any Codex sessions. For a quick non-GUI smoke test:

    cargo run --release --locked -- --check

## Layout

- src/main.rs: Windows entry point
- src/windows.rs: native tray, list, and terminal focus
- src/scanner.rs and src/live.rs: native session scanner and status reader
- src/locator.rs and src/ide.rs: native process and accessibility matching

The release executable can run outside this checkout.

The project is licensed under MIT; the Windows installer also includes
third-party license notices for its Rust dependencies.

The tray can select an embedded IDE terminal when the local session, interactive
Codex process, project window, and terminal tab can be matched uniquely. An IDE
must expose its terminal tabs through Windows accessibility. If the specific
tab cannot be identified but process ancestry identifies one project or
standalone terminal window, the tray opens that window and asks you to select
the tab yourself. Ambiguous windows are not selected. The monitor does not
answer Codex prompts or send commands into terminals.
