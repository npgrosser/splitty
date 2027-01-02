# Spec Delta

## ADDED Requirements

### Requirement: Opening A File At A Place
When the user follows a link that names lines or a heading of a file, the window of the click SHALL show that place in the pane that opens for it on the Screen of the link, once it has read the file, also when that Screen has a pane for the file already. It SHALL read the file again before it shows a place in a pane that is shown again. The place SHALL come into sight in what the pane shows of the file: the rendered Markdown; the source, where its lines SHALL also be chosen; the diff or the changes, compared with the version that was read, and the source where these do not hold it; or the text being edited, where the cursor SHALL go there. A line beyond the end SHALL lead to the last one. A heading SHALL be found by the name that GitHub gives it, regardless of case, and in Markdown only. A place that is not there, and one in a rendered HTML document, SHALL leave the document where it is. A place SHALL be given up when the user follows another link to a file or to a place, and when the pane has not shown it within 30 seconds. Other windows, and panes for the file on other Screens, SHALL NOT move.

#### Scenario: A line of a source file
- **WHEN** the user follows a link to `/srv/src/main.rs:120`
- **THEN** the viewer pane shows line 120 of that file and has it chosen

#### Scenario: A heading of a file that is open
- **WHEN** a hidden tab shows `/srv/plan.md`, an agent has added the heading `## The goal` since, and the user follows a link to `plan.md#the-goal`
- **THEN** the tab comes to the front and shows that heading

#### Scenario: Another link before the pane is in sight
- **WHEN** the file of a link to `a.rs:120` has been read behind another tab, the user follows a link to `b.rs:5` and then chooses the tab of `a.rs`
- **THEN** that tab shows the file where it was

#### Scenario: A file without the heading
- **WHEN** the user follows a link to `plan.md#nowhere`
- **THEN** the file opens at its beginning
