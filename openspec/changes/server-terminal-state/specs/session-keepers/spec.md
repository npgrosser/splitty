## ADDED Requirements

### Requirement: Confirmed keeper resizes
A keeper offering checked resize SHALL report success or failure in order with its recorded output. The daemon SHALL apply confirmed sizes once, leave the prior size in force on failure and use legacy resize with older keepers.

#### Scenario: Keeper result
- **WHEN** a controller requests a checked resize
- **THEN** the keeper returns the matching result and only a successful resize updates the session grid
