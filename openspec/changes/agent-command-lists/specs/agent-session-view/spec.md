## ADDED Requirements

### Requirement: Offer what the agent itself offers

The commands and skills on offer in a chat SHALL be those that the agent reports for the folder of the conversation, where it can report them without a conversation of its own, together with its known built-in commands. Where an agent does not report any or does not answer, the host SHALL offer what it finds in the metadata files. The source SHALL NOT change what completion does.

#### Scenario: A skill comes from a plugin
- **WHEN** Claude Code runs in a terminal and has a skill from a plugin, or one whose folder is a symbolic link
- **THEN** the chat of that terminal offers it under the name that Claude Code uses

#### Scenario: A command exists only in the terminal
- **WHEN** an agent does not report a built-in command, such as the one that ends it
- **THEN** the chat offers the command all the same

#### Scenario: The agent does not answer
- **WHEN** a query fails or an older agent does not know it
- **THEN** the chat offers the commands and skills found in the files

#### Scenario: A service reports late
- **WHEN** the service of OpenCode has not read the folder yet and reports only some commands
- **THEN** the chat offers them together with those found in the files

### Requirement: A query for commands has no side effects

A query for commands SHALL start no model turn, run no hook of the user, a project or a plugin, start no MCP server, leave no session behind and not count as a session of the host. A query that starts a process SHALL run only in the folder of a live conversation that the agent lists itself. A host SHALL run at most one such query at a time, wait at most 15 seconds for the answer, then end it together with everything it started, and keep its answer for the following conversations in that folder.

#### Scenario: Several chats in one folder
- **WHEN** several conversations of Claude Code in the same folder are opened one after the other and no command file, plugin or setting has changed
- **THEN** one query answers for all of them for ten minutes

#### Scenario: A command file changes
- **WHEN** a command or skill is added to a folder that the host can read
- **THEN** the next look at the files starts a new query

#### Scenario: A plugin is installed
- **WHEN** a plugin of Claude Code is installed, removed, switched on or switched off for the user
- **THEN** the next look at the files starts a new query

#### Scenario: The folder of the conversation is unknown
- **WHEN** the host has no verified folder for a conversation of Claude Code
- **THEN** it starts no query

#### Scenario: The folder changes while a query waits
- **WHEN** the process of the conversation ends or its folder is replaced before its query has started
- **THEN** it starts no query

#### Scenario: The chat is closed during a query
- **WHEN** the chat that caused a query is closed or shows another conversation
- **THEN** the query ends in its own time and its answer serves the next chat in that folder
