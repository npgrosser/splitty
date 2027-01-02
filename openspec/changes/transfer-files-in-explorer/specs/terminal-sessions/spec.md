# terminal-sessions Delta

## ADDED Requirements

### Requirement: Uploads Under Their Own Name
With `upload-exact-v1` the first message of an upload with a `dir` MAY carry `exact`, an object with optionally `mode`, `number` and `replaces`, of which the last two SHALL NOT be together. The upload SHALL then be stored under `name` as it is; a `name` that is not one component that a listing would show SHALL fail. With `mode` the file SHALL have these permission bits as far as the mask for new files of the user allows, and without it those of any new file. It SHALL never have more than that, also while it is unfinished.

Where something has the name, the upload SHALL fail with `exists`. With `number` it SHALL instead take the first free name of the form `name (2).ext`. With `replaces`, the version of a regular file as a read answers it, it SHALL take the place of the file that has this version, in one step and with that file's permissions; it SHALL fail with `changed` when the file has another version, and with `exists` when something else has the name. `upload_failed` SHALL carry the reason as `code` where it is one of these or `invalid`, `not_found`, `read_only` and `no_space`.

#### Scenario: A name as it is
- **WHEN** a client uploads `.env file` with `exact` into a folder that has no such entry
- **THEN** the folder holds `.env file` with exactly this name

#### Scenario: A free name
- **WHEN** a client uploads `a.txt` with `number` into a folder that holds `a.txt` and `a (2).txt`
- **THEN** it is stored as `a (3).txt`, and the two others are as they were

#### Scenario: Replaced by someone else first
- **WHEN** a file has changed since the version in `replaces`
- **THEN** the upload fails with `changed`, the file is as it was and nothing of the upload remains

#### Scenario: A private file
- **WHEN** a client uploads a file with `mode` 0600
- **THEN** nobody but the user can read it at any time
