## ADDED Requirements

### Requirement: Plugin For Claude Code In New Terminals
The server SHALL add the folder of its plugin for Claude Code, `claude-plugin` in the run directory, to `CLAUDE_CODE_PLUGIN_DIRS` of a new session while that plugin is offered and `agents.enabled` is on. It SHALL keep the folders that the variable already names, in their order and in front of its own, and SHALL name its own folder once. The plugin SHALL be offered only while the Claude Code that is installed now has run successfully with it within the last 65 minutes. It SHALL be withdrawn when Claude Code refuses it, gives no answer or is not found, and an answer SHALL not undo that of a later question. A change of the system clock SHALL not prolong an offer. A session that starts a program in place of a shell SHALL name the folder only if that is an absolute path to the program that has run successfully with it. The folder SHALL be named only while it holds nothing but the plugin, and a withdrawal SHALL remove nothing else. Without an offer, a new session SHALL not name the folder. Splitty SHALL not write to the settings of Claude Code.

#### Scenario: The user has folders of their own
- **WHEN** the server starts a session with `CLAUDE_CODE_PLUGIN_DIRS=/home/me/plugin` in its environment while the plugin is offered
- **THEN** the session's value is `/home/me/plugin` followed by the plugin's folder

#### Scenario: A policy forbids such plugins
- **WHEN** the installed Claude Code exits with a failure because the variable has a value
- **THEN** the plugin is withdrawn, and new sessions do not name its folder

#### Scenario: The integration of agents is off
- **WHEN** `agents.enabled` is off
- **THEN** new sessions do not name the folder

#### Scenario: Claude Code is not installed any more
- **WHEN** no Claude Code is found, or another version has taken its place and was not asked yet
- **THEN** new sessions do not name the folder

#### Scenario: Two installations of Claude Code
- **WHEN** one installation accepts the plugin and Splitty's launcher starts another one
- **THEN** the session of the launcher does not name the folder

#### Scenario: A managed job starts Claude Code
- **WHEN** a managed job starts a script, a bare name or a relative path
- **THEN** its session does not name the folder

#### Scenario: Nobody renews the offer
- **WHEN** no part of Splitty has asked Claude Code for longer than 65 minutes
- **THEN** new sessions do not name the folder

#### Scenario: Something else is in the folder
- **WHEN** the folder holds another file or is a link
- **THEN** new sessions do not name it, and a withdrawal leaves the other file there
