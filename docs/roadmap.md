# Triton Roadmap & Architecture Notes

> **Live roadmap & task tracking** live on the **[Project Solstice](https://github.com/orgs/projectsolstice/projects/1)** GitHub Project and [Triton Issues](https://github.com/projectsolstice/triton/issues). This document summarizes what Triton owns and known constraints rather than duplicating a live checklist.

## Goal

Sid's daily desktop shell for **niri**, replacing DMS (`dux-shell`) and co-designed with **Mercury**.

## What Triton Ships

- **Shell**: Bar (workspaces, focused window, media, clock, status, tray, privacy chips), Quick Settings (Wi-Fi, Bluetooth, sound, night light, brightness, volume), launcher (apps, windows, commands, maths), notifications (toasts, center, DND), OSD, media popover, clipboard history, screenshot card, wallpaper picker + dynamic theming (shell, GTK, niri), power menu, Alt+Tab switcher, workspace preview, keyboard shortcuts cheatsheet (`Super+/`), polkit agent, idle/night light.
- **Session & System UI**: `triton lock` (PAM), `triton greeter` (greetd), `triton oobe` (first-boot `systemd-homed` + `oo7` + TPM2/Secure Boot setup), `triton installer` (live ISO graphical installer driving `mercury-install --json`), Settings, and System Monitor.

## Future Ideas (Later Backlog)

Lock screen media/notifications and unlock animation; greeter status & user wallpaper; switcher type-to-find; dynamic/per-display wallpapers; overview chrome; screen recording; screenshot markup; opt-in bar tray/CPU/memory; dock; Tailscale Quick Settings tile; notepad; rounded screen corners; screen colour picker; system updates indicator (`bootc`/Flatpak); wallpaper cycling; wellbeing/screen time.

## Known Risks

- **Window previews** require a niri build with `ext-image-copy-capture`; cards fall back to app icons until available.
