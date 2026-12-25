## ADDED Requirements

### Requirement: Plugin For Claude Code In New Terminals
The server SHALL add the folder of its plugin for Claude Code, `claude-plugin` in the run directory, to `CLAUDE_CODE_PLUGIN_DIRS` of a new session while that plugin is offered and `agents.enabled` is on. It SHALL keep the folders that the variable already names, in their order and in front of its own, and SHALL name its own folder once. The plugin SHALL be offered only after the installed Claude Code has run successfully with it, and SHALL be withdrawn when Claude Code refuses it. Without an offer, a new session SHALL not name the folder. Splitty SHALL not write to the settings of Claude Code.

#### Scenario: The user has folders of their own
- **WHEN** the server starts a session with `CLAUDE_CODE_PLUGIN_DIRS=/home/me/plugin` in its environment while the plugin is offered
- **THEN** the session's value is `/home/me/plugin` followed by the plugin's folder

#### Scenario: A policy forbids such plugins
- **WHEN** the installed Claude Code exits with a failure because the variable has a value
- **THEN** the plugin is withdrawn, and new sessions do not name its folder

#### Scenario: The integration of agents is off
- **WHEN** `agents.enabled` is off
- **THEN** new sessions do not name the folder

#### Scenario: Claude Code is not installed
- **WHEN** no Claude Code is found
- **THEN** new sessions do not name the folder
