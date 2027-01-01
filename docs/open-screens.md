# Your open Screens on another device

You leave Splitty open on a computer, go somewhere else and continue there. Any Splitty that connects to that computer over SSH offers the Screens of the app that is open on it, with their programs, tabs, splits and history. There is nothing to prepare before you leave.

## On the other device

1. The computer has to be reachable with `ssh`, like every other [host](remote.md). On Windows the login has to end in the WSL distribution and the account that Splitty uses there.
2. Connect to it under **Hosts**. Its panel lists the Screens of its daemon and, under **Open in Splitty there**, those of the app.
3. Select one. It gets a group of its own, **Open on …**, below that of the host.

What you type reaches the same programs, and the app on the computer shows it as well. Detaching a Screen or losing the connection changes nothing there. After a lost connection the Screens come back for as long as the app is open.

**New Screen** at a host makes one in its daemon, which goes on when the app on the computer quits. A new tab or split in a Screen of the app belongs to that Screen.

Without a window, `splitty attach` lists the terminals of the daemon and of the open app and attaches to one of them, for example with `ssh -t HOST splitty attach`.

## On the computer

- A Screen that another device has open shows the name of that device in the drawer.
- Once it has left, a line below the workspace says until when it was there. Put it away with the × beside it.
- Quitting asks first while a device has one of the terminals open, and names it.

**Settings → Remote → Access from other devices** turns this off. That takes effect at once, in another Splitty that is open there within seconds, and a connected device loses the Screens. The daemon of the computer goes on serving its clients.

Without the app, for example over SSH, an empty file `reach-open-screens.off` beside `config.toml` (on Linux `~/.config/splitty/`) turns it off as well. Without that file it is on.

## Who gets in

Only somebody who can log in to your account with SSH. They can already run programs and read your files there. Splitty opens no port for this, and other accounts on the computer have no access.

People who share one account see each other's open Screens. Turn the setting off on such a computer.

A device can do everything in the Screens that you can. It cannot change the settings of the app, its hosts or its forwards.

## How long Screens last

- The Screens of the app end when you quit it, also for other devices. Those say so and keep the last picture until you close it. **Show host** beside that message leads to what is open there by then.
- After a crash of Splitty they go on for two minutes, and for as long as a device is connected. Open Splitty again in that time: the Screens return with their programs, and the hosts whose Screens were open are connected again. A desktop that brings Splitty down again and again is gone after two minutes.
- When the service ends while Splitty is open, for example because WSL was shut down, the window says so and keeps what it shows. **Restart Splitty** there starts the application again. If only the connection to the service broke, its Screens return.
- Work that has to outlast the app belongs in the daemon. Start it with `splitty daemon start`, and the app offers its Screens as [background Screens](remote.md#back-at-the-computer).

## Different versions

Both sides need a version that knows this. A host whose daemon is older names its open app once that daemon has been [updated](remote.md#remote-screens).

Screens that an earlier version has kept running after you quit (**Kept**) return with the next launch and stay until you close them. This version keeps none beyond a quit.

An earlier version that is started beside this one does not know the switch for the access. When it is off, it stays off.

### After an app update

Screens that return after a crash or from an earlier version keep the backend that runs their terminals. Compare **Version** and **Local backend** in **Settings → About**. If the backend is older, select **Older local backend** below the workspace and choose **Open new desktop**. The second desktop starts with the installed backend, and the original one stays open with its terminals. Both use the usual settings, including the hosts that are reconnected at start.

`splitty-gpui --fresh-desktop` does the same, on Windows `& "$env:LOCALAPPDATA\Splitty\Splitty.exe" --fresh-desktop` in PowerShell. For a custom WSL launch, give the updated executable and the other WSL options together.
