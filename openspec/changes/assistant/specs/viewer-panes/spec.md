# Spec Delta

## ADDED Requirements

### Requirement: The Home In A Listing
With the list of a folder the service SHALL name the home folder of the user as whom it runs, without links, where there is one that a viewer pane can show. A window SHALL work without it, since older services do not name one.

#### Scenario: A host that is reached as root
- **WHEN** an explorer on a host where Splitty runs as `root` shows `/srv/shop`
- **THEN** the list names `/root` as the home
