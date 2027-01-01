# Spec Delta

## ADDED Requirements

### Requirement: Tab Confirms In The Assistant's Panel
While a field of the assistant has the keyboard, Tab SHALL do what Enter does there: send what was written or agree with what is asked. It SHALL NOT reach a terminal, move the keyboard to another control or write a tab character. A key that stays down SHALL count once.

#### Scenario: Tab stays down
- **WHEN** the user sends a request with Tab, keeps the key down, and a question appears
- **THEN** the repeats of the key do not agree to it
