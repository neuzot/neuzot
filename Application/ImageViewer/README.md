# Neuzot Image Viewer

A separate native Wayland window for a local PNG or JPEG. It does not replace
the Drawer Files preview (F3), intercept opening files, or set a MIME default.

```bash
neuzot-image-viewer -- path/to/photo.jpg
neuzot-image-viewer --check -- path/to/photo.jpg
```

`--check` decodes the image and reports its display dimensions without creating
a window. The viewer detects the signature rather than using the extension.
It opens only a regular file (not a leaf symlink), reads at most 64 MiB of
encoded data, and bounds decoded images to 8192 pixels per side and 24 million
pixels overall. Images above the display driver's texture limit show an error
instead of being resized silently.

- **Fit** or `Ctrl+0`: fit the image into the viewport.
- **100%** or `1`: one source pixel per device pixel.
- **+ / −**, **Ctrl+scroll**, or pinch (where available): zoom.
- Drag an enlarged image to pan. **Esc** closes the window.

The OS image recipe packages the viewer and `org.neuzot.ImageViewer.desktop`,
which advertises only `image/png` and `image/jpeg`. Installing the handler makes
it a choice; selecting a default in a profile is separate. Existing file
actions continue to follow the profile's desktop association.

[RPM recipe](../../os/rpm/neuzot-image-viewer.spec) and the image use
`/usr/bin/neuzot-image-viewer` and the same [desktop entry](install/org.neuzot.ImageViewer.desktop).
An existing user entry with the same ID wins over the system entry. Check both
`type -a neuzot-image-viewer` and the desktop entry before a switch. Preserve
the old home pair outside the search paths until the packaged version passes
a launch check. For the first rollback, restore both files together.

## Release check and opt-in

Build in an isolated checkout with a compatible, already-cached Rust
toolchain and dependencies:

```bash
CARGO_TARGET_DIR="$(mktemp -d)" cargo build --release --locked --offline -p neuzot-image-viewer
desktop-file-validate Application/ImageViewer/install/org.neuzot.ImageViewer.desktop
```

For a pre-install smoke test, run the built executable by its absolute path
with a synthetic PNG or JPEG; check first window, Fit, zoom, pan, and Esc.
The released image must put the binary on the graphical session's PATH
and include the desktop entry. Shipping these files does not write
`mimeapps.list`. Test this in a disposable session before selecting it.

On a machine where the binary and entry are available, use **Open With**
for a one-file test without changing any default. To switch defaults
deliberately, first record each old desktop ID with
`xdg-mime query default image/png` and `xdg-mime query default image/jpeg`.
Set only the associations you intend to change, e.g.
`xdg-mime default org.neuzot.ImageViewer.desktop image/png`.
To roll back, restore the recorded ID for each changed type if it still
points to the viewer; do not overwrite a newer user choice. If there was
no old association, remove only the viewer line for that type from the
user-level defaults, not the entire MIME configuration. If you manually
staged the binary or desktop entry, remove only those staged files. Verify
both associations afterwards with `xdg-mime query default`.
