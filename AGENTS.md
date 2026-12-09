# xtesync — agent notes

## Running the GUI in a headless sandbox

The app is an egui/eframe (glow) windowed app; winit needs a display server.

- winit prefers wayland. Without a compositor it fails with
  `Could not find wayland compositor`. Clear the wayland env so winit uses X11:
  set `WAYLAND_DISPLAY=` (empty) and point `DISPLAY` at the X server.
- Plain `Xvfb :N -screen 0 WxHx24` segfaults on this box while loading `libglx.so`
  (crash frames go through `libnvidia-egl-gbm` → `libEGL_nvidia` → `swrast_dri`).
  Disable the server-side GLX extension; the app renders through wgpu/Vulkan
  (lavapipe, software Vulkan, in the sandbox), so it does not need server-side GLX:

  ```sh
  Xvfb :99 -screen 0 1280x1024x24 -extension GLX &
  ```

- There is no window manager, so nothing can move the pointer, press the window's
  close button, or send keystrokes. `--quit-after SECS` closes the window on a
  timer from inside the app (`src/main.rs`), which goes through winit's
  `CloseRequested` → eframe `save_and_destroy` → `App::on_exit` — the same shutdown
  path a window-manager close takes. Use it to verify exit behaviour for real
  (e.g. the config-file write at exit).
- Point the app at a temp config so the real `~/.config/xtesync/config.toml` is
  untouched: `XTESYNC_CONFIG=/tmp/xt-run/config.toml`.

Full example — open a window, run 6 s, exit, check the exit hook wrote the config:

```sh
Xvfb :99 -screen 0 1280x1024x24 -extension GLX &
DISPLAY=:99 WAYLAND_DISPLAY= XTESYNC_CONFIG=/tmp/xt-run/config.toml \
  ./target/debug/xtesync --quit-after 6
echo $?   # 0 when the app closed itself; inspect /tmp/xt-run/config.toml
pkill Xvfb
```

`cargo run --bin xtesync -- --smoke` works for the headless self-check (the `--smoke`
path never opens a window, so no display is needed, and `--bin` is required because the
package has four binaries). `xvfb-run` itself exits 1 on this box for any command
(`xvfb-run -a /bin/true` → 1), so run `--smoke` without it; `xvfb-run` alone does not
fix the GLX segfault for
a windowed run.

## xteconvert: headless CLI optimizer

`cargo run --bin xteconvert -- [flags] file.epub ...` runs the same epubkit
pipeline as the Convert button, no display needed. Input is `.epub` or `.fb2`
(the extension match is case-insensitive); a `.fb2` is converted to EPUB as
pipeline step 2, before any other step, and files with any other extension are
skipped. Every step flag defaults to
on; `--no-<flag>` turns it off (`--no-images`, `--no-grayscale`, `--no-dither`,
`--no-quantize`, `--no-contrast`, `--no-light-novel`, `--no-strip-attrs`,
`--no-unused-css`, `--no-fonts`, `--no-whitespace`, `--no-text-cleanup`,
`--no-normalize-quotes`, `--no-generate-cover`, `--no-svg-cover`,
`--no-clean-metadata`, `--no-fix-toc`). Device preset `--x4` (default, 480x800)
or `--x3` (528x792). Output is `<input stem>.opt.epub` next to the input, or
`--out <dir>`. The log prints a timestamped `Processing book x/y, step m/20`
line per pipeline step; exit code 1 if any book failed. Good way to verify the
pipeline on real books without the GUI.

## UI verification without a window

`tests/integration/render/` (one integration target, `main.rs` + one module per area, shared
harness in `tests/integration/render/common.rs`) drives the real `App::render` through
`egui::Context::run` with `RawInput` events (pointer moves, button presses, key
presses). Panel drags, modal clicks, and the exit hook (`eframe::App::on_exit`) are all
exercised there, so most UI behaviour is verified by `cargo test` with no display.
Keep it a single target: the `CFG_ENV` mutex in `common.rs` serialises the tests that
set `$XTESYNC_CONFIG`.

## Checks

```sh
cargo fmt && cargo test && cargo clippy --all-targets -- -D warnings
```

The fidelity test against the real OPDS server (`tests/integration/fidelity.rs`) is `#[ignore]`d;
run it with `cargo test -- --ignored` when the server and credentials in the config
file are available.
