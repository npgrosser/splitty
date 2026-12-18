# Desktop Screen handoff experiment

Roadmap 130, variant A, 2026-12-19. This experiment runs separately from the desktop and the distributed server. Its base tree matches the Windows preview `0.7.3-dev.202612182033` built from `3063ca3` plus the terminal-state changes. Only the experiment commit belongs to the spike. The preceding snapshot commit includes the preview version and local changes and should stay on the experiment branch.

## Question

Can a single private helper keep a selected Screen's PTYs, virtual terminal and control socket alive after losing the desktop launcher, while closing local work and exiting after the last retained Screen closes?

## Reproduce

Run from the checkout on Linux with Python 3 and a working PTY. Run the Windows case inside a WSL 2 distribution with PowerShell and WSL interop. Use the default Cargo target directory.

```sh
CARGO_PROFILE_DEV_DEBUG=0 cargo build --locked -p splitty-server --bin splitty --example handoff
python3 scripts/testing/handoff.py
python3 scripts/testing/handoff.py --windows
python3 scripts/testing/handoff.py --benchmark
```

The Python driver uses a fresh temporary home and private configuration for each case. The short-lived launcher starts the Rust example in its own session with a lifetime pipe and redirects its output away from the launcher. Windows runs that launcher through a new `wsl.exe` with redirected stdin. The forced-exit test terminates only this child. The Linux case kills its own launcher. No existing daemon, SSH connection or user session is required.

The example builds the same embedded service, local PTYs and control socket as the desktop owner. Real native clients connect inside the example. A single pipe command and acknowledgement stand in for the decision to retain Screen `work`. The current production owner still closes the entire service when its pipe ends. Applying this model would require splitting launcher lifetime from service lifetime, including in the client that currently waits for helper exit.

## Results

All eight cases passed on the preview source tree. Both the Linux direct launch and the Windows launch ran in the same active WSL 2 distribution. Each ran with and without retention, under normal pipe EOF and forced launcher termination.

- Without retention the helper and all three PTY processes ended. With retention the local Screen ended, and both retained processes kept their PIDs and session identities. The local process exited within 74 ms in the recorded run, measured from requesting launcher exit until the harness observed both exits.
- One retained pane had a pending 256 KiB PTY write to a non-reading program. The other emitted numbered rows. After launcher exit it produced another 100 rows without a viewer. A second native attachment saw a later snapshot revision and contiguous numbered rows through the snapshot/live boundary and a resize. The control socket path stayed stable. The original shell's CLI reported one Screen with two panes.
- Closing that Screen via a separate CLI process released the pending writer and ended the helper. No live test processes or control sockets remained.
- A separate debug-build timing check measured median time to the first negotiated native connection over ten runs after one warm-up. In the recorded run the in-process service took 5.2 ms and the existing Linux `desktop-backend --owner` child took 20.0 ms. These are local backend timings. They exclude Windows launch, rendering and full application startup.

## Decision and limits

Keep variant A as the first design candidate. The process lifetime experiment passed. It provides no production handoff protocol. The next test should use a separate daemon process, revoke the old owner's authority, interrupt acknowledgement, restart the daemon and return the same Screen to a different desktop. Verify that only one service can direct it and no legacy restore record can respawn it.

The example uses test clients in one process, fixed Screens and a simulated retention decision. It does not prove access isolation, remote SSH discovery, persistence, mixed-version recovery, graphical window behavior, helper crash isolation, macOS support or survival of an idle or terminated distribution. The test deliberately leaves other WSL processes running.
