# Known Issues

## Copied files cannot be pasted under X11 (Linux)

**Status:** Not implemented in the app.

Under Wayland, Ctrl+V in a terminal takes files that were copied in a file
manager, and pictures that an image viewer such as GNOME's copies as a file.
Under X11 the app reads only their names, and pastes those as text. A picture that
is in the clipboard itself, such as a screenshot, works under both.

**Workaround:** Drop the file onto the terminal.

## Middle-click paste of a terminal selection (Linux)

**Status:** Not implemented in the app.

Linux middle-click paste reads a separate buffer, `PRIMARY`. The app copies a
terminal selection only with **Copy** (Ctrl+Shift+C, the context menu) and
writes it to the clipboard (`CLIPBOARD`), not to `PRIMARY`. A middle click in
a terminal goes to a program that asked for mouse reports and pastes nothing
otherwise.

**Workaround:** Paste with Ctrl+Shift+V.
