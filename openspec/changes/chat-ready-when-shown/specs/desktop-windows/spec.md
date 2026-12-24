## ADDED Requirements

### Requirement: Say Calmly What Is Awaited
A surface of a window that has no content yet (a chat, a terminal, a Screen or a document) SHALL say what it waits for, in the same way everywhere, and only once the wait has lasted 150 ms. It SHALL NOT make a statement about content that has not arrived, such as that there is none.

#### Scenario: Content that is there soon
- **WHEN** the user switches to a Screen whose terminals are attached within 100 ms
- **THEN** no sign of waiting appears in between
