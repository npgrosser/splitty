# Desktop waits after a crash

## Why

When the desktop application crashes or loses the connection to its private helper, the helper ends every Screen that is not kept, within moments. Those are the terminals that nobody had thought of before. The application offers to start again (`restart-after-service-loss`), but then finds only kept Screens.

## What Changes

- A desktop whose application is gone without having quit goes on with all of its Screens for two minutes. The next ordinary launch in that time gets them back with their processes, kept or not.
- An application that quits says so on its connection. Its desktop ends what is not kept at once, as before.
- After the two minutes the desktop ends as if the application had quit. Kept Screens stay.
- An application that is lost again within ten seconds does not start the time anew. A desktop that brings its application down is gone after two minutes, and the next launch is a fresh one.
- Where several desktops are without an application, a launch gets one that waits for its own before one that was left with kept Screens.

Out of scope: a reconnect of the open windows without a restart, a setting for the time, a notice in the window about the time that is left, and the backend for tests that has no helper (`desktop-backend`), which still ends with its input.

No roadmap milestone.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `screen-handoff`: whether a Screen that is not kept ends with the application depends on whether that has quit. A new requirement describes the wait.
- `server-modes`: the requirements for hosting on macOS, Linux and Windows speak of quitting, and starting again brings back more than kept Screens.

## Impact

- `crates/splitty-server`: the lifetime of the private helper, and the order in which a launch asks the helpers that are there.
- `crates/splitty-remote`: the application's end of the connection to its helper says that it quits.
- `crates/splitty-client-core` and `crates/splitty-gpui`: the worker and the end of the application tell a quit from a failure.
- Transport: the application sends the closing control frame that exists already. No new frame, field or version.
- The private socket of a helper: the claim of a launch has a new optional field. Helpers of earlier versions refuse it and are then asked as before.
