# sctk-adwaita 0.10.1, with changes

This is [sctk-adwaita](https://crates.io/crates/sctk-adwaita) 0.10.1 (MIT, by Poly, see
`LICENSE`), copied from crates.io, with the changes below. winit draws the title bar of a window
with it on a Wayland desktop that leaves that to the app, as GNOME does. `[patch.crates-io]` in the
`Cargo.toml` of the workspace puts it in the place of the original for winit and for the app, and
the workspace `exclude`s it, so that `cargo fmt`, `cargo clippy` and `cargo test` of the workspace
leave it alone.

## Why

The title bar has two sets of colours, a light and a dark grey, and winit lets a program choose
between the two and nothing else. The app has two themes of its own, Dim (a blue grey) and Soft (a
warm one): under the grey of the title bar the window looked like two.

## The changes

Marked `jsonquery:` in the source:

- `theme::set_own(Some(colors))` draws every frame of the program in these colours, and
  `set_own(None)` in the original's again (`src/theme.rs`). A frame that is there already takes
  them when its window is next drawn (`drawn_at` and `is_dirty` in `src/lib.rs`).
- They are kept with red and blue the other way round, as the buffer has them. The original draws
  every colour that way, which its greys do not show.
- `Cargo.toml` allows `mismatched_lifetime_syntaxes`: a path dependency has its warnings shown.
  `default_features` is `default-features`, for the same reason. The examples are left out.

The app calls it in `Theme::apply` (`crates/app/src/theme.rs`).

## Tests

    CARGO_TARGET_DIR=/tmp/sctk-adwaita-target cargo test --manifest-path third_party/sctk-adwaita/Cargo.toml

(Cargo makes a `Cargo.lock` and a `target/` here; both are ignored.)

## How the copy differs from the original

    diff -ru ~/.cargo/registry/src/*/sctk-adwaita-0.10.1/src third_party/sctk-adwaita/src

shows these changes and no others.

## Dropping the copy

When winit lets a program give the title bar its colours: delete this folder, take
`[patch.crates-io]` and the `exclude` out of the `Cargo.toml` of the workspace and `sctk-adwaita`
out of `crates/app/Cargo.toml`, and give winit what `Theme::title_bar` makes.
