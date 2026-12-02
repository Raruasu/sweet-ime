<p align="center">
  <img src="assets/icon/sweet-ime-128.png" width="96" height="96" alt="Sweet IME icon">
</p>

<h1 align="center">Sweet IME</h1>

<p align="center">
  A fast, private Japanese IME with live conversion and on-device AI<br>
  for <b>Windows</b>, <b>Linux (fcitx5)</b>, <b>macOS</b>, and <b>Android</b>.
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

- **Live conversion + on-device AI.** Converts naturally as you type without pressing Space. Add an optional free AI model to pick better kanji from surrounding context—including homophones, tech terms, internet slang, and VRChat vocabulary—all running locally in the background without slowing you down.
- **Private by default.** Everything runs on your device; nothing you type is sent to the cloud. Password fields and private windows never learn, and a one-click **Private Mode** turns off learning and history completely.
- **Seamless English inside Japanese.** Start an English word with `Shift` and keep typing Japanese right after (`Googlehakensaku` → `Googleは検索`). Everyday English words (`korehabestdesu` → `これはベストです`), URLs, and email addresses work without switching modes, and romaji typos are corrected automatically.
- **Custom themes & transparency (Windows / Linux).** Follows your OS light/dark theme and accent color, or lets you build and save custom transparent themes—plus an animated rainbow border ("Gaming Mode").
- **One IME across all your devices.** Same conversion engine and feel on Windows, Linux (fcitx5), macOS, and Android.

---

## Install

Download the installer for your OS from the **[Latest Release](https://github.com/frost-1256/sweet-ime/releases/latest)**.

- **Windows (10 / 11, 64-bit):** Run `SweetIME-Setup.exe`. Updates are checked automatically from the Settings app.
- **macOS (15 or later):** Unzip `SweetIME-macOS.zip`, run **Install Sweet IME.command**, log out and back in, then add **Sweet IME** in **System Settings → Keyboard → Text Input**.
- **Android (10 or later):** Install `SweetIME-Android.apk` and enable **Sweet IME** in the app. Supports QWERTY, 12-key flick, and hardware keyboards.

<details>
<summary><b>Linux (fcitx5)</b> — Binary archive & Nix Flake / Cachix</summary>

**Prebuilt archive (Ubuntu, Arch, Fedora, etc.):**
Extract `SweetIME-Linux-{x86_64,aarch64}.tar.gz`, run `sudo ./install.sh`, restart fcitx5 (`fcitx5 -r`), and add **Sweet IME** in `fcitx5-configtool`.

**Nix Flake / NixOS (with Cachix binary cache):**
```nix
# flake.nix inputs
sweet-ime.url = "github:frost-1256/sweet-ime";

# NixOS / Home Manager
i18n.inputMethod.fcitx5.addons = [ inputs.sweet-ime.packages.${pkgs.system}.default ];

# Cachix binary cache (optional, avoids building from source)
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

After installing, open **設定 → AI 変換** (or **AI 変換** on Android) to download a model in one click:

| Model | Size | Best for |
|---|---|---|
| **zenz v3.1 xsmall** | ~100 MB | Fast and lightweight — recommended for live conversion |
| **sweet-zenz v1.2 small** | ~380 MB | Higher accuracy for homophones, VRChat, tech, and internet terms |

> To apply a newly downloaded model: restart the apps you type in on Windows, run `fcitx5 -r` on Linux, or log out and back in on macOS.

### System Requirements

| | Minimum (Dictionary only) | Recommended (AI + Live Conversion) |
|---|---|---|
| **OS** | Windows 10 (64-bit) / macOS 15+ / Linux (64-bit, fcitx5) / Android 10+ | Windows 11 / macOS 15+ (Apple Silicon) / Linux / Android 12+ |
| **CPU** | 64-bit processor | Modern 4+ core 64-bit CPU |
| **RAM** | ~100 MB free (~250 MB with `xsmall`) | 4 GB+ total (512 MB+ free for `sweet-zenz v1.2 small`) |
| **Storage** | ~100 MB free (~200 MB with `xsmall`) | ~500 MB free (with `sweet-zenz v1.2 small`) |

---

## Handy Shortcuts

- **`Shift` + letter** — Type an English word without leaving Japanese mode
- **`Ctrl+Backspace`** — Undo the last commit back to its reading (Windows)
- **`Ctrl+F12`** — Log the last conversion to report an issue (Windows)
- **Single-tap modifiers** — Left and right Shift, Ctrl, and Alt (Option on macOS) can each be bound separately in **設定 → キー**

---

## More Information

- **Advanced settings, Linux notes & benchmarks:** [docs/ADVANCED.md](docs/ADVANCED.md)
- **Bug reports, building from source & contributing:** [CONTRIBUTING.md](CONTRIBUTING.md)
- **Security & download verification:** [SECURITY.md](SECURITY.md)

## Licenses

- **Code:** MIT ([LICENSE](LICENSE))
- **System dictionary:** Derived from Mozc OSS (including IPAdic and Okinawa dictionary) and [SudachiDict](https://github.com/WorksApplications/SudachiDict) (Apache-2.0, [assets/licenses/sudachidict.txt](assets/licenses/sudachidict.txt)).
- **English word list:** Derived from SCOWL / ESDB ([assets/licenses/english-words.txt](assets/licenses/english-words.txt)).
- **Wayland protocols (Linux):** [assets/licenses/wayland-protocols.txt](assets/licenses/wayland-protocols.txt).
- **AI models (optional, not bundled):** `zenz` (by Miwa Keita) and `sweet-zenz` ([model card](https://huggingface.co/haruuuuu-1256/sweet-zenz-v1.2-small-gguf)), licensed under CC BY-SA 4.0.
