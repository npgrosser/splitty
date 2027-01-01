## REMOVED Requirements

### Requirement: Explicit Screen retention
**Reason**: It answered the wrong question. The need is to reach a Screen from elsewhere while its app is open, and that needs no preparation any more (`server-modes`, Open Desktop On Other Devices). Retention kept the whole backend of an app alive, tied later launches to its version, and a kept Screen took no new panes, viewers or jobs.
**Migration**: Leave the app open and connect to the computer over SSH. Work that is to outlast an app belongs into the daemon (`splitty daemon start`). Screens that an earlier version has kept return with an ordinary launch and end when they are closed.

### Requirement: Brokered access and return
**Reason**: Without kept Screens there is nothing to broker. The daemon has no part in the Screens of an app any more, and `splitty handoff` and `--resume-desktop` go with it.
**Migration**: `splitty attach` lists the terminals of an open app. The notice of an older backend and the fresh start are in `server-modes`, Older Backend Of A Desktop, and what a launch takes over in Desktop Without Its Application.

### Requirement: Desktop handoff menu
**Reason**: The menu changed the retention of a Screen, which no longer exists. `desktopHandoff.get` and `desktopHandoff.update` go with it.
**Migration**: None. The app shows devices at its Screens without being asked (`server-modes`, Devices Shown In The App).

### Requirement: Desktop without its application
**Reason**: It is about the life of an app's service and not about a handoff.
**Migration**: It is in `server-modes`, Desktop Without Its Application, with the same rules for a lost application.
