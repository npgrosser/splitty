# Spec Delta

## ADDED Requirements

### Requirement: Keys That Are Held
A command that acts while its key is held SHALL end when the key or one of its modifiers is released, in any order, and when the window loses the focus. The repeats and the release of that key SHALL NOT reach the terminal.

#### Scenario: Both keys released together
- **WHEN** the user holds Alt+Shift+S and releases all three keys at nearly the same moment
- **THEN** the command ends once and the terminal receives no input

#### Scenario: Modifier released first
- **WHEN** the user releases Alt while S stays down
- **THEN** the command ends and the repeats of S reach neither the terminal nor a text field until S is released
