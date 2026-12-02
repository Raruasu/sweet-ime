# Advanced Guide

[日本語](ADVANCED.ja.md)

This page covers technical details, benchmarks, configuration files, and platform-specific notes for power users.

## Architecture & Performance

- **Dictionary engine:** Lattice Viterbi & N-best search over the Mozc OSS dictionary + SudachiDict vocabulary (~0.13 ms average).
- **On-device AI conversion (`zenz` / `sweet-zenz`):** Native Rust GPT-2 inference with per-column INT8 (Q8) quantized matmul, AVX2+FMA / NEON kernels, prompt prefix KV caching, and a reading-guarded neural generation hybrid. Runs on a background thread during live conversion.
- **CPU recommendation:** Runs on any 64-bit CPU (`x86_64` or `aarch64`) via a portable fallback, but 4+ cores with **AVX2 + FMA** (Intel Haswell / AMD Excavator or newer) or **ARM64 NEON** is recommended for low-latency live conversion.
- **Memory & storage:** ~100 MB RAM / storage (dictionary only), ~250 MB RAM / ~200 MB storage with `xsmall`, 512 MB+ free RAM / ~500 MB storage with `sweet-zenz-v1.2-small`.

### Benchmarks

Measured on Windows (`x86_64` AVX2+FMA) with Q8 quantized `zenz` inference:

| Configuration | `eval/everyday.tsv` (206 cases) | Mean latency | Max latency |
|---|---|---|---|
| Lattice only | 99.0% | ~0.13 ms | ~3.0 ms |
| **+ zenz v3.1 xsmall (default)** | **97.6%** | **~4.6 ms** | **~19.2 ms** |
| **+ sweet-zenz v1.2 small** | **99.0%** | **~14.2 ms** | **~81.5 ms** |

On Mozc's `evaluation.tsv` (397 cases), Sweet IME scores **89.7%** Top-1 with `zenz` vs **76.8%** lattice-only (**74.6%** for Mozc OSS reference). You can also benchmark against [AJIMEE-Bench](https://github.com/azooKey/AJIMEE-Bench) with `sweet-cli data/system.dict eval-ajimee <evaluation_items.json>` (set `SWEET_ZENZ` to evaluate with a model).

## Platform Notes

### Windows
- **Hot-swap updates:** The TSF shim supports one hot-swap to a new core per running application; restart the application to apply further updates.
- **Installer preview:** Run `SweetIME-Setup.exe --preview` to preview the installer UI without making changes.
- **Pre-release feedback:** Windows pre-release builds can offer [opt-in conversion feedback](../contrib/alpha-feedback/README.md).

### Linux (fcitx5)
- **Installer options:** `install.sh` accepts `--prefix <dir>`, `--addon-dir <dir>`, and `--uninstall`.
- **Automatic updates:** When fcitx5 starts, Sweet IME checks for a new release (at most once a day) and shows a desktop notification (`notify-send`). Clicking **更新する** downloads the archive, verifies its signed SHA-256 checksum, runs `install.sh` with the same locations through `pkexec` (polkit), and restarts fcitx5.
- **Nix Flake / NixOS:** See the [README](../README.md#install) for the Flake and Cachix configuration. On non-NixOS with Nix, run `cachix use sweet-ime && nix build github:frost-1256/sweet-ime` to build into `./result`. Nix builds notify you of new releases but never update themselves.

- **GNOME (Wayland):** GNOME does not support `wlr-layer-shell`, so the candidate window is rendered by the [Input Method Panel (KIMPanel)](https://extensions.gnome.org/extension/261/kimpanel/) GNOME Shell extension or fcitx5's classic UI instead of Sweet IME's own window; Sweet IME's candidate window themes do not apply there.
- **Ubuntu (Snap Firefox):** The default Snap build of Firefox may show no preedit or commit text and place candidates at the window's top-left with any fcitx5 input method. Install the `.deb` build from [Mozilla's APT repository](https://support.mozilla.org/kb/install-firefox-linux) instead.
- **Niri first-letter diagnostics:** If the first letter sometimes bypasses the IME after focusing a field on Niri, run `fcitx5 -r --verbose default=4,sweetime=5` and reproduce the issue. The `First letter after input-context activation` line reports the IME mode, modifier flags, and whether Sweet IME handled the event, without logging the letter itself.

### Android
- **Simeji cloud conversion:** Optional (off by default, disabled in password/private fields; [Simeji privacy policy](https://simeji.me/privacy/)).
- **Custom fonts:** Supports user-supplied TTF/OTF fonts.
- **Flick layout:** See the [flick layout guide](../assets/android/flick-guide.png).

## Configuration Files & `config.txt`

| File | Windows (`%APPDATA%\SweetIME\`) | Linux (`$XDG_CONFIG_HOME/sweet-ime/`) | macOS (`~/Library/Application Support/SweetIME/`) |
|---|---|---|---|
| `config.txt` | General options | General options | General options |
| `keymap.txt` | Key bindings | Key bindings | Key bindings |
| `romaji.tsv` | Romaji table (Mozc compatible) | Romaji table | Romaji table |
| `user_theme.txt` | Active custom user theme | Active custom user theme | — |
| `user_themes.txt` | Saved named user themes | Saved named user themes | — |
| `history.tsv` | Learned words | Learned words | Learned words |
| `user_dict.tsv` | User dictionary (Mozc / MS IME compatible) | User dictionary | User dictionary |
| `reports.tsv` | Conversion reports | Conversion reports | Conversion reports |
| `apps.txt` | Per-app input modes | — | — |
| `zenz.swz` | `%LOCALAPPDATA%\SweetIME\` | `$XDG_DATA_HOME/sweet-ime/` | `~/Library/Application Support/SweetIME/` |

Example `config.txt`:

```ini
live_conversion = on          # show converted text while typing
live_debounce_ms = 0          # delay (ms, 0–500) before background neural live refinement
suggestions = on              # show predictions while typing
halfwidth_space = off         # insert ASCII space when Space is pressed while idle (on by default on Android)
always_show_suggestions = off # show predictions even on 1-char readings
simeji_cloud = off            # add Simeji kaomoji candidates on Space conversion (off in private mode/fields)
show_typed_input = off        # show romaji beside the composition (Windows)
neural = on                   # rerank with the zenz model when installed
learning = on                 # learn from chosen candidates
private_mode = off            # ignore learning and the user dictionary, store nothing typed
mode_indicator = on           # show "あ" / "A" near the caret when switching input mode
theme = default               # default, light, dark, sakura, matcha, midnight, lavender, dracula, adwaita, custom
window_fade = on              # fade candidate window in/out and animate settings controls
animation_speed = fast        # fast, normal, slow
gaming_mode = off             # animated rainbow border (Windows / Linux)
update_check = on             # check GitHub Releases
dates = on                    # きょう / いま -> dates and times
emoji = on                    # えがお -> 😊, かお -> kaomoji
calculator = on               # 1+2*3= -> 7
undo_commit = on              # Ctrl+Backspace right after commit restores reading
private_fields = on           # skip learning in password fields / private windows
english_words = on            # convert common English words mid-sentence
english_katakana = on         # prefer katakana loanword first (best -> ベスト)
shift_one_word = on           # auto-end Shift-started English words when Japanese follows
auto_low_load = on            # reduce CPU/memory usage automatically under heavy system load
```
