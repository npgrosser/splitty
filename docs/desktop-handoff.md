# Keep Screens running after quit

Open Splitty normally. Local terminals end when you quit unless you choose to keep their Screen running. Each Screen has its own setting. Remote Screens retain their existing SSH behavior.

1. Right-click a local Screen in the drawer and choose **Keep Running After Quit**. Wait for the pin and **Kept** label. This keeps all running terminals on that Screen together and makes them available to the same account through the handoff CLI.
2. Quit Splitty. Explicitly closing a Screen still ends its terminals, including on a kept Screen.
3. Open Splitty again with the same account and configuration. On Windows, use the same WSL distribution. The running terminals reappear with their processes and terminal state intact.
4. To go back to ending the Screen with the app, detach any remote terminals on that Screen and choose **End on Quit…**. Confirm the change. The terminals remain open until you close them or quit.

If you left several independent desktops running, each launch reopens one available desktop with all of its kept Screens. An open desktop keeps its own Screens. When no desktop is available, Splitty starts a fresh workspace.

## After an app update

A resumed desktop keeps the backend that owns its terminals. Compare **Version** and **Local backend** in **Settings → About**. If the running backend is older, select **Older local backend** below the workspace and choose **Open new desktop**. The second desktop starts with the installed backend. The original desktop and its terminals stay open. Both desktops use the usual settings, including any automatic SSH connections.

You can also run `splitty-gpui --fresh-desktop` or, on Windows, `& "$env:LOCALAPPDATA\Splitty\Splitty.exe" --fresh-desktop` in PowerShell. This skips automatic resume once. For a custom WSL launch, supply the updated executable and the other WSL options together.

Finish work on the original desktop before quitting it. Kept Screens can bring its older backend back on the next ordinary launch. To retire that desktop, finish the work on those Screens too and choose **End on Quit…** for each before quitting. Restarting the separate daemon leaves the desktop backend in place.

## CLI and SSH access

Use a matching CLI and daemon in the same Linux, WSL or macOS account and private configuration on a local Unix filesystem. Keeping a Screen starts the local daemon if needed. Ordinary startup, automatic resume and ending retention work without that daemon.

- In an ordinary terminal on the Screen, run `splitty handoff keep` or `splitty handoff take` to change the setting. From another pane of this desktop, add `--screen SCREEN_ID`. After moving a pane, specify the current Screen ID because the shell still has its original ID.
- From another machine, run `ssh HOST splitty handoff list`. On Windows, SSH must reach the same WSL distribution, user and configuration. Use the absolute CLI path if needed.
- Select a listed terminal and run `ssh -t HOST splitty handoff attach INSTANCE SESSION`. Press Ctrl+backslash to detach. Each terminal accepts one such attachment at a time. An attached shell has the normal permissions of the account.

## Limits and recovery

- Only complete Screens of ordinary running terminals qualify. Choose **End on Quit…** before adding panes, moving sessions across the Screen boundary or opening viewers and managed jobs.
- Retention lasts while the private helper runs. Stopping that helper, shutting down WSL or rebooting the machine ends its processes. The daemon can restart independently. Its saved workspace cannot recreate a kept desktop terminal.
- After a crash of Splitty all local Screens go on for two minutes, kept or not. Open Splitty again in that time and they return with their processes, and the hosts whose Screens were open are connected again. After that, only kept Screens are left. A desktop that brings Splitty down again and again is gone after two minutes, and the next start has a fresh workspace.
- When the service ends while Splitty is open, for example because WSL was shut down, the window says so and keeps what it shows. **Restart Splitty** there starts the application again like an ordinary launch. If only the connection to the helper broke, the same two minutes count. If the helper itself has ended, its Screens are gone, also the kept ones. The hosts whose Screens were open are connected again in both cases.
- A desktop that is still closing or slow to respond may be skipped. Retry after shutdown completes. For targeted recovery, choose **Copy Desktop ID** on a kept Screen or use the `instance` in `splitty handoff list`. After the original desktop closes, run `splitty-gpui --resume-desktop INSTANCE` with the same configuration. On Windows use `& "$env:LOCALAPPDATA\Splitty\Splitty.exe" --resume-desktop INSTANCE` in PowerShell with the default installation.
- The old `--handoff` shortcut opens the ordinary desktop. A helper from a compatible earlier build can resume kept Screens. It ends all others at once, also after a crash. Already running older apps retain their original lifetime rules. End retention before downgrading.

## Integration checks

Run `cargo test -p splitty-server --test screen_handoff` on Linux. Inside WSL, set `SPLITTY_TEST_WSL_LAUNCHER=1` for the same test to launch the owner through Windows interop. Both use a temporary home and private daemon.
