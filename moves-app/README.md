Moves
=====

Move and resize the window under the pointer without clicking. Hold ⌃⌥ and move
the pointer to move the window. Hold ⌃⌥⌘ and move the pointer to resize it.

This is a rewrite of [Moves](https://github.com/mikker/Moves.app) by Mikkel
Malmberg (MIT). The code is new and has no third-party dependencies. It is
built to keep the window as close to the pointer as the macOS Accessibility API
allows.

## Build and install

```sh
bazel build //moves-app
bazel run -c opt //moves-app:install
```

`install` copies the app to `~/Applications/Moves.app`, signs it with the first
"Apple Development" identity in the keychain, and restarts it. Signing with the
same identity each time keeps the Accessibility permission across reinstalls.

On first launch the settings window asks for Accessibility access (System
Settings → Privacy & Security → Accessibility). The app starts working as soon
as access is granted, with no restart.

Quit the original `/Applications/Moves.app` while this one runs, otherwise both
apps move the same window.

## Use

- No Dock icon and no menu bar icon. Open the app again (Spotlight, Finder) to
  show the settings window. The window has a Quit button.
- Settings: the modifier keys for move and for resize, resize from the corner
  closest to the pointer (off: always the bottom right corner), launch at login.
- Pressing any other key while the modifiers are held cancels the drag until
  all modifiers are released, so shortcuts such as ⌃⌥← do not drag a window.
- A window cannot be made smaller than 50 points, or than the app's own minimum.

## How it keeps up with the pointer

A window owned by another app can only be moved through the Accessibility API.
Each update is a blocking request to that app, so the window follows as fast as
that app answers. Everything else is kept out of the way:

- Two listen-only event taps run on their own thread: one for modifier keys and
  key presses, one for pointer movement. The pointer tap is enabled only while
  the modifiers are held, so the app does nothing while idle. Listen-only taps
  never hold up the pointer.
- The tap thread only records the latest pointer position. A second thread
  sends it to the window. Positions that arrive while a request is in flight
  replace each other, so the next request always carries the newest position.
- The window is found from the window server's list (`CGWindowListCopyWindowInfo`)
  and matched to its accessibility element by window number. The original walks
  the app's accessibility tree from the element under the pointer.
- If the target app has `AXEnhancedUserInterface` on, which can make an app
  animate moves requested through accessibility, it is switched off for the
  drag and restored afterwards.
- The app opts out of App Nap, and both threads run at user-interactive
  priority.

## Timings

Every drag logs how long the target app took:

```sh
log stream --predicate 'subsystem == "com.ayroblu.moves"'
log show --last 10m --predicate 'subsystem == "com.ayroblu.moves"'
```

The line has this shape (the numbers here are made up):

```
move Safari: lookup 2.1 ms, 143 updates, mean 3.4 ms, worst 9.8 ms
```

`lookup` is the time to find the window when the modifiers went down. `mean` and
`worst` are per update: the time the target app took to apply one move or
resize. If the window still trails the pointer and these numbers are high, the
delay is inside the target app.

## Differences from the original

- Defaults are ⌃⌥ to move and ⌃⌥⌘ to resize, bottom right corner.
- With "closest corner" on, the opposite corner stays fixed when the window
  reaches its minimum size. The original pushes the window along.
- Bundle ID `com.ayroblu.moves`, so it has its own settings and its own
  Accessibility permission. Settings are not migrated from the original.
- Not included: the menu bar icon, "require click", "bring to front", excluded
  apps, the `moves://` URL scheme with its window templates, and Sparkle
  updates.
