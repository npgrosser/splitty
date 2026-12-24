## ADDED Requirements

### Requirement: Usage limits in the chat

For Claude Code, Codex and Antigravity the chat SHALL show the windows of the subscription's usage limits that apply to all models. On request it SHALL show every window with share and reset, the plan if the CLI names it, and the time of the numbers. A window whose reset has passed SHALL NOT keep its old share, and once newer numbers name another plan, those of the previous one SHALL NOT be shown again. Without numbers the composer SHALL show nothing, and the details SHALL say whether the account has no limits or the numbers could not be read.

#### Scenario: A window resets
- **WHEN** the reset of a window passes before new numbers arrive
- **THEN** that window is no longer shown

#### Scenario: The plan changes
- **WHEN** newer numbers name another plan than the ones on display
- **THEN** no window of the previous plan stays, and none returns with later numbers that name no plan

#### Scenario: An account without limits
- **WHEN** the CLI is signed in with an API key
- **THEN** the composer shows nothing and the details say that the account has no limits

#### Scenario: A later query fails
- **WHEN** a query fails after an earlier one brought numbers
- **THEN** the earlier numbers stay with their time and the details report the failure

### Requirement: The limit of a single model stays quiet until it warns

A window that applies to one model or a group of models SHALL stand next to the composer only from a share of 75 % on, together with its name, because it can be of no concern to the model of the chat. Below that, only the details SHALL show it.

#### Scenario: A limit of an unknown kind
- **WHEN** the CLI states a limit that names no model and whose length the host does not know
- **THEN** it counts as one for all models and stands next to the composer at any share

#### Scenario: One model has used more than the plan
- **WHEN** the weekly limit of one model is used to 40 % and that of the plan to 6 %
- **THEN** the composer shows only the limit of the plan, and the details show both

#### Scenario: The limit of one model is nearly used up
- **WHEN** the weekly limit of one model reaches 75 %
- **THEN** the composer shows it with the name of the model, next to the limits of the plan

### Requirement: Usage limits are asked for only in sight

The desktop SHALL ask for the limits only while the chat is in sight in an active window: when it comes into sight, which includes the return to the window, when a turn ends, and when the user refreshes. Unless the user refreshes, the host SHALL query a provider only if its last query and its numbers are at least five minutes old, or a window has reset or a session has recorded another plan since. Time alone SHALL start no query. With `agents.showLimits` off, nothing SHALL be asked or shown. The setting SHALL be on by default.

#### Scenario: A turn ends out of sight
- **WHEN** a turn ends while the chat is hidden or its window is not active
- **THEN** the desktop asks only once the chat is in sight again

#### Scenario: The user returns to the window
- **WHEN** the window becomes active again, shows the chat and the numbers are older than five minutes
- **THEN** the host queries again without a turn or a click

#### Scenario: Two chats of one provider
- **WHEN** two chats of the same provider on the same host connection come into sight together
- **THEN** the host queries once and both chats show the result

#### Scenario: The numbers are recent
- **WHEN** a turn ends two minutes after the last query
- **THEN** the host does not query again

#### Scenario: A session records another plan
- **WHEN** a turn ends two minutes after the last query and its session has recorded another plan
- **THEN** the host queries again

#### Scenario: The user refreshes
- **WHEN** the user refreshes two minutes after the last query
- **THEN** the host queries again, or the user gets the result of the query that is already running

#### Scenario: The setting is off
- **WHEN** `agents.showLimits` is off and a chat comes into sight
- **THEN** the desktop asks no host and shows no limits

### Requirement: A query for usage limits has no side effects

A host SHALL get the limits from the installed CLI, its running service or its session records, never from credential files or a provider's API, and SHALL start no model turn. A query SHALL load no hooks or plugins of the user, leave no session behind and not count as a session of the host. A host SHALL run at most one query per provider at a time, end it after 15 seconds and leave no process of it behind, also when the host itself ends during the query. Output of a CLI, whatever its form or size, SHALL NOT hold up the chats of the host. A failed query SHALL NOT affect other providers.

#### Scenario: The CLI does not answer
- **WHEN** the CLI gives no answer within 15 seconds
- **THEN** the host ends it together with the processes it started, and a later request can start a new query

#### Scenario: The host ends during a query
- **WHEN** the connection to the host closes or the app quits while the CLI works on a query
- **THEN** the CLI and the processes it started end with the host

#### Scenario: Claude Code answers a query
- **WHEN** the host lists its sessions while Claude Code answers a query
- **THEN** no list, overview or link contains the query

### Requirement: Usage limits belong to their host

The limits SHALL be those of the account that the CLI is signed in with on the host of the agent. A host SHALL announce them only for a conversation from its own records that it has verified or the user has chosen, not for a likely one. The desktop SHALL ask no host that does not announce limits.

#### Scenario: Two hosts with different accounts
- **WHEN** chats of the same provider are open on the local machine and on an SSH host
- **THEN** each chat shows the numbers of its own host

#### Scenario: A session that the host does not know
- **WHEN** an agent runs with another configuration directory than its host and a conversation of the host only looks like a match
- **THEN** its chat shows no limits

#### Scenario: An older host
- **WHEN** a host announces no limits
- **THEN** the desktop sends it no request for them and the rest of the chat works

#### Scenario: An older desktop
- **WHEN** a desktop does not know the limits
- **THEN** the host starts no query for it

### Requirement: Usage limits name no account

A host SHALL pass on nothing but the plan, the windows with name, length, share and reset, the time of the numbers, and whether a query runs, failed or found no limits. Names or identifiers of an account, tokens and amounts of money SHALL NOT leave it. The name of a plan or a window SHALL have at most 40 letters, digits, spaces and `.-_+()/`, and no eight or more hexadecimal digits in a row with a decimal digit among them. With any other name a plan SHALL stay unnamed and a window SHALL be left out.

#### Scenario: The answer names the account
- **WHEN** the answer of a CLI contains an account identifier and an amount of money
- **THEN** the updates to the desktop contain neither

#### Scenario: An address or an identifier in place of a name
- **WHEN** a CLI states a mail address or a UUID as the name of the plan and of a model
- **THEN** the updates contain neither that text nor the window of that model
