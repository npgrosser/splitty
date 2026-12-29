# Android preview

A client of hosts only (`crates/splitty-mobile`), under construction and not part
of a release; the newest build is in a prerelease of its own (below). It runs the desktop app's service without local terminals and
reaches hosts with an SSH client of its own.

- A window of at least 840 by 480 px shows the desktop app's own workspace
  (`splitty_gpui::embed`) with several hosts, agents and their chat, and
  requested port forwards.
- A smaller window shows the same workspace one terminal or chat at a time, with
  a list of the hosts, their Screens and terminals. Going through them leaves the
  layout on the host alone.
- Android's Back closes a menu or a page, leads from a terminal to the list and
  leaves the app from there.
- A key row with Esc, Tab, Ctrl, Alt and arrows comes with the software keyboard
  while a terminal takes the typing. On a phone in landscape the keyboard also
  takes the header's place.
- A lost connection is opened again by itself.

While a port is forwarded, a notification names it and keeps the app running, so
that a browser on the device can use the forward. "Stop" there ends all of them.
Without a forward the system may freeze the app soon after another one is shown.

A host lets the app in once its public key is in `~/.ssh/authorized_keys`
("Copy This Device's Key" in the menu for hosts), or with a password where the
host allows one. The private half is made in the Android key store and stays
there. Where the key store has lost it, the app says so and offers a new key,
which every host then has to get again. Earlier previews had other
keys, which the app deletes; hosts need the new one.

The device needs a screen lock. The app asks for a fingerprint or the device's
PIN, pattern or password when it starts, after five minutes in the background, and
before a login when the last answer, unlocking the device included, is more than
15 minutes old.

This protects the key of the device and no other way to a host. Two things are up
to the host:

- An SSH server that only a VPN such as Tailscale or WireGuard reaches is not
  exposed to everyone.
- After a device is lost, delete its line, which ends in `splitty-mobile`, from
  `~/.ssh/authorized_keys` on every host. Changing the line's end when adding it
  tells several devices apart.

## Build

The terminal library comes first. The script prints the prefix it built into:

```sh
ANDROID_NDK_HOME=<ndk> python3 scripts/bootstrap-libghostty-vt.py --target aarch64-linux-android
```

Then, with the Rust target `aarch64-linux-android`, the NDK, build-tools and a
platform installed:

```sh
GHOSTTY_VT_DIR=<prefix> packaging/android/build.sh --debug-key --release
```

`--debug-key` signs with a key made on the first run. `ANDROID_ABI=x86_64` builds
for an emulator, with a terminal library for `x86_64-linux-android`. `--check`
only lints the code for Android, as CI does for every change.

## Published preview

`.github/workflows/android.yml` builds the app for each release tag and replaces
the APK in the prerelease `android-preview`. It does not touch the release of the
tag. `build.sh --unsigned` makes the APK and `sign.sh` signs it on another machine,
so that no build dependency can reach the key. The signing key is made once and has to be kept: without it no installed app
can be updated.

```sh
keytool -genkeypair -storetype PKCS12 -keystore splitty-android.p12 -alias splitty \
  -keyalg RSA -keysize 4096 -validity 10000 -dname "CN=Splitty"
base64 -w0 splitty-android.p12 | gh secret set ANDROID_KEYSTORE_BASE64
gh secret set ANDROID_KEYSTORE_PASSWORD
```

## Without a device

`cargo test -p splitty-mobile` runs the SSH client and its connector against an
SSH server inside the test. `examples/probe.rs` opens a host through the app's
service without an interface.

## Emulator

An x86_64 system image needs access to `/dev/kvm`. The emulator reaches the
machine it runs on as `10.0.2.2`. It draws without a graphics card, so a frame
at a tablet's full resolution can take seconds on a busy machine;
`adb shell wm size 1280x800` with `wm density 160` keeps the layout and draws a
quarter of the pixels.

Under WSL the `adb` server can hang while it looks for USB devices. It starts
with `ADB_USB=0 ADB_LIBUSB=0 ADB_MDNS=0 ADB_MDNS_OPENSCREEN=0 adb nodaemon server`.

The backend's unit tests run on a device: build them with
`cargo test -p gpui_platform_android --lib --target x86_64-linux-android --no-run`
and the linker settings of `build.sh`, then push and start the test program.

## Known limits

- Android keeps Ctrl+Space of a hardware keyboard for switching its language.
  The key row's Ctrl followed by Space reaches the terminal.
- The host needs an installed Splitty. The app carries none to install or update
  there.
- There is one window. Ports of the device are not shared with hosts.
- A confirmed host key cannot be removed in the app yet. After a host got a new
  key, only clearing the app's data lets it in again, which also makes a new
  device key.
- Before Android 13 the list of recent apps shows the last picture of a locked app.
- Dead keys of a hardware keyboard type nothing yet. AltGr follows the layout.
- The small layout shows no documents (viewer panes), and it moves nothing
  within a Screen.
