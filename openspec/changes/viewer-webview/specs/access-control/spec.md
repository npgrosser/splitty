## ADDED Requirements

### Requirement: Pages Get Nothing Of Splitty
A client SHALL load a page of a page pane from its own address, in processes apart from the client's, and SHALL give it no more than a page in the system browser has:

- No route of Splitty SHALL serve or proxy a page. The client SHALL offer the page no objects, messages or scripts of its own and SHALL act on nothing that the page says except its address, its title and its requests to open a window.
- A page SHALL share neither processes nor stores with running documents (see Running Documents Are Isolated), and their rules SHALL stay as they are.
- Cookies, logins and other stored data of the pages of one host SHALL NOT be readable for the pages of another host or of the client's computer.
- A page SHALL navigate to `http` and `https` addresses only. It SHALL open no window in the client; an address for which it asks for one at the user's click SHALL be opened in the system browser. It SHALL start no program and no download.
- A page SHALL get no camera, microphone, location, notification or screen content, and SHALL NOT read the clipboard. It SHALL read only files that the user picks for it in the system's dialog.
- It SHALL NOT take the keyboard from where the user has put it, and while it has the keyboard the client's own shortcuts SHALL keep working.

#### Scenario: A page that looks for Splitty
- **WHEN** the scripts of a page look for objects and message channels of the app and request the addresses of Splitty's service
- **THEN** they find none, and the service answers no request of theirs

#### Scenario: Logins of two hosts
- **WHEN** the page of `vm1` has stored a login in a cookie of `localhost` and a pane shows a page of `vm2`
- **THEN** the page of `vm2` gets no such cookie

#### Scenario: A page asks for more
- **WHEN** a page asks for the camera, starts a download and opens a window without a click
- **THEN** all three are refused, and nothing appears outside its pane
