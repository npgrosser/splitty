# Proposal: open any web page in a pane

> Draft. Specs, decisions and tasks follow when it is next.

## Why

A page pane loads any `http` and `https` address that the user types into its address field. But the pane
itself comes only from a page of the pane's own machine: `splitty open https://example.com/` is refused, and a
link in a terminal or a chat opens in the system browser. Whoever wants a release page or a documentation
beside the terminal has to open some `localhost` page first and type the address there.

## What Changes

- `splitty open <url>` takes any `http` and `https` address. The pane names the address and loads it after a
  click of the user, as a page of a host that a program opens does today. A program can run the command too,
  and the CLI cannot tell it from the user.
- The menu of a link in a terminal and in a chat offers to open it in a pane, also for addresses elsewhere. That
  is the user's own click, so the page loads at once. A plain click still opens the system browser.
- The palette has a command for an empty page pane with the keyboard in its address field.

## To decide

- Which store of cookies and logins such a page has: the one of the machine whose pane it is opened from, as
  the address field has it now (`access-control`, PAGE-3), or one of its own for all addresses elsewhere.
- Whether the click can be remembered for a site, and where the user takes it back.
- What the pane says about a login: it is not the one of the system browser.

## Out of scope

- A browser for everyday use: no history, downloads, saved passwords or extensions.
- Linux, where the pane shows the address and "Open in browser".

## Architecture impact

None expected: the page pane, its record and its engines exist. A server of an earlier version refuses the
address, and the CLI says that it needs an update.
