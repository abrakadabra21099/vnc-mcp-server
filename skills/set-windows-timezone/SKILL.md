---
name: set-windows-timezone
description: Set or check a Windows time zone specified by the user, including over VNC.
---

# Set a Windows time zone

Use this skill when the user asks to set or check a Windows time zone.

## Required parameter

- `timezone`: the target zone, supplied as a Windows Settings label, IANA time zone ID, or unambiguous city/region. Examples include `Izhevsk`, `Europe/Samara`, or `Pacific Time (US & Canada)`. Do not infer the target from the computer's current region. If the parameter is missing, ask for it.

## Check the VNC screen before input

- Call `vnc_screenshot` without arguments first. It captures a fresh frame, creates original, half-size, and third-size variants, and returns only the third-size image.
- Inspect the third-size image first. If text or controls are unclear, request `variant: "half"` from the same cached frame. Request `variant: "original"` only if the half-size image is still unclear. A fresh no-argument screenshot captures and caches a new frame.
- If the screen is black, move the mouse once and take a fresh screenshot. Read the screen before pressing keys.
- Press `Ctrl+Alt+Delete` only when Windows visibly requests it. If there is no such request, send Enter once and inspect the next screenshot before any further input. Do not send repeated Enter blindly; another Enter can submit an empty password.
- If a password field appears, use only credentials the user supplied for this machine. Do not expose or store the password. Verify that the desktop or a signed-in Settings page appears before changing settings.
- If the user asks for a status and approval before each input, report the recognized screen, doubt score from 1 to 10, and intended action, then wait for approval.

## Set the requested time zone

- Open **Settings → Time & language → Date & time**.
- Compare the displayed time zone with `timezone`. If it already matches, close Settings without changing it.
- If necessary, turn off **Set time zone automatically** to enable the manual selector. Preserve automatic time synchronization and other date/time settings unless the user asks to change them.
- Select the Windows time zone entry that matches `timezone`. Resolve an IANA ID or city/region to the exact Windows entry when the match is clear. If multiple entries could match, or no matching entry is available, stop and ask the user rather than guessing or choosing by UTC offset alone.
- Close Settings after the selection. Do not take a post-selection screenshot solely to verify the selected value.
- Keep the VNC connection open when the user intends to continue with more tasks in the same session.
