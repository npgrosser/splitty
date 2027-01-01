## ADDED Requirements

### Requirement: Reaching Open Screens From Other Devices
`remote.reachOpenScreens` SHALL be a boolean that is true by default, also in settings that do not hold it. It SHALL govern whether the private service of a desktop app admits other devices (see `server-modes`, Open Desktop On Other Devices), and a change SHALL take effect in a running app without a restart. It SHALL be one setting for all apps of an account: each SHALL follow and show within a few seconds of a request or while a device is connected what was set last in any of them. Only the user SHALL turn it on again, not a program that writes other settings, such as an earlier version, which does not know this one. A daemon SHALL accept the setting and serve its clients as before. The app SHALL offer it among its settings and say what it lets in.

#### Scenario: Settings of an earlier version
- **WHEN** an app of this version starts with settings that do not name `remote.reachOpenScreens`
- **THEN** its Screens can be reached from other devices

#### Scenario: An earlier version writes the settings
- **WHEN** the setting is off, and an app or a daemon of an earlier version starts with the same settings or changes another one
- **THEN** the Screens of no app can be reached, now and after the next start, until the user turns it on

#### Scenario: Turned off in one of two apps
- **WHEN** two apps are open and the user turns the setting off in one of them, while the other one saves another setting
- **THEN** the devices of both are disconnected, and both show that it is off

#### Scenario: Off for the daemon's Screens as well
- **WHEN** the setting is off and a client connects to the daemon of the same account
- **THEN** it gets the Screens of the daemon as before, and none of the app
