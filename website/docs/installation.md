---
id: installation
title: Install OpenScreen on Windows, macOS, and Linux
sidebar_label: Installation
sidebar_position: 2
description: "Install OpenScreen on Windows x64, a Mac with Apple silicon or Linux x86-64 and check recording permissions."
---

# Install OpenScreen on Windows, macOS, and Linux

[Download OpenScreen](/download/) for your system. If you're upgrading, back up your projects and recordings first.

## System requirements

- **Windows x64** · Installer `.exe` or portable `.zip`
- **macOS on Apple silicon** · `.dmg` or application `.zip`
- **Linux x86-64** · AppImage, `.deb` or `.tar.gz`

## macOS

On a Mac with Apple silicon and macOS 13 or later, open the `.dmg` and drag OpenScreen into Applications. Grant access to the microphone or camera if you plan to use them.

- **macOS 15.2 and later:** you pick the screen or window in Apple's system picker, and that pick is your consent, so no **Screen Recording** permission is needed. System audio asks for its own, narrower permission: **System Audio Recording Only**.
- **macOS 13 to 15.1:** OpenScreen uses its own source picker and needs **Screen Recording**, which also covers system audio. On 15.0 and 15.1, macOS also asks from time to time whether OpenScreen may access the screen directly, without the system picker: allow it.

**Accessibility** is what the default editable cursor needs to record the cursor shape and clicks: in that mode, pressing record without it opens the permissions window, and recording starts once you have granted it and press record again.

## Windows

Run the `.exe` installer or extract the entire portable `.zip` before opening OpenScreen. Choose a window or display. If the level meter stays flat, check that Windows allows desktop apps to use your microphone.

## Linux

Open the `.deb` with your package manager, mark the AppImage as executable, or extract the `.tar.gz` and run the included launcher. On Wayland, check that PipeWire and the screen sharing portal for your desktop are running.

### Mouse clicks on Wayland

Wayland exposes no portal for input events, so OpenScreen reads left-button presses straight from the kernel's evdev interface (`/dev/input/event*`) instead. By default, those device nodes are restricted to `root:input`, so a recording only distinguishes a click from ordinary cursor movement when your user has read access to them.

Nothing breaks without this access — recording works exactly as it did before, and every cursor sample is simply recorded as a move.

The scope is deliberately narrow: click capture uses only left-button presses (`BTN_LEFT`) and ignores every other event, so keystrokes are never recorded. To turn the reader off entirely even where the permission exists, set `OPENSCREEN_DISABLE_CLICK_CAPTURE=1` in the environment OpenScreen is launched from.

#### Recommended: udev rule (least privilege)

On systems where systemd-logind manages the local desktop seat, the safer approach is to grant that seat access (`TAG+="uaccess"`) exclusively to pointer devices (mice and touchpads) while explicitly excluding keyboards. This requires udev's `uaccess` support and ensures that only the actively logged-in seat user has access, without exposing your keyboard:

1. Create a udev rule file at `/etc/udev/rules.d/70-openscreen-mouse.rules` (the `70-` prefix is important so it runs before systemd's seat rules):

```bash
sudo tee /etc/udev/rules.d/70-openscreen-mouse.rules << 'EOF'
KERNEL=="event*", SUBSYSTEM=="input", ENV{ID_INPUT_MOUSE}=="1", ENV{ID_INPUT_KEYBOARD}!="1", TAG+="uaccess"
KERNEL=="event*", SUBSYSTEM=="input", ENV{ID_INPUT_TOUCHPAD}=="1", ENV{ID_INPUT_KEYBOARD}!="1", TAG+="uaccess"
EOF
```

2. Reload and apply the rules:

```bash
sudo udevadm control --reload-rules && sudo udevadm trigger --subsystem-match=input
```

You can verify that your user has access to mouse evdev nodes (e.g. `user:<your-username>:rw-`) with:

```bash
getfacl /dev/input/event*
```

## Platform differences

OpenScreen uses native capture and renders the preview and export on the GPU. The encoder depends on your hardware and drivers.

| | macOS | Windows | Linux |
|---|---|---|---|
| Capture pipeline | ScreenCaptureKit | Windows Graphics Capture | PipeWire |
| Custom cursor / click effects | ✅ — clicks and cursor shape need the Accessibility permission | ✅ | ✅ on Wayland — click capture needs mouse evdev permissions ([details](#mouse-clicks-on-wayland)) |
| System audio | Works out of the box; its own permission prompt on macOS 15.2+, covered by Screen Recording on older versions | Works out of the box | Needs PipeWire as the sound server (default on Ubuntu 22.10+, Fedora 34+) |
| MP4 export | ✅ | ✅ | ✅ — H.264 on the GPU through VAAPI when the GPU stack allows it (see the note below), software otherwise |
| GIF export | ✅ | ✅ | ✅ |

:::note MP4 export on Linux
The GPU compositor behind the live preview and MP4 export has three backends — Direct3D 11 on Windows, Metal on macOS, wgpu/WGSL on Linux — and ships in all three builds. On Linux, an H.264 export hands each composited frame to `h264_vaapi` without a CPU copy when the GPU driver exposes VAAPI *and* the Vulkan device can hand the frame over as a dmabuf (`VK_KHR_external_memory_fd` and `VK_EXT_external_memory_dma_buf`). When any of that is missing — no render node, a driver without VAAPI, a Vulkan device without those extensions — the export falls back to a software encoder and simply takes longer; nothing else changes.
:::

Next: [Quick start](./quick-start.md) walks through your first recording.
