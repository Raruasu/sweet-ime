# Contributing to Sweet IME

[日本語](CONTRIBUTING.ja.md)

Bug reports, conversion examples, documentation improvements, and code changes are welcome.

Everyone who takes part in this project is expected to follow the [Code of Conduct](CODE_OF_CONDUCT.md).

## Open an issue

Check the [issue list](https://github.com/frost-1256/sweet-ime/issues) for similar reports, then pick the [template that matches your report](https://github.com/frost-1256/sweet-ime/issues/new/choose).

- **Bugs** should include your Sweet IME version, OS version, the app you were typing in, steps to reproduce, and what happened compared with what you expected.
- **Conversion errors or candidate ranking** reports should include the reading, the candidate you got, and the candidate you expected. Include the preceding text or your AI conversion setting if it affects the result.
- **Feature requests** should describe what you are trying to do and what would make it easier.

Follow these rules when you open an issue:

- Report one problem per issue. Do not add a different problem as a comment on an existing issue; open a new issue instead.
- Always start from a template. Issues that do not fit a template may be closed.
- Use **GitHub に送る** in the settings app only for conversion results. Report display or behavior problems with the bug report template and suggestions with the feature request template.

Replace personal details and private input history in examples, logs, and screenshots with information you can share publicly.

## Make a change

Development is staged on `develop`. The usual PR target is `main`. Use `develop` as the target if a maintainer asks to stage the change there first.

1. Fork the repository and create a working branch from the intended PR target.
2. Keep the change focused. Put shared conversion logic in `crates/engine` and platform-specific logic in the corresponding frontend.
3. Format the Rust code you changed with `rustfmt` and use a short, descriptive commit subject.
4. Verify the behavior you changed and open the PR. If you already worked on `develop` and the PR targets `main`, create a branch from `main` and cherry-pick your own commits if the diff includes unrelated changes.

See [Build from source](#build-from-source) below for Windows, Linux (fcitx5), macOS, and Android build instructions. Keep generated dictionaries, models, and build outputs out of Git.

### AI-assisted contributions

You are welcome to use AI tools. Before opening a PR, review and test the resulting changes yourself. For any third-party code, images, or other material you include, verify the source and check that the license permits the proposed use. Keep any required attribution and license notices. If you cannot verify the origin or terms of material suggested by an AI tool, leave it out of the PR.

## Build from source

### Prerequisites
- Stable Rust (2024 edition)
- Mozc OSS dictionary checked out at `third_party/mozc-data` (revision pinned in `.github/workflows/windows.yml`)

### Windows
```powershell
rustup target add i686-pc-windows-msvc
powershell -ExecutionPolicy Bypass -File scripts\build.ps1
```
Produces `dist\` and `out\SweetIME-Setup.exe`. Build just the dictionary with `./scripts/build-dictionary.ps1 -Output data/system.dict`.

### Linux (fcitx5)
```sh
# Nix build + D-Bus fcitx5 harness
nix build
nix develop --command sh crates/fcitx5/tests/run-dbus-harness.sh result

# Portable binary archive
bash scripts/package-linux.sh x86_64 out/SweetIME-Linux-x86_64.tar.gz
```

Manual CMake build (requires Rust, CMake, `libfcitx5core-dev`; installs only the fcitx5 addon and `system.dict`):
```sh
git clone --filter=blob:none --no-checkout https://github.com/google/mozc third_party/mozc-data
git -C third_party/mozc-data sparse-checkout set src/data/dictionary_oss
git -C third_party/mozc-data checkout 1527a4cd1217cec4611cd4bc8d46f8c66ea79e6a
cmake -S crates/fcitx5 -B build -DCMAKE_INSTALL_PREFIX=/usr
cmake --build build && sudo cmake --install build
cargo build --release -p sweet-dictc
target/release/sweet-dictc third_party/mozc-data/src/data/dictionary_oss system.dict
sudo install -Dm644 system.dict /usr/share/sweet-ime/system.dict
```

### macOS
```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
pwsh -File scripts/build-dictionary.ps1 -Output data/system.dict
bash macos/build.sh
```

### Android
```powershell
powershell -ExecutionPolicy Bypass -File android/build.ps1 -Install
```
Requires Android SDK (`platforms;android-36`, `build-tools;36.0.0`, NDK), JDK 17+, `cargo-ndk`, and Android Rust targets (`aarch64-linux-android`, `x86_64-linux-android`).

## Run tests

Run the workspace tests serially.

```sh
cargo test --locked --workspace --all-targets -- --test-threads=1
```

Some conversion tests skip when `data/system.dict` is missing. If your change touches conversion, prepare a dictionary first.
- **Windows TSF in-process harness:** `cargo run --locked --release -p sweet-tsf --example harness`
- **Accuracy & latency eval:** `sweet-cli data/system.dict eval <evaluation.tsv>` (set `SWEET_ZENZ` to include neural reranking)

## Open a pull request

GitHub fills in the [English template](.github/pull_request_template.md) by default. For Japanese, add `template=japanese.md` to the PR creation URL or copy the [Japanese template](.github/PULL_REQUEST_TEMPLATE/japanese.md).

Explain why you made the change, what users will notice, which platforms it affects, and how you verified it. Link any related issues. Include screenshots for visual changes and measurement conditions and results for performance changes. Mention any checks you could not run.

Merging into `main` requires the GitHub Actions checks and CodeRabbit. Once CodeRabbit has reviewed the latest commit, read the inline comments. Fix valid findings or reply with your reasoning.
