# Developing

## Prerequisites

- Rust (stable) and Node 22+.
- Linux: `libasound2-dev pkg-config`, and for the app `libwebkit2gtk-4.1-dev
  libappindicator3-dev librsvg2-dev patchelf libxdo-dev`.
- macOS: Xcode command-line tools. Windows: the MSVC build tools.

## Common commands

```sh
cargo test                       # core, providers, shazam, audio, cli
cargo clippy --workspace --exclude cadence-app --all-targets -- -D warnings

cd app && npm ci
npm run dev                      # UI only, in a browser, with a preview harness:
                                 # ?preview=synced|listening|identifying|notfound|plain|nolyrics|paused|compact|problem
                                 # (&compact=1, &paused, &instrumental, &at=37, &scene=lava|ripples|aurora|orbit|bars,
                                 # &settings, &notice, &detection=shazam|audd, &platform=macos)
npx tauri dev                    # the real app
npx tauri build                  # installers for this OS
```

## Spike tools

```sh
cargo run --release -p cadence-cli -- devices
cargo run --release -p cadence-cli -- capture --seconds 10 --recognize
cargo run --release -p cadence-cli -- recognize song.flac --start 60 --len 8
cargo run --release -p cadence-cli -- offset-test *.flac --points 15,50,95,140
cargo run --release -p cadence-cli -- sync-test song.flac --start 30 --seconds 90 --recheck 20 --seek-at 45 --seek-to 150
cargo run --release -p cadence-cli -- lyrics --artist "Glass Animals" --title "Heat Waves"
cargo run --release -p cadence-cli -- listen          # live: prints each line as it's sung
```

`offset-test` sleeps 1.5 s between requests; Shazam's free endpoint starts
answering 429 after roughly 20 requests in a minute.

## Building on WSL without sudo

The maintainer's WSL has no root, so system libraries are unpacked from
`apt-get download` into `~/.local/share/cadence-sysroot` (source its
`env.sh`). Windows binaries are cross-built with zig:

```sh
cargo zigbuild --release -p cadence-cli --target x86_64-pc-windows-gnu
cargo zigbuild --release -p cadence-app --features custom-protocol --target x86_64-pc-windows-gnu
```

The `-gnu` app needs `WebView2Loader.dll` (in `target/x86_64-pc-windows-gnu/release/`)
next to `cadence.exe`. CI builds the real installers with MSVC, which links it
statically. `custom-protocol` makes a plain cargo build serve the bundled UI
instead of the dev server.
