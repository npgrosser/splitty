# Keep a desktop Screen running

This opt-in path works with a matching desktop, CLI and daemon in the same Linux, WSL or macOS account. Use a private configuration on a local Unix filesystem. On Windows the CLI and daemon run in the selected WSL distribution. SSH must reach that same distribution, user and configuration.

1. On Windows open **Splitty Handoff** from Start. On other platforms launch `splitty-gpui --handoff`. The app starts its own helper. No running daemon is required.
2. Right-click the Screen in the drawer and choose **Keep Running After Quit**. Wait for the **Kept** label. Alternatively, in an ordinary terminal on the Screen run `splitty handoff keep`. This starts the local daemon if needed. From another pane of this desktop, use `splitty handoff keep --screen SCREEN_ID`.
3. Right-click the kept Screen and choose **Copy Desktop ID**. Save this ID for later. The same ID appears as `instance` in `splitty handoff list`. You can now quit the app. A Screen that you explicitly close still ends. Private Screens end with the desktop.
4. From another machine with access to the same account, run `ssh HOST splitty handoff list` and select a session. Run `ssh -t HOST splitty handoff attach INSTANCE SESSION` to work in that terminal. Press Ctrl+backslash to detach. Each terminal accepts one such attachment at a time.
5. After quitting the original desktop, run `splitty-gpui --resume-desktop INSTANCE` with the same configuration. On Windows, use PowerShell with the default install path and replace INSTANCE in `& "$env:LOCALAPPDATA\Splitty\Splitty.exe" --resume-desktop INSTANCE`. This opens the retained Screens together. Each remains available through the broker until returned.
6. Detach any remote terminals on the Screen and choose **Return to Desktop…** in its drawer menu or run `splitty handoff take` in its pane. That Screen is private again and will end when the desktop quits.

Use the actual desktop executable name on your platform. If the launcher or SSH environment lacks the matching CLI in PATH, use its absolute path. A desktop started without the flag cannot hand off existing Screens.

## Limits and recovery

- Only complete Screens of ordinary running terminals qualify. Take a Screen back before adding panes, moving sessions across its boundary or opening viewers and managed jobs.
- The broker lists handed Screens only. There is no discovery of other desktop Screens. Access is for the same trusted OS account. A shell remains capable of ordinary account operations.
- After moving a pane between Screens, pass the current Screen ID with `--screen`. The shell still has its original Screen ID and an implicit transfer will refuse a mismatch.
- If a response is lost, check `splitty handoff list` and retry the action if needed. The daemon can be restarted with its usual commands. Start a compatible daemon again if it was stopped. Its ordinary saved workspace never recreates a handed terminal.
- A slow WSL startup can exceed the five-second native handshake deadline. Check the catalog and retry `--resume-desktop INSTANCE` if needed.
- Retention lasts while the private helper runs. Stopping that helper, shutting down WSL or rebooting the machine ends its processes. Return all Screens before downgrading. Keep a compatible CLI available until then.
- Remote desktop browsing and merging into another already open desktop are outside this first implementation.

## Integration checks

Run `cargo test -p splitty-server --test screen_handoff` on Linux. Inside WSL, set `SPLITTY_TEST_WSL_LAUNCHER=1` for the same test to launch the owner through Windows interop. Both use a temporary home and private daemon.
