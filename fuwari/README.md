Fuwari
======

Floating screenshots that stay on screen like sticky notes. Press ⇧⌘7, select
part of the screen, and the capture floats above every window and Space in the
exact place it was taken.

This is a rewrite of [Fuwari](https://github.com/kentya6/Fuwari) by Kengo
Yokoyama, covering the features of the
[ayroblu/Fuwari](https://github.com/ayroblu/Fuwari) fork (branch
`ux-improvements`, commit `453662a`). The icons and the Japanese translation
come from the original; the code is new and has no third-party dependencies.

## Build and install

```sh
bazel build //fuwari
bazel run -c opt //fuwari:install
```

`install` copies the app to `~/Applications/Fuwari.app`, signs it with the first
"Apple Development" identity in the keychain, and restarts it.

Captures need the Screen Recording permission for Fuwari (System Settings →
Privacy & Security → Screen & System Audio Recording).

## Features

- Menu bar icon with About, Preferences, Capture and Quit. No Dock icon.
- Global capture shortcut, ⇧⌘7 by default. Change or clear it in Preferences.
- Capture uses the macOS selection tool (`screencapture -i`): drag to select, or
  press Space to pick a window.
- The capture opens where it was taken. If macOS does not report the position,
  it opens centred on the pointer.
- Preferences: launch on login, opacity while dragging, capture shortcut. The
  first launch asks whether to launch on login.
- English and Japanese.

A floating capture responds to:

| Input | Action |
| --- | --- |
| Drag | Move |
| Drag an edge | Resize, shows the scale |
| Scroll | Change opacity, 10% to 100% |
| ⌘C | Copy to the clipboard |
| ⌘S | Save, with a choice of format |
| ⌘+ / ⌘− | Zoom in or out by 25%, from 25% to 250% |
| ⌘R | Reset to the original size |
| ⌘W, ⎋, double click, or the × shown on hover | Close |
| Right click | Menu with the same actions |

## Differences from the fork

- Built with Bazel. Carthage, the Xcode project, the xibs and the libraries
  Magnet, KeyHolder, Sauce and LoginServiceKit are gone. The hotkey comes from
  `//sherlock-app/hotkey`, launch on login from `SMAppService`.
- The capture position is read from the `kMDItemScreenCaptureGlobalRect`
  attribute that `screencapture` writes on the file. The fork parsed a
  `captureRect = …` log line that `screencapture` no longer prints on macOS 26.
- A capture is a non-activating panel: it takes keyboard focus without making
  Fuwari the active app.
- Zooming keeps the capture centred, including next to the menu bar.
- Bundle ID `com.ayroblu.fuwari`, so it has its own preferences and
  permissions. The capture shortcut is not migrated from the original app.
- Not included: Send to Gyazo. The fork ships without Gyazo API credentials, so
  the menu item only showed an error.

## Not taken from upstream

Upstream [v1.0.0](https://github.com/kentya6/Fuwari/releases/tag/v1.0.0) added
these after the fork point:

- Show a capture on all Spaces or only the current one (⌘K / ⌘L, a button on the
  capture, and single or double press of the shortcut).
- Move a capture with the arrow keys, ⇧ for 10 points.
- Reset Window (⌘0) back to the original position and size.

## Licence

MIT, see [LICENSE](LICENSE).
