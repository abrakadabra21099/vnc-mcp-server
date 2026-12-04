---
name: set-windows-timezone-izhevsk
description: Change a Windows computer's time zone to Izhevsk when the user explicitly requests it, including over VNC.
---

# Set a Windows time zone to Izhevsk

Use this skill only when the user asks to set the Windows time zone to Izhevsk.

## Check the VNC screen before input

- Call `vnc_screenshot` without arguments first. It captures a fresh frame, creates original, half-size, and third-size variants, and returns only the third-size image.
- Inspect the third-size image first. If text or controls are unclear, request `variant: "half"` from the same cached frame. Request `variant: "original"` only if the half-size image is still unclear. A fresh no-argument screenshot captures and caches a new frame.
- If the screen is black, move the mouse once and take a fresh screenshot. Read the screen before pressing keys.
- Press `Ctrl+Alt+Delete` only when Windows visibly requests it. If there is no such request, send Enter once and inspect the next screenshot before any further input. Do not send repeated Enter blindly; another Enter can submit an empty password.
- If a password field for the user named by the user appears, use only credentials the user supplied for this machine. Do not expose or store the password. Verify that the desktop or a signed-in Settings page appears before changing settings.
- If the user asks for a status and approval before each input, report the recognized screen, doubt score from 1 to 10, and intended action, then wait for approval.

## Set the time zone and finish

- Open **Settings → Time & language → Date & time**.
- If the time zone is already Izhevsk, close Settings without changing it.
- If necessary, turn off **Set time zone automatically** to enable the manual selector. Preserve automatic time synchronization and other date/time settings unless the user asks to change them.
- Select **(UTC+04:00) Izhevsk, Samara** (localized wording may vary), then close Settings. Do not take a post-selection screenshot solely to verify the selected value.
- Keep the VNC connection open when the user intends to continue with more tasks in the same session.
