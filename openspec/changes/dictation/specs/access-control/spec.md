# Spec Delta

## ADDED Requirements

### Requirement: Speech Goes Only To The Chosen Service
The application SHALL connect to the speech service only for a recording its user started or to check a key the user has just entered. The connection SHALL go from the application itself, over TLS with a verified certificate, and never through a host, the terminal service or a pane. It SHALL carry only the audio of that recording, the expected languages and the permitted hints.

#### Scenario: Dictation into a terminal on a host
- **WHEN** the user dictates into a terminal of an SSH host
- **THEN** the audio goes from the user's computer to the service, and the host receives only the final text as terminal input

#### Scenario: No recording
- **WHEN** a key is stored and the user does not record
- **THEN** the application holds no connection to the service

#### Scenario: Unverified certificate
- **WHEN** the certificate of the service cannot be verified
- **THEN** neither the key nor audio is sent and the window reports the failed connection

### Requirement: The Speech Key Stays In The Credential Store
The key of the speech service SHALL be stored only in the credential store of the operating system and held in memory for use. It SHALL NOT be shown again after it was entered, and SHALL NOT appear in settings, logs, messages to the user, the environment of a pane, or data for the terminal service or a host. Without a credential store it SHALL last until the application ends, and the page SHALL say so.

#### Scenario: The service quotes the key
- **WHEN** the service answers with an error text that contains the key
- **THEN** the message and the log of the application do not contain it

#### Scenario: No credential store
- **WHEN** the desktop session offers no credential store and the user enters a key
- **THEN** dictation works until the application ends, no file holds the key, and the page says that it must be entered again

### Requirement: Programs Cannot Listen
A program in a pane, an agent, a page, a document, a host or a client of the control API SHALL NOT be able to start a recording, change its target, or read its audio, its text before the insertion or the key.

#### Scenario: A program tries to start a recording
- **WHEN** a program in the focused terminal prints escape sequences or calls the control API
- **THEN** no recording starts and the microphone stays closed
