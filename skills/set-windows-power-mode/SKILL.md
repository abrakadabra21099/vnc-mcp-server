---
name: set-windows-power-mode
description: Set a requested Windows power mode over VNC, with optional theme, solid background, and display, sleep, or hibernation timeout changes.
---

# Set a Windows power mode

Use this skill when asked to set a Windows power mode such as **Оптимальная производительность**. Apply optional personalization and timeout changes only when the user supplies them.

## Inputs

- `power_mode` — required; the exact mode label to select.
- `theme` — optional exact theme name or `darkest-suggested`.
- `background_color` — optional solid color, or `random-bottom-row` to choose a random swatch from the bottom row.
- `screen_timeout` — optional timeout; use `keep-current` to preserve the displayed default.
- `sleep_timeout` — optional timeout such as `Никогда` (English Windows displays `Never`).
- `hibernate_timeout` — optional timeout such as `Никогда` (English Windows displays `Never`).
- `debug_mode` — optional; when true, describe the recognized screen, doubt score (1 = certain, 10 = very uncertain), and intended input, then wait for approval before each input.

Leave every optional setting unchanged unless its input is supplied. Do not store VNC credentials in the skill.

## Inspect the VNC screen

- Capture a fresh `vnc_screenshot` before input. Inspect its third-size image first; request `variant: "half"` from the same frame if text or controls are unclear, and `variant: "original"` only if half-size remains unclear. Use the `frame_id` to distinguish fresh frames from cached variants.
- If the Windows session is locked, use the `unlock-windows-screen` skill with the runtime credentials supplied for that machine. Continue only after a signed-in desktop or Settings page is visible.
- In debug mode, wait for the user's approval before every click, scroll, or key press. Otherwise proceed with the requested changes without redundant confirmations.

## Apply requested changes

For the combined workflow, make personalization changes first, then power settings:

1. If `theme` is supplied, open **Settings → Personalization → Themes**. For `darkest-suggested`, compare the suggested theme previews and select the darkest one.
2. If `background_color` is supplied, open **Фон** directly below **Темы**, choose the solid-color background, then select the requested color. For `random-bottom-row`, choose one swatch at random from the bottom row. Return to Settings after the choice.
3. Open **Settings → System → Power** and set **Power mode** to the supplied `power_mode`. If it already matches, leave it as is.
4. Expand **Screen, sleep, and hibernation timeouts**. Change only the requested timeout fields. To disable sleep or hibernation, choose **Never**. For `screen_timeout: keep-current`, preserve the displayed screen-off value.
5. If the required option is outside the visible portion of a dropdown, scroll inside that dropdown with `vnc_scroll`, then capture a fresh screenshot and confirm the desired option is visible before selecting it. Do not substitute another timeout.

Verify the requested values on a fresh screenshot when they are visible. Close Settings when finished. Keep the VNC connection open when the user intends to continue working in the same session.

## Example inputs

```text
power_mode: "Оптимальная производительность"
theme: "darkest-suggested"
background_color: "random-bottom-row"
screen_timeout: "keep-current"
sleep_timeout: "Никогда"
hibernate_timeout: "Никогда"
```
