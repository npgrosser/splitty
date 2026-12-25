# Design

## Context

An HTML file in a viewer pane has two views. The rendered one is text and layout without scripts, styles or loads. The other one runs the document in the system's web engine (`crates/splitty-gpui/src/web_view.rs`: WebView2 on Windows, WKWebView on macOS, none on Linux), cut off from everything but itself. Until now the user chose the second one with a click, for one document in one pane.

The click did three things besides asking. It made sure that somebody wanted the keyboard in the document, that only a few documents ran, and that the file was finished. A document that runs by itself needs an answer to each of them.

## Goals / Non-Goals

**Goals**

- An HTML file looks like itself at once, without a flash, a lost key or a crowd of engine processes.
- Comments stay as near as before, and lead back to the same state of the page.
- The isolation of a running document does not change in any point.

**Non-Goals**

- An engine for Linux.
- Comments on the running page itself.
- Links in documents, and what a running document may do.

## Decisions

### Who starts, and when

`Workspace::sync_running` goes through the viewer panes before each frame, like `sync_pages`. It starts a document whose pane is in sight, once for each document in a pane (`Choice::decided`). What the user or the service has decided since then stays: a document that was stopped is not started again, and one that began in the rendered view because of a review does not jump away when the review ends.

In sight means what already decides whether a file is read again: a visible window, its Screens in front, the active tab of each group. While the Settings are open nothing new starts.

Nothing starts before the settings of the service are there. Otherwise a window would run documents for a moment whose user has turned that off.

`run` does not select the pane. Only the button does, since whoever clicks wants to use the document. The keyboard follows GPUI's focus as before (`settle_web_keyboard`), and a covered document never has it.

### The rendered view stays until there is a picture

The engine is created and sized in the place of the rendered view, behind it, so that the document finds its real size while it loads. The rendered view is opaque and takes the mouse. It leaves once the engine has painted.

"Loaded" is too early for that. In the first trial the pane was empty for a quarter of a second between the end of the load and the first picture of a new engine process. WebView2 tells of the first paint through its DevTools interface (`Page.lifecycleEvent`, `firstPaint`), which the app reads and the document cannot reach. A document that has nothing to paint would wait for ever, so one second after the load counts as well. WKWebView has no such signal, and there the end of the load decides.

A document that nobody asked for and that fails before it has shown anything leaves the rendered view as it is, with "Run scripts" on offer. A message in its place would take away what could be read.

### How many

Measured on Windows: the engine's shared processes take about 150 MB of private memory once, a small report 20 MB in a process of its own, a report with 4 MB of data 50 MB. Starting takes 0.8 s for the first one and 0.2 s for a further one.

Eight run by themselves in a window. That is more than fit side by side, and about 300 MB. The one that has been out of sight for longest makes room and starts anew when it is seen again, which loses its state. One behind its comments keeps its rendered view then. A document that the user has run neither counts nor ends, as nobody else may decide about its state.

### Comments and back

Opening the comments covers the running document with its rendered view (`Cover`). It is not stopped, so its state is there after "Show page". A review that begins to be waited for covers it once; closing the comments does not lift that, because the user has not asked for the page. The button in the bar has three names for its three meanings: "Run scripts", "Show page", "Stop scripts".

A selection in the rendered view was no passage so far: the toolkit records no source positions for HTML. `annotations/html.rs` reads the source once more, for its text between the tags. A wrong place is worse than none, since an agent would change the wrong line. So there is a passage only if that text is the same as the one that the toolkit has rendered, character by character without white space, and the selected words are in it exactly once. Equal texts alone do not prove equal places: the toolkit leaves out some words, such as a table's caption, and shows others that belong to nobody, such as a script in a table cell. One can stand in for the other. So everything that the toolkit may show has to be in the text that is read here. Then both are equal only if nothing is missing on either side, and each character is the same one. A script or a style therefore counts as left out only directly in the document, with no element open around it, and a document that has one elsewhere has no passages. The same goes for a `<q>`, which the toolkit adds marks to, for a caption, and for parts that a parser reads by rules of their own, such as `<noscript>`, `<textarea>` or broken comments. The search happens between two frames and leaves out sources of more than 256 KiB.

### Whole versions only

A file that is written in steps has versions that no one meant. The document gets a new version when a read that began half a second or more after its arrival finds the same one. The time counts from the arrival, since a version can take long to get here from a host. A writer may pause for longer, for example a build that collects data, so a version that lacks the final `</html>` of the one before waits for five seconds without a change. A file that never comes to rest is shown with the first whole version that arrives five seconds after the first one that was held back. The first version of a file is not held back, and neither is one for a document that has ended.

A read that a write interrupts fails with `changed`. It says nothing about the document, which keeps running. The same holds for content that is no text, such as the zeros of a file that is filled later. When that has come to rest, the document ends, and the next one that can be shown starts by itself like the first.

An answer belongs to the file that the pane's record named when the read was sent. When the record has moved on since, the answer is dropped and the file is read again, and what runs is what was read under the name of now.

### A change of a setting counts from the click on

The settings that a window has read are older than what the user has just changed. A change counts while it is on its way, and after the service has confirmed it until the settings have been read again, for every setting. Otherwise a document that was just turned off would run once more in between.

"Off" goes further and belongs to the app (`workspace/html_off.rs`). Each window reads its own settings, and a window that opens starts with those of the others, which are from before the click. So "off" counts for all windows from the click on, until there are settings that were read after the service's answer and say "on". The numbers that the client gives to changes and reads tell that order. It does not matter what the answer was, since a refusal or a lost answer does not say what is stored. Only a change that was never sent ends at once. The other direction needs none of this: a window that learns late of "on" runs a file late.

A window that opens later starts with what the others show. The application keeps the latest of it from every update that a window reads, also from those that come behind another one in the same batch.

### What the rendered view can do and the engine cannot

| | Rendered view | Engine |
| --- | --- | --- |
| Copy, select all | yes | yes |
| Scroll with keys | no | yes |
| Zoom of the app | yes | yes |
| Search | no | no |
| Passages for comments | yes | no, "Comments" leads to the rendered view |
| Colors of the app's theme | yes | only light or dark, and only if the document follows it |
| Files above 2 MiB | source only | yes, up to the 8 MiB of a viewer |
| Reading position of a new version | kept | kept |
| Screen reader | as the rest of the window | not on Windows |

A document without styles is white in a dark theme now, as in a browser.

## Security

The click was one layer. From now on any program that can write an HTML file and call `splitty open`, on this computer or on a connected host, runs scripts in the engine while the user only looks. What remains is the isolation: the document's own headers, the refusals of the app and the engine's processes. None of it asks the user for anything, and none of it changes. The hostile document of `tests/web_view.rs` runs against the real engine as before.

What gets easier for an attacker is using a flaw of the engine, and showing something in a pane that looks like Splitty. The pane keeps its bar with the path of the file above every document. Whoever wants the click back turns `viewer.runHtml` off.

## Alternatives

- **Run only files of this computer.** The files of a host are what agents there produce, and the isolation does not depend on where a file comes from.
- **Ask once for each file.** That is the click again.
- **Suspend documents that are out of sight.** WebView2 can, but a suspended document keeps its memory. The limit frees it.
- **One engine process for all documents.** Then one document that hangs would hold up the others.

## Risks

- A document can use the processor while it is in sight. It has a process of its own, and "Stop scripts" ends it.
- A file whose writer pauses for more than half a second and ends each part with `</html>` shows its parts.
- macOS: no paint signal, so a short gap at the start is possible. That a new version keeps its reading position there is provisional until a Mac has shown it.

## Architecture impact

`architecture/gpui.c4`: the relationship from `gpui_workspace` to `gpui_web_view` no longer says "when the user asks". No new component or relationship. `docs/architecture.md`, "Viewer panes": who starts a document and whole versions.

## Provisional decisions

All of 2026-12-25, provisional, tbd.

- **HRD-1:** HTML files run by themselves, also those of a host, with a setting that is on. It replaces the click of VSH-1.
- **HRD-2:** eight documents run by themselves in a window; the one out of sight for longest makes room and loses its state.
- **HRD-3:** a document with open annotations or a waiting review starts in the rendered view, and comments cover the page instead of ending it.
- **HRD-4:** a new version is shown after half a second without a change, or five where its end is missing.
- **HRD-7:** a selection in rendered HTML is a passage only where its place in the source is certain; otherwise the comment is a general one, or the user chooses lines of the source.
