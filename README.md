<p align="center">
  <img src="assets/icon/sweet-ime-128.png" width="96" height="96" alt="Sweet IME アイコン">
</p>

<h1 align="center">Sweet IME</h1>

<p align="center">
  軽くてプライベートな、ライブ変換・端末内 AI 変換対応の日本語入力（IME）<br>
  <b>Windows</b>・<b>Linux (fcitx5)</b>・<b>macOS</b>・<b>Android</b> 対応
</p>

<p align="center">
  <a href="https://github.com/frost-1256/sweet-ime/releases/latest"><img src="https://img.shields.io/github/v/release/frost-1256/sweet-ime?style=flat-square" alt="Latest Release"></a>
  <a href="https://github.com/frost-1256/sweet-ime/actions/workflows/windows.yml"><img src="https://img.shields.io/github/actions/workflow/status/frost-1256/sweet-ime/windows.yml?branch=main&style=flat-square&label=CI" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/frost-1256/sweet-ime?style=flat-square" alt="License"></a>
</p>

---

## Sweet IME の特徴

- **ライブ変換 ＋ 端末内 AI 変換**<br>
  変換キーを押さなくても、打ちながら自然な漢字になります。無料の AI モデルを追加すれば、文脈を読んで同音異義語や VRChat・技術用語・ネット用語まで高精度に変換。入力ももたつきません。

- **プライバシー重視（既定で完全オフライン）**<br>
  変換も学習も既定ではすべて端末内で完結し、任意機能（クラウド変換や[変換データの提供](PRIVACY.md)）を有効にしない限り入力内容を外部に送りません。パスワード欄（macOS はセキュア入力時）やシークレットウィンドウ（Windows / Android）では学習せず、ワンクリックで**プライベートモード**にも切り替えられます。

- **日本語モードのまま英語も自然に入力**<br>
  `Shift` から打ち始めれば英単語をそのまま入力でき、後ろに日本語が続くと自動で切り替わります（`Googlehakensaku` → `Googleは検索`）。文中の英単語（`korehabestdesu` → `これはベストです`）や URL もそのまま打てて、タイポも自動補正します。

- **見た目を自由にカスタマイズ（Windows / Linux）**<br>
  OS のライト/ダークやアクセントカラーに追従するほか、色や透過度を自由に変えたオリジナルテーマを保存できます。虹色に光るゲーミングモードも選べます。

- **マルチプラットフォーム対応**<br>
  Windows・Linux（fcitx5）・macOS・Android で同じ変換エンジンと操作感で使えます。

---

## インストール

**[最新リリース](https://github.com/frost-1256/sweet-ime/releases/latest)** からお使いの OS 向けファイルをダウンロードしてください。

- **Windows（10 / 11・64bit）**<br>
  `SweetIME-Setup.exe` を実行します。更新も設定アプリから自動で確認できます。
- **macOS（15 以降）**<br>
  `SweetIME-macOS.zip` を展開して **Install Sweet IME.command** を実行し、再ログイン後に **システム設定 → キーボード → テキスト入力** から **Sweet IME** を追加します。
- **Android（10 以降）**<br>
  `SweetIME-Android.apk` をインストールし、アプリからキーボードを有効にします。QWERTY・12キーフリック・ハードウェアキーボードに対応しています。

<details>
<summary><b>Linux（fcitx5）</b> — ビルド済みバイナリ / Nix Flake・Cachix</summary>
<br>

**ビルド済みバイナリ（Ubuntu / Arch / Fedora など）:**<br>
`x86_64` または `aarch64` 向けの `.tar.gz` を展開して `sudo ./install.sh` を実行し、`fcitx5 -r` で再起動して `fcitx5-configtool` から **Sweet IME** を追加します。

**Nix Flake / NixOS（Cachix バイナリキャッシュ対応）:**
```nix
# flake.nix inputs
sweet-ime.url = "github:frost-1256/sweet-ime";

# NixOS / Home Manager
i18n.inputMethod.fcitx5.addons = [
  inputs.sweet-ime.packages.${pkgs.system}.default
];

# Cachix バイナリキャッシュ（任意）
nix.settings = {
  extra-substituters = [ "https://sweet-ime.cachix.org" ];
  extra-trusted-public-keys = [
    "sweet-ime.cachix.org-1:KrnImhtgcdSD1qlYusdBprFJWl/AsgL24H+QUwDZbIY="
  ];
};
```
Nix 版の更新は `nix flake update sweet-ime` を実行して再ビルドしてください。

※GNOME（Wayland）や Ubuntu の Snap 版 Firefox での注意点は [詳細ドキュメント](docs/ADVANCED.md) を参照してください。
</details>

### AI 変換モデルの追加（任意）

設定アプリの **AI 変換**（Android はアプリ内の **AI 変換**）からワンクリックで追加できます。

- **zenz v3.1 xsmall**（約 100 MB）— 軽くて速い。ライブ変換におすすめ
- **sweet-zenz v1.2 small**（約 380 MB）— 高精度。同音異義語や VRChat・技術用語・ネット用語に強い

> 追加したモデルを反映するには、Windows は入力先アプリの再起動、Linux は `fcitx5 -r`、macOS は再ログインが必要です。

### 動作要件

- **OS**: Windows 10/11（64bit）、macOS 15 以降、Linux（64bit・fcitx5）、Android 10 以降
- **CPU**: 64bit プロセッサ（AI 変換＋ライブ変換には 4 コア以上の比較的新しい CPU を推奨）
- **メモリ**: 空き約 100 MB（辞書のみ）/ 約 250 MB（`xsmall`）/ 空き 512 MB 以上（`sweet-zenz v1.2 small`）
- **ストレージ**: 空き約 100 MB（辞書のみ）/ 約 200 MB（`xsmall`）/ 約 500 MB（`sweet-zenz v1.2 small`）

---

## 便利な操作

- **`Shift` + 英字** — 日本語モードのまま英単語を入力
- **`Ctrl+Backspace`** — 確定直後に読みへ戻す（Windows）
- **`Ctrl+F12`** — 直前の変換結果を誤変換レポートとして記録（Windows）
- **修飾キーの単押し割り当て** — 左右の Shift / Ctrl / Alt（macOS は Option）をそれぞれ別々に **設定 → キー** から割り当て可能

---

## 詳細・開発者向け情報

- [設定ファイル・Linux の詳細・ベンチマーク](docs/ADVANCED.md)
- [バグ報告・ソースからのビルド・テスト](CONTRIBUTING.md)
- [セキュリティ・ダウンロードの検証](SECURITY.md)
- [プライバシーポリシー（変換データの提供）](PRIVACY.md)

## ライセンス

- **ソースコード**: MIT（[LICENSE](LICENSE)）
- **システム辞書**: Mozc OSS 辞書（IPAdic・沖縄辞書を含む）および [SudachiDict](https://github.com/WorksApplications/SudachiDict)（Apache-2.0、[sudachidict.txt](assets/licenses/sudachidict.txt)）
- **英単語リスト**: SCOWL / ESDB（[english-words.txt](assets/licenses/english-words.txt)）
- **Wayland プロトコル（Linux）**: [wayland-protocols.txt](assets/licenses/wayland-protocols.txt)
- **AI モデル（任意・非同梱）**: `zenz`（Miwa Keita 氏）・`sweet-zenz`（[モデルカード](https://huggingface.co/haruuuuu-1256/sweet-zenz-v1.2-small-gguf)）、CC BY-SA 4.0
