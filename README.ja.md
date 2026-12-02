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

<p align="center">
  <a href="README.md">English</a> · <b>日本語</b>
</p>

---

## Sweet IME の特徴

- **ライブ変換 ＋ 端末内 AI 変換**: 変換キーを押さなくても、打ちながら自然な漢字に変換されます。無料の AI モデルを追加すれば、前後の文脈を読んで同音異義語や VRChat・技術用語・ネット用語まで高精度に変換。バックグラウンドで動くので入力がもたつきません。
- **完全オフライン・プライバシー重視**: 変換も学習もすべて自分の端末内で完結し、入力内容をクラウドに送りません。パスワード欄やシークレットウィンドウでは学習せず、ワンクリックで切り替えられる**プライベートモード**も備えています。
- **日本語モードのまま英語も自然に入力**: `Shift` を押しながら打ち始めるだけで英単語を入力でき、後ろに日本語が続くと自動で切り替わります（`Googlehakensaku` → `Googleは検索`）。文中の英単語（`korehabestdesu` → `これはベストです`）や URL・メールアドレスもそのまま打てて、ローマ字の打ち間違いも自動で補正します。
- **見た目を自由にカスタマイズ（Windows / Linux）**: OS のライト/ダークやアクセントカラーに追従するほか、色や背景の透過度を自由に変えたオリジナルテーマを作って保存できます。虹色に光るゲーミングモードも選べます。
- **マルチプラットフォーム対応**: Windows・Linux（fcitx5）・macOS・Android で同じ変換エンジンと操作感で使えます。

---

## インストール

**[最新リリース](https://github.com/frost-1256/sweet-ime/releases/latest)** からお使いの OS 向けファイルをダウンロードしてください。

- **Windows（10 / 11・64bit）**: `SweetIME-Setup.exe` を実行します。更新も設定アプリから自動で確認できます。
- **macOS（15 以降）**: `SweetIME-macOS.zip` を展開して **Install Sweet IME.command** を実行し、再ログイン後に **システム設定 → キーボード → テキスト入力** から **Sweet IME** を追加します。
- **Android（10 以降）**: `SweetIME-Android.apk` をインストールし、アプリからキーボードを有効にします。QWERTY・12キーフリック・ハードウェアキーボードに対応しています。

<details>
<summary><b>Linux（fcitx5）</b> — ビルド済みバイナリ / Nix Flake・Cachix</summary>

**ビルド済みバイナリ（Ubuntu / Arch / Fedora など）:**
`SweetIME-Linux-{x86_64,aarch64}.tar.gz` を展開して `sudo ./install.sh` を実行し、`fcitx5 -r` で再起動して `fcitx5-configtool` から **Sweet IME** を追加します。

**Nix Flake / NixOS（Cachix バイナリキャッシュ対応）:**
```nix
# flake.nix inputs
sweet-ime.url = "github:frost-1256/sweet-ime";

# NixOS / Home Manager
i18n.inputMethod.fcitx5.addons = [ inputs.sweet-ime.packages.${pkgs.system}.default ];

# Cachix バイナリキャッシュ（任意・ビルド時間を短縮）
nix.settings = {
  extra-substituters = [ "https://sweet-ime.cachix.org" ];
  extra-trusted-public-keys = [
    "sweet-ime.cachix.org-1:KrnImhtgcdSD1qlYusdBprFJWl/AsgL24H+QUwDZbIY="
  ];
};
```
Nix 版の更新は `nix flake update sweet-ime` を実行して再ビルドしてください。

※GNOME（Wayland）や Ubuntu の Snap 版 Firefox での注意点は [詳細ドキュメント](docs/ADVANCED.ja.md) を参照してください。
</details>

### AI 変換モデルの追加（任意）

インストール後、設定アプリの **AI 変換**（Android はアプリ内の **AI 変換**）からワンクリックで追加できます。

| モデル | 容量 | 特徴 |
|---|---|---|
| **zenz v3.1 xsmall** | 約 100 MB | 軽くて速い。ライブ変換におすすめ |
| **sweet-zenz v1.2 small** | 約 380 MB | 高精度。同音異義語や VRChat・技術用語・ネット用語に強い |

> 追加したモデルを反映するには、Windows は入力先アプリの再起動、Linux は `fcitx5 -r`、macOS は再ログインが必要です。

### 動作要件

| 項目 | 最低（辞書のみ） | 推奨（AI 変換＋ライブ変換） |
|---|---|---|
| **OS** | Windows 10（64bit）/ macOS 15 以降 / Linux（64bit・fcitx5）/ Android 10 以降 | Windows 11 / macOS 15 以降（Apple Silicon）/ Linux / Android 12 以降 |
| **CPU** | 64bit プロセッサ | 4 コア以上の比較的新しい 64bit CPU |
| **メモリ（RAM）** | 空き約 100 MB（`xsmall` 利用時は約 250 MB） | 搭載 4 GB 以上（`sweet-zenz v1.2 small` 利用時は空き 512 MB 以上） |
| **ストレージ** | 空き約 100 MB（`xsmall` 利用時は約 200 MB） | 空き約 500 MB（`sweet-zenz v1.2 small` 込み） |

---

## 便利な操作

- **`Shift` + 英字** — 日本語モードのまま英単語を入力
- **`Ctrl+Backspace`** — 確定直後に読みへ戻す（Windows）
- **`Ctrl+F12`** — 直前の変換結果を誤変換レポートとして記録（Windows）
- **修飾キーの単押し割り当て** — 左右の Shift / Ctrl / Alt（macOS は Option）をそれぞれ別々に、**設定 → キー** から割り当て可能

---

## 詳細・開発者向け情報

- **設定ファイル・Linux の詳細・ベンチマーク**: [docs/ADVANCED.ja.md](docs/ADVANCED.ja.md)
- **バグ報告・ソースからのビルド・テスト**: [CONTRIBUTING.ja.md](CONTRIBUTING.ja.md)
- **セキュリティ・ダウンロードの検証**: [SECURITY.md](SECURITY.md)

## ライセンス

- **ソースコード**: MIT（[LICENSE](LICENSE)）
- **システム辞書**: Mozc OSS 辞書（IPAdic・沖縄辞書を含む）および [SudachiDict](https://github.com/WorksApplications/SudachiDict)（Apache-2.0、[assets/licenses/sudachidict.txt](assets/licenses/sudachidict.txt)）を利用しています。
- **英単語リスト**: SCOWL / ESDB（[assets/licenses/english-words.txt](assets/licenses/english-words.txt)）。
- **Wayland プロトコル（Linux）**: [assets/licenses/wayland-protocols.txt](assets/licenses/wayland-protocols.txt)。
- **AI モデル（任意・非同梱）**: `zenz`（Miwa Keita 氏）・`sweet-zenz`（[モデルカード](https://huggingface.co/haruuuuu-1256/sweet-zenz-v1.2-small-gguf)）、ライセンスは CC BY-SA 4.0。
