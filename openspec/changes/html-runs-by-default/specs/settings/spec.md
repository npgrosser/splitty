# settings Specification Delta

## ADDED Requirements

### Requirement: HTML Files That Run By Themselves
The service SHALL keep the setting `viewer.runHtml` of the desktop app, on by default: whether HTML files run by themselves (see `viewer-panes`, Running A Document). The Settings editor SHALL offer to change it, except on a system without a web engine. With a service that does not know the setting, the client SHALL go by its default and SHALL offer no change.

A change that the service has confirmed, of this and of every other setting, SHALL count in the window from then on, although the settings that the window has read last are from before it.

When the user turns `viewer.runHtml` off, no HTML file SHALL run by itself in any window of the app from the click on, also in one that opens later. That SHALL hold while the change is on its way and whatever the service answers, also when the answer is lost, until the app has settings that were read afterwards and say otherwise. A change that could not be sent SHALL change nothing.

#### Scenario: Before a window knows the setting
- **WHEN** a window has not read the settings of its service yet
- **THEN** no document runs by itself

#### Scenario: Confirmed and not read yet
- **WHEN** the user turns `viewer.runHtml` off, the service confirms it, and the user returns to a pane with an HTML file before the settings have been read again
- **THEN** the file does not run

#### Scenario: The confirmation is lost
- **WHEN** the user turns `viewer.runHtml` off, the answer of the service is lost, and the client asks it again
- **THEN** no file runs by itself before the app has the settings of that answer, and then they decide

#### Scenario: A window that opens later
- **WHEN** the user turns `viewer.runHtml` off and opens another window before the settings have been read again
- **THEN** the file of a pane in that window does not run

#### Scenario: On again
- **WHEN** `viewer.runHtml` is off, the user turns it on in one of two windows, and the settings have been read again
- **THEN** the files in sight run in both windows

#### Scenario: A system without an engine
- **WHEN** the Settings editor opens on Linux
- **THEN** it does not name the setting
