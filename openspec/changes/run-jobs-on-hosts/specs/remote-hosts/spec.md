## MODIFIED Requirements

### Requirement: Host Server Apart From The Desktop App
On a macOS host, the client SHALL run every command of the server it installed (the handshake, `daemon stop`, `remote-bridge` and the job commands of the CLI) with the environment variable `SPLITTY_CONFIG_DIR` set to `<home>/.config/splitty`, `<home>` being the home directory the probe reported. That server's daemon, configuration, saved state, templates, known hosts and control sockets thereby live apart from those of a Splitty desktop app or CLI of the same user, which keep `~/Library/Application Support/splitty`. The variable SHALL reach the daemon and its panes, so that the `splitty` installed next to the server reaches the same daemon from a pane. On a Linux host the client SHALL NOT set it.

#### Scenario: Mac with the desktop app
- **WHEN** a hub connects to a Mac whose user runs the Splitty desktop app, and starts a daemon there
- **THEN** the daemon writes `daemon.json` to `~/.config/splitty`, the desktop app keeps its own server and sessions, and neither attaches to the other's daemon

#### Scenario: Update of a macOS host
- **WHEN** the user updates a macOS host from the hub
- **THEN** only the daemon in `~/.config/splitty` is stopped and replaced, and the desktop app on that Mac keeps running with its sessions

#### Scenario: A job on a macOS host
- **WHEN** the CLI starts a job on a Mac on which the hub has installed a server
- **THEN** the job runs in the daemon of `~/.config/splitty`, whose Screens the hub shows
