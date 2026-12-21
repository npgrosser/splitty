# screen-handoff Specification

## Purpose

Carry ordinary terminal Screens across desktop exits by an explicit transfer of responsibility to a local daemon.

## Requirements

### Requirement: Explicit Screen retention
In every ordinary desktop an in-pane keep request SHALL transfer the entire eligible Screen to a compatible local daemon. The command SHALL start that daemon on demand. A repeat SHALL report the current state without creating another process for the Screen. Unsupported Screens and incompatible services SHALL fail without a partial transfer. A local Screen SHALL end with the desktop unless explicitly retained. Explicitly closing a retained Screen SHALL still end it.

#### Scenario: Losing the desktop
- **WHEN** the desktop exits normally or dies with one handed Screen and one private Screen
- **THEN** only the handed Screen survives with its layout, terminal identities, shell control endpoint and current virtual terminals

#### Scenario: Admission failure
- **WHEN** a Screen contains a managed job or a viewer, or its target is incompatible
- **THEN** no subset of the Screen changes lifetime

### Requirement: Brokered access and return
Only handed Screens SHALL be available through the handoff broker. A daemon restart SHALL recover their live references without respawning commands. After desktop exit a new desktop SHALL be able to resume the same helper automatically on ordinary launch, or by explicit identity for recovery. A desktop SHALL NOT displace a connected owner or merge separate live workspaces. Returning a Screen to a live desktop SHALL remove its daemon access before acknowledgement. A stale connection SHALL NOT acquire another Screen with a reused identity.

#### Scenario: Reconnect and return
- **WHEN** the daemon restarts, a second desktop resumes the helper and takes back a Screen
- **THEN** the Screen disappears from the daemon catalog and ends with the new desktop

#### Scenario: Ordinary relaunch
- **WHEN** a desktop with two kept Screens exits and the application starts again with the same configuration
- **THEN** both Screens return together with their original terminals without a separate launcher or an instance argument

#### Scenario: Independent second launch
- **WHEN** all live desktops have connected owners
- **THEN** a new launch has a fresh private workspace and leaves every running desktop alone

#### Scenario: Unknown outcome
- **WHEN** the connection carrying a successful transfer response breaks
- **THEN** a fresh query resolves the decision and retrying the same operation cannot duplicate a process

#### Scenario: Private terminal
- **WHEN** an attachment names an untransferred terminal
- **THEN** the broker refuses access without exposing its contents

### Requirement: Desktop handoff menu
The desktop SHALL show the confirmed retention state for its local Screens. The desktop SHALL use `desktopHandoff.get` and `desktopHandoff.update` only on its local main connection. A mutation SHALL identify the Screen by ID, revision and a session on it. It SHALL refuse stale selections and SHALL leave the previous lifetime intact on rejection.

#### Scenario: An outdated menu
- **WHEN** a Screen changes or the selected session no longer belongs to it before the action arrives
- **THEN** the helper refuses the update and the view can query the current state

#### Scenario: The two interfaces agree
- **WHEN** a Screen is retained in the desktop menu and then returned via the CLI
- **THEN** the daemon list and desktop both reflect the new state without restarting the shell

#### Scenario: Temporary socket resource pressure
- **WHEN** a helper or daemon temporarily cannot accept a connection
- **THEN** it preserves existing terminals and resumes accepting connections after recovery
