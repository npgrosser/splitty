## MODIFIED Requirements

### Requirement: One-shot local agent tabs
For local Linux, macOS and WSL terminals the desktop SHALL offer installed Claude Code, Codex and Antigravity launchers advertised by the local service. A launch SHALL create one interactive terminal tab and open its session view using the usual binding rules. A permission bypass SHALL require a separate expert gesture and explicit confirmation for each launch.

#### Scenario: An installed agent is selected
- **WHEN** a local terminal's new tab menu starts an advertised agent
- **THEN** the CLI starts where a new tab of that terminal does (see `workspace-model`, Split Session Inheritance) and Chat and Terminal address the same PTY without sending a prompt

#### Scenario: Confirmation is dismissed
- **WHEN** a bypass confirmation closes without approval
- **THEN** no launch occurs and subsequent ordinary launches have no bypass flag

#### Scenario: A window connects to an older service
- **WHEN** the profile response omits launchers
- **THEN** ordinary shell tabs remain available without agent launch choices

#### Scenario: A Mac starts with a minimal application environment
- **WHEN** the local service finds an installed agent in a supported absolute application or user bin directory
- **THEN** the desktop can open that executable in its own local terminal without running a user startup script for discovery
