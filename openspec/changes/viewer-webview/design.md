# Design

## Context

A viewer pane shows a file or a text. HTML can run its scripts in the system's web engine (`crates/splitty-gpui/src/web_view.rs`: WebView2 on Windows, WKWebView on macOS, none on Linux). The engine's view lies beneath the window's own content, and focus, shortcuts, menus in front, clipping and dragging are solved. Its rules are those of a document without an address: every request, navigation, window and permission is refused, on Windows also by engine arguments that hold for the whole engine process.

A link to `localhost` in a terminal of a host already opens a forward and then the system browser (`remote-screens`, Native Forwarded Browser Activation). A click in a chat and the port lists use the same way.

An earlier version showed web applications through a proxy on Splitty's own origin, where their scripts could reach the terminals. That way stays closed: no address of Splitty serves or proxies a page.

## Goals / Non-Goals

**Goals**

- A development server's page beside or in front of the terminal that runs it, on this computer and on a host, with its own hot reload.
- The page finds nothing of Splitty, and what a program on a host opens waits for the user.
- An older window or service neither fails nor loses anything because of such a pane.

**Non-Goals**

- A browser for everyday use. There is no history, download, password or extension support, and "Open in browser" is always at hand.
- An own engine for Linux.

## Decisions

### The record is a text with an address

In the record a page is a `text` document whose text is its address, marked with `page`: `{"kind": "text", "title": "localhost:5173", "text": "http://localhost:5173/", "page": true}`. A `kind` of its own would be the obvious choice, but a window that does not know a `kind` refuses the whole Screen, and a service that finds an unknown one in its stored workspace starts with an empty one. As it is, an older window shows the address as text, and an older service keeps the pane as that text.

`open_viewer` does use a kind of its own, `{"kind": "page", "address": "http://localhost:5173/"}`. There a refusal is what is wanted: a service that knows no pages rejects the op instead of opening a text, and the CLI can say so without asking for capabilities first. The service checks the address and makes the title from it. Windows look for `viewer-pages-v1` before they offer to open a page.

### `localhost` means the machine of the pane

The address in the record, in the pane's field and in messages is the one that holds on the pane's machine. The window translates it. On this computer nothing changes. For a host, a loopback address with port P becomes `http://localhost:<L>` with the local port L of the host's forward of P, and the window opens that forward first if needed. Every address that the page reports goes the other way.

A page of a host that navigates to another port of `localhost` means the host again, so the window stops the navigation, opens a forward for that port and goes there. WebView2 asks a server for a page already while the app decides, so there the window answers the refused request itself. Requests of a page to other ports are beyond the window: they reach the computer that the window runs on, as in the system browser. They work where the port is forwarded under its own number, which is what a forward tries first.

### A page lives as long as its forward

Once a forward has ended, any program can listen at its local port, and a page or a reload would hand it the cookies of the host. A window learns of that from the service's list, and it does not see every list: a forward can end and another one take its port in between. So the service gives each forward a name of its own (`ForwardInfo::id`), which stays while the forward is built anew, and everything that depends on a forward names it. Nothing has to be taken back then, and it does not matter how many lists a window has missed.

- **The page.** A pane keeps the forwards that its engine may have gone through (`Ways`), from the moment that it sends the engine there. When one of them is gone from the list, the page ends, also while nobody looks. Where the engine says that it is does not count: it tells late, and a page can hide it. That ends a page as well that has long gone elsewhere, which is rare and costs one load.
- **The user's word.** It counts at the click, for the forward that the port has then or for the one that the click has the service open. The service's answer names that one (`ForwardResult::forward`), and from then on every page of the port may load through it (`Opened`). Nothing but such a click opens a forward for a page. A pane keeps no word of its own, so none can be used later, whatever has happened while nobody looked. Who stops the forward thereby takes the word back.

A service of an earlier version gives no names. Its forwards are told apart by their ports, so there a word also holds for a later forward with the same local port.

The alternatives were to keep the page and to look for its way only when it needs the server, but the scripts of a page ask at any time, and the window does not hear of it; to compare each list of forwards with the one before it, which misses what happens in between; and to keep the word in the pane until there is a forward, which also takes one that somebody else has opened later.

A page also ends with its pane. After a new connection to its host the window knows no pane until the picture of its Screen is there, so a page remembers its Screen. It stays until that Screen comes back without it or is gone, and no other Screen can hold it up.

### One engine module, two sets of rules

`web_view.rs` keeps the lifecycle, focus, keys and look for both. What an engine loads becomes `Content::Document` or `Content::Page`, and the engine applies the rules of the one or the other. A page needs an engine process of its own on Windows, because the arguments that close the network hold for a process; its folder is another one. The rules of documents do not change.

A page may load anything from anywhere, as in a browser. The window refuses:

- every bridge between page and app: host objects, messages, scripts of the app in the page;
- new windows. A link that asks for one opens in the system browser, at a click only;
- downloads, and programs of other schemes;
- camera, microphone, location, notifications, screen content, and reading the clipboard. Writing to it is allowed at a click;
- navigation to anything but `http` and `https`.

What an engine offers by itself stays: on Windows a page's dialogs, its choice of a file, the engine's own page for an error such as a certificate, and its developer tools. WKWebView has none of these unless the app adds them. There a page's `confirm` is answered with no, an error is named by the pane, and the tools are those of Safari. That is a limit to be named, not a decision.

### Every host has a store of its own

Cookies do not know ports, and everything a window shows of its hosts lives on `localhost`. With one store the page of one host could read the login of another. So each host has a profile of its own, and this computer has one. Profiles stay when the app ends, so that a login lasts. macOS keeps named stores since version 14; before that each lasts until the app ends.

### What a program opens on a host waits for a click

A page of a host runs on the user's computer, in an engine that can reach what a browser there can reach. In the system browser a click stands before that. A program on a host could otherwise start one at any time with `splitty open`. The pane therefore names the address and loads it after a click. The answer holds for the port as long as its forward lives. A page that the user opens needs no further question. Neither does one that a program on this computer opens, since that program could start the browser itself.

A page can lead to another port of its host by itself. That opens a forward, and the port may be of somebody else on that host, so it asks as well. A click of the user on a link is an answer. WebView2 tells a click from a script. It also counts whatever the app has it load as the user's own, so a redirect is none. WKWebView names a click that a script has made like a real one, so on macOS each new port asks. Elsewhere in the web a page goes as in a browser, or no login through another site would work.

### The page waits for its server

Development servers start slowly and restart often. A page that cannot be reached is no error for the user to handle: the pane says that the address does not answer and tries again, after one second at first and every five seconds later, as long as it is in view. It does not repeat a request that is still open: the first page of a development server can take long. A page that has loaded stays as it is when its server goes, since its own script notices that and reloads.

### No engine

On Linux the pane shows the address and "Open in browser". Opening stays the user's click there as well.

## Risks / Trade-offs

- [A page of a host attacks services on the user's computer or network] → the same as with a forward in the system browser; nothing loads from a host without a click. Named in the documentation.
- [The engine shows a page over the pane's own controls] → it is composited beneath the window's content, and clipped to the pane.
- [Logins in a second store] → named; "Open in browser" uses the browser's own.
- [macOS can only be tested on a real Mac] → the engine test runs there in CI, with a server of its own.
- [Memory of many pages] → a page loads when its pane is first shown and ends with the pane.

## Provisional decisions

- **PAGE-1** (provisional, tbd): the address field takes any `http` and `https` address, `splitty open` only those of `localhost`. Alternatives: only `localhost` everywhere, which breaks logins that lead elsewhere and back; or any address for programs too.
- **PAGE-2** (provisional, tbd): what a program on a host opens is loaded after a click, which holds for the port as long as its forward lives and the app runs. A page that goes to another port by itself needs one as well. Alternatives: at each opening, or never.
- **PAGE-3** (provisional, tbd): each host has a lasting store of cookies and logins of its own. Alternative: a store that is empty at each start.
- **PAGE-4** (provisional, tbd): links that ask for a new window open in the system browser. Alternative: another tab in the pane's group.
- **PAGE-5** (provisional, tbd): the engine does not ask a service whether an address is known to be harmful. Alternative: the engine's own check, which sends addresses to its maker.
