Atomic for Linux (testing, not stable yet)

Run it:            ./atomic
Use it from an agent:  ./atomic --mcp /path/to/project

It needs a 64-bit PC, glibc 2.35 or newer (Ubuntu 22.04, Debian 12, Fedora, Arch) and a Vulkan or
OpenGL driver, on Wayland or X11.

- X11 needs libxkbcommon-x11 (Debian and Ubuntu: libxkbcommon-x11-0). Most desktops already have it.
- File windows need zenity or an xdg-desktop-portal package for your desktop.
- Video export needs FFmpeg.

To add it to your app menu, for your account only:

  install -Dm755 atomic ~/.local/bin/atomic
  install -Dm644 design.cello.atomic.desktop ~/.local/share/applications/design.cello.atomic.desktop
  install -Dm644 design.cello.atomic.svg ~/.local/share/icons/hicolor/scalable/apps/design.cello.atomic.svg

~/.local/bin must be on your PATH, or the menu entry stays hidden.

Tell us what breaks: https://github.com/cello-design/atomic/issues
