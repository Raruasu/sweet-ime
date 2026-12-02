<p align="center">
  <img src="assets/icon/sweet-ime-128.png" width="96" height="96" alt="Sweet IME icon">
</p>

<h1 align="center">Sweet IME</h1>

<p align="center">
  A fast, private Japanese IME with live conversion and on-device AI<br>
  <b>Windows</b> · <b>Linux (fcitx5)</b> · <b>macOS</b> · <b>Android</b>
</p>

<p align="center">
  <a href="https://github.com/frost-1256/sweet-ime/releases/latest"><img src="https://img.shields.io/github/v/release/frost-1256/sweet-ime?style=flat-square" alt="Latest Release"></a>
  <a href="https://github.com/frost-1256/sweet-ime/actions/workflows/windows.yml"><img src="https://img.shields.io/github/actions/workflow/status/frost-1256/sweet-ime/windows.yml?branch=main&style=flat-square&label=CI" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/frost-1256/sweet-ime?style=flat-square" alt="License"></a>
</p>

<p align="center">
  <b>English</b> · <a href="README.ja.md">日本語</a>
</p>

---

## Why Sweet IME?

- **Live conversion + on-device AI**<br>
  Converts naturally as you type without pressing Space. Add an optional free AI model to pick better kanji from context—including homophones, tech terms, internet slang, and VRChat vocabulary—without slowing you down.

- **Private by default**<br>
  Everything runs locally; nothing you type is sent to the cloud. Password fields and private windows never learn, and a one-click **Private Mode** turns off learning completely.

- **Seamless English inside Japanese**<br>
  Start an English word with `Shift` and keep typing Japanese right after (`Googlehakensaku` → `Googleは検索`). Mid-sentence English (`korehabestdesu` → `これはベストです`), URLs, and email addresses work without switching modes, and romaji typos are fixed automatically.

- **Custom themes & transparency (Windows / Linux)**<br>
  Follows your OS light/dark theme and accent color, or lets you save custom transparent themes—plus an animated rainbow border ("Gaming Mode").

- **One IME across all your devices**<br>
  Same conversion engine and feel on Windows, Linux (fcitx5), macOS, and Android.

---

## Install

Download from the **[Latest Release](https://github.com/frost-1256/sweet-ime/releases/latest)**:

- **Windows (10 / 11, 64-bit)**<br>
  Run `SweetIME-Setup.exe`. Updates are checked automatically from Settings.
- **macOS (15+)**<br>
  Unzip `SweetIME-macOS.zip`, run **Install Sweet IME.command**, log out and back in, then add **Sweet IME** in **System Settings → Keyboard → Text Input**.
- **Android (10+)**<br>
  Install `SweetIME-Android.apk` and enable **Sweet IME** in the app. Supports QWERTY, 12-key flick, and hardware keyboards.

<details>
<summary><b>Linux (fcitx5)</b> — Binary archive & Nix Flake / Cachix</summary>
<br>

**Prebuilt archive (Ubuntu, Arch, Fedora, etc.):**<br>
Extract the `.tar.gz` for `x86_64` or `aarch64`, run `sudo ./install.sh`, restart fcitx5 (`fcitx5 -r`), and add **Sweet IME** in `fcitx5-configtool`.

**Nix Flake / NixOS (with Cachix binary cache):**
```nix
# flake.nix inputs
sweet-ime.url = "github:frost-1256/sweet-ime";

# NixOS / Home Manager
i18n.inputMethod.fcitx5.addons = [
  inputs.sweet-ime.packages.${pkgs.system}.default
];

# Cachix binary cache (optional)
nix.settings = {
  extra-substituters = [ "https://sweet-ime.cachix.org" ];
  extra-trusted-public-keys = [
    "sweet-ime.cachix.org-1:KrnImhtgcdSD1qlYusdBprFJWl/AsgL24H+QUwDZbIY="
  ];
};
```
To update a Nix install, run `nix flake update sweet-ime` and rebuild.

*(GNOME Wayland and Ubuntu Snap Firefox notes are in [docs/ADVANCED.md](docs/ADVANCED.md).)*
</details>

### Optional AI Conversion Model

Open **設定 → AI 変換** (or **AI 変換** on Android) to download in one click:

- **zenz v3.1 xsmall** (~100 MB) — Fast and lightweight. Recommended for live conversion.
- **sweet-zenz v1.2 small** (~380 MB) — Higher accuracy for homophones, VRChat, tech, and internet terms.

> To apply a downloaded model: restart the apps you type in on Windows, run `fcitx5 -r` on Linux, or log out and back in on macOS.

### System Requirements

- **OS:** Windows 10/11 (64-bit), macOS 15+, Linux (64-bit, fcitx5), Android 10+
- **CPU:** 64-bit processor *(modern 4+ core CPU recommended for AI + live conversion)*
- **RAM:** ~100 MB free (dictionary only) / ~250 MB (`xsmall`) / 512 MB+ free (`sweet-zenz v1.2 small`)
- **Storage:** ~100 MB free (dictionary only) / ~200 MB (`xsmall`) / ~500 MB (`sweet-zenz v1.2 small`)

---

## Handy Shortcuts

- **`Shift` + letter** — Type an English word without leaving Japanese mode
- **`Ctrl+Backspace`** — Undo the last commit back to its reading (Windows)
- **`Ctrl+F12`** — Log the last conversion to report an issue (Windows)
- **Single-tap modifiers** — Bind left/right Shift, Ctrl, and Alt (Option on macOS) separately in **設定 → キー**

---

## More Information

- [Advanced settings, Linux notes & benchmarks](docs/ADVANCED.md)
- [Bug reports, building from source & contributing](CONTRIBUTING.md)
- [Security & download verification](SECURITY.md)

## Licenses

- **Code:** MIT ([LICENSE](LICENSE))
- **System dictionary:** Mozc OSS (including IPAdic and Okinawa dictionary) and [SudachiDict](https://github.com/WorksApplications/SudachiDict) (Apache-2.0, [sudachidict.txt](assets/licenses/sudachidict.txt))
- **English word list:** SCOWL / ESDB ([english-words.txt](assets/licenses/english-words.txt))
- **Wayland protocols (Linux):** [wayland-protocols.txt](assets/licenses/wayland-protocols.txt)
- **AI models (optional, not bundled):** `zenz` (Miwa Keita) and `sweet-zenz` ([model card](https://huggingface.co/haruuuuu-1256/sweet-zenz-v1.2-small-gguf)), CC BY-SA 4.0
