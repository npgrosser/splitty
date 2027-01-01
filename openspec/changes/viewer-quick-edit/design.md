# Design

## Context

A viewer pane reads its file with `viewer.read` over the connection of its window, in chunks that name the version of the file (size, time of change, inode). It reads again every two seconds and shows what is new. The service writes no file of the user so far: uploads are new files in a folder of its own, and copies are written by the app on its own computer.

Coding agents change the same files. An editor here has to expect that, more than one that a person works in alone.

## Goals / Non-Goals

**Goals:** change a small text file where it is shown, on this computer and on hosts, without losing anybody's work. Create one beside it.

**Non-Goals:** an IDE. No language server, no search over a project, no renaming, moving or deleting, no merge of two versions.

## Decisions

**QE-1. One message writes the whole file.** (provisional, tbd) `viewer.write` carries `requestId`, `paneId`, `text` and the `version` that the window has loaded. The answer is `viewer.written` with the new version, or `viewer.failed`. The limit is 1 MiB of text: larger files are no work for a field, and one message needs no state between chunks. Alternative: chunks as in reading, which would leave half a write behind when a connection ends.

**QE-2. The version decides.** The service opens the file, compares its version and answers `changed` when it is another one. It compares once more right before the new content takes its place, and whether the name still leads to the same file. What happens in the moment between cannot be excluded without locks that no agent knows of. To save over a changed file the window reads that version first and then names it, so that the user has decided about what is there and not about what was there. When it changes once more before they choose, the question says so and a choice that was made for the version before does nothing.

**QE-3. Replace in one step where that keeps the file what it is.** (provisional, tbd) The text goes to a new file in the same folder, with the permissions of the old one, and takes its name. Nobody reads half of it, and a full disk leaves the old one. A symbolic link stays: its target is replaced. Where replacing would change more than the content, the service writes into the file itself: it has several hard links, belongs to somebody else, has an access list or other attributes, or the folder takes no new file or gives new ones an access list of its own. Alternative: always in place, where a crash can leave half a file.

**QE-4. Text stays what it was.** Only UTF-8 without NUL can be edited, and only with lines of at most 20,000 bytes, since the field lays out a changed line as a whole. Line ends and a byte order mark are kept: the field works with `\\n`, and saving puts back what the file had. A file that mixes line ends keeps those of its first line, and the pane says so before the first change is saved. The last line end is neither added nor taken.

**QE-5. Only the user saves.** No other message, no automatic saving, no control API, no socket of a program in a pane. A pane names the file, and only the window of that pane writes. The assistant gets no action for it, and keys of the app do nothing there without the field having the keyboard.

**QE-6. The draft belongs to the application.** (provisional, tbd) It is kept in memory with the pane, also while another tab is in front or the connection is gone, and is not written anywhere. Closing asks, in the same question as for running programs, and offers to save first. Enter takes that answer, since it loses nothing. A pane can also go without one: a command closes it, or its Screen moves to another window. Then the text is kept by host and path, and the next pane that shows the file has it again. A crash loses it. Alternative: keep drafts on disk, which would spread the content of files that may hold secrets.

**QE-7. A new file is a write with no version.** `viewer.write` with `create: true` and a `browse` that names a child that does not exist. It fails with `exists` otherwise. The name is a plain one, as in a listing: no separator, not `.` or `..`. The folder is the one that the message names, as in a read: only the window knows where the user is, since going up and down is its own matter. Without `browse` it writes the file of the pane again after that has gone. Folders are not created.

**QE-8. The field is that of the library.** It has selection, undo, clipboard, search and line numbers. The colors are those of the source view: a line is colored by itself while it is typed in, and the whole text once the user pauses, since the parser always begins at the top.

**QE-9. A lost answer is looked up.** When the connection ends during a save, nobody knows whether it was written. Until then the text counts as not saved, also after an undo to what was there before. The window reads the file again: if it holds what was sent, it was saved. Otherwise the user is told to save again.

**QE-10. One place to edit.** A preview in a folder is replaced with each click on a name. So *Edit* opens the file in a tab, and no draft hangs on a row of a list.

## Risks / Trade-offs

- An agent writes between the last comparison and the replacement → its change is lost. The window is some microseconds, and the same holds for every editor.
- A program holds the old file open, such as one that follows a log → it keeps the old inode after a replacement. Files that are followed like that are no target of an editor of configuration and prose.
- A file with secrets is shown in an app → that was possible before. Its permissions are kept, and the temporary file has them from its first byte.

## Migration Plan

An added capability. A service that does not announce it has panes without *Edit*. Nothing stored changes.
