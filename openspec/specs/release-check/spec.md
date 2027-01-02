# release-check Specification

## Purpose
How the desktop app learns that a newer release of itself exists, what it discloses to find out, and which releases it tells the user of.

## Requirements

### Requirement: Check For A Newer Release
The desktop application of a published release SHALL ask `https://api.github.com/repos/npgrosser/splitty/releases/latest` for the last release after it starts and then once a day, and hourly while it gets no usable answer. A running prerelease SHALL ask `https://api.github.com/repos/npgrosser/splitty/releases?per_page=5` instead. The request SHALL carry no version, system, identifier or other information about the user beyond the program name `Splitty`. A failure SHALL stay silent. Any other build SHALL make no such request. The application SHALL download and install nothing by itself.

#### Scenario: Computer without a network
- **WHEN** the application starts while GitHub cannot be reached
- **THEN** it shows nothing about that and asks again an hour later

#### Scenario: Build from source
- **WHEN** an application that was not built as a published release runs
- **THEN** it asks for no release and offers no setting for it

### Requirement: Only Newer Releases Are Announced
The application SHALL announce a release only if its version is newer than the running one by semantic version precedence, prereleases included. It SHALL announce a prerelease only while a prerelease runs, and then a newer finished release before any prerelease. It SHALL never announce a draft or a version it cannot read.

#### Scenario: Prerelease ahead of the last release
- **WHEN** `0.8.0-rc.1` runs and the last release is `0.7.19`
- **THEN** nothing is announced

#### Scenario: Finished release of a prerelease
- **WHEN** `0.8.0-rc.3` runs and the last release is `0.8.0`
- **THEN** `0.8.0` is announced

#### Scenario: Later prerelease
- **WHEN** `0.8.0-rc.3` runs and `0.8.0-rc.4` is the newest release
- **THEN** `0.8.0-rc.4` is announced

#### Scenario: Prerelease while a finished release runs
- **WHEN** `0.7.19` runs and `0.8.0-rc.4` is the newest release
- **THEN** nothing is announced

#### Scenario: Finished release and a later prerelease
- **WHEN** `0.8.0-rc.3` runs, and `0.8.0` and `0.9.0-rc.1` are out
- **THEN** `0.8.0` is announced

### Requirement: Answers To An Announced Release
The user SHALL be able to open the page of the announced release, put it off until the next start of the application, or skip it. A skipped release SHALL stay unannounced across starts until a release newer than it is out.

#### Scenario: Skipped release
- **WHEN** the user has skipped `0.8.1` and the last release becomes `0.8.2`
- **THEN** `0.8.2` is announced

### Requirement: Turning The Check Off
The check SHALL be on by default, and the user SHALL be able to turn it off. Off SHALL end the requests and withdraw an announced release at once. The choice and the skipped release SHALL be kept in `updates.json` in the configuration directory of the computer the application runs on. When that file exists and cannot be read, the application SHALL not check.

#### Scenario: Turned off
- **WHEN** the user turns the check off while a release is announced
- **THEN** the announcement goes, and the application asks for no release, also after a restart

#### Scenario: Unreadable choice
- **WHEN** `updates.json` holds no valid settings at the start
- **THEN** the application asks for no release
