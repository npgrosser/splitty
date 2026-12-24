# Proposal

## Why

A swipe on a touchpad over the tabs changed one tab for every 48 pixels, and its momentum counted too. One swipe often went a tab too far. Over the Screens of the Drawer one swipe is one step already.

## What Changes

- One swipe over the tabs changes one tab, whatever its length and momentum. The next one needs a new contact of the fingers, or a short pause where the platform reports none.
- A swipe that has done its step does no other one, also over other tabs or Screens and after an interruption. That holds for Screens too.
- A mouse wheel steps with each event as before.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `client-connections`: a swipe is one step for Screens and tabs.

## Impact

`crates/splitty-gpui/src/workspace/drawer.rs`.

## Architecture impact

None.

## Decisions

- A swipe over tabs counts from 24 pixels on (provisional, tbd). Screens react at once. The strip of the tabs also scrolls sideways, and such a motion is rarely level.
