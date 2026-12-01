# lunaris-media in PhoLink

This is [lunaris-media](https://github.com/collyn/lunaris-media) by Nguyen Tien Huy ([@collyn](https://github.com/collyn)) at `1dc3e66af3a7fb13a7b97db56a61223a3b3c594e`, licensed GPL-3.0-or-later ([LICENSE](LICENSE)). It was copied here unmodified first and changed afterwards; `git log -- media` has both. Later revisions of the original are AGPL-3.0-or-later. None of them is in here.

Changed since 2026-12-01:

- `src/capture/linux_x11.rs`: the shared memory that holds the picture of the screen can be read by its user only (it was open to every user of the computer). Only what is on the screen is grabbed, whatever size is asked for, and the rest is black. A screen whose pixels are not of 32 bits is refused; memory past the picture was read before.
- `src/capture/linux_wayland.rs`: sizes and offsets that come with a PipeWire buffer are checked before anything is read.
- `tests/x11.sh` tries the X11 capture on X servers of its own.
