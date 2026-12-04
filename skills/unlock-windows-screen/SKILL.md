---
name: unlock-windows-screen
description: Unlock a Windows session over VNC when the user explicitly requests it and supplies username and password for that session.
---

# Unlock a Windows screen

Use this skill only to unlock the Windows session the user identifies.

## Required runtime parameters

- `username`: the Windows account expected on the sign-in screen.
- `password`: the password for that account, supplied for this task.

Use credentials supplied for this same active VNC task and host. If either value is unavailable, stop and ask for it. Never hardcode, echo, log, or store the password, and do not reuse credentials from an unrelated task or machine.

Invoking this skill with both parameters authorizes the routine mouse and keyboard input needed to unlock that session. Do not pause for extra confirmation between the documented steps.

## Procedure

1. Call `vnc_screenshot` without arguments. The VNC MCP captures a fresh frame, creates original, half-size, and third-size variants, and returns the third-size image first.
2. Inspect the third-size image. If a detail is unclear, request `variant: "half"` from that same frame; request `variant: "original"` only if the half-size image remains unclear. If the screen is black, move the cursor once and take a fresh screenshot.
3. Read the visible Windows prompt. Press `Ctrl+Alt+Delete` only if Windows explicitly requests it. Otherwise send Enter once, wait two seconds, and take a fresh screenshot. Do not repeat Enter blindly; another Enter may submit an empty password.
4. When the sign-in screen shows the requested `username` and its password field, type the `password` parameter promptly. The field may disappear 30 seconds after Enter, so avoid unnecessary delays or higher-resolution captures when the field is already clear. Submit the password with Enter.
5. Wait two seconds and take a fresh screenshot. Confirm success only when the signed-in desktop or another authenticated Windows screen is visible.
6. If Windows reports an incorrect password, stop and report it. Do not retry automatically; ask the user to confirm or supply corrected credentials.

Keep the VNC connection open if the user intends to continue working in the same session.
