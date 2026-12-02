# 詳細ドキュメント（上級者向け）

[English](ADVANCED.md)

このページでは、内部仕様・ベンチマーク・設定ファイル・OS ごとの細かい注意点をまとめています。

## アーキテクチャと動作要件

- **辞書エンジン**: Mozc OSS 辞書＋SudachiDict 語彙のラティス探索（Viterbi / N-best、平均 約 0.13 ms）。
- **オンデバイス AI 変換（`zenz` / `sweet-zenz`）**: Rust ネイティブの GPT-2 推論。INT8（Q8）量子化行列積、AVX2+FMA / NEON カーネル、プレフィックス KV キャッシュ、読みガード付きニューラル生成ハイブリッドを採用し、ライブ変換中はバックグラウンドで動作します。
- **推奨 CPU**: 64bit CPU（`x86_64` / `aarch64`）全般で動作しますが、ライブ変換を低遅延で使うには 4 コア以上・**AVX2 + FMA**（Intel Haswell / AMD Excavator 以降）または **ARM64 NEON** 対応 CPU を推奨します。
- **メモリ・ストレージ目安**: 辞書のみ空き約 100 MB、`xsmall` はメモリ約 250 MB / ストレージ約 200 MB、`sweet-zenz-v1.2-small` はメモリ空き 512 MB 以上 / ストレージ約 500 MB。

### 変換精度・速度ベンチマーク

Windows（`x86_64` AVX2+FMA 環境）での Q8 量子化 `zenz` 実測値:

| 構成 | `eval/everyday.tsv`（206 件） | 平均変換時間 | 最大変換時間 |
|---|---|---|---|
| ラティスのみ | 99.0% | 約 0.13 ms | 約 3.0 ms |
| **+ zenz v3.1 xsmall（既定）** | **97.6%** | **約 4.6 ms** | **約 19.2 ms** |
| **+ sweet-zenz v1.2 small** | **99.0%** | **約 14.2 ms** | **約 81.5 ms** |

Mozc `evaluation.tsv`（397 件）では、ラティスのみ **76.8%** に対し `zenz` 併用で **89.7%**（参考: Mozc OSS **74.6%**）を達成しています。[AJIMEE-Bench](https://github.com/azooKey/AJIMEE-Bench) の評価も `sweet-cli data/system.dict eval-ajimee <evaluation_items.json>`（`SWEET_ZENZ` 指定可）で実行できます。

## プラットフォーム別の補足

### Windows
- **ホットスワップ更新**: 起動中のアプリごとに 1 回まで、アプリを再起動せずに新しいコアへ切り替えられます（それ以降の更新はアプリ再起動で反映）。
- **インストーラーのプレビュー**: `SweetIME-Setup.exe --preview` でシステムを変更せずに画面を確認できます。
- **プレリリース版フィードバック**: Windows のプレリリース版では[オプトインの変換フィードバック](../contrib/alpha-feedback/README.md)を利用できます。

### Linux (fcitx5)
- **インストーラーのオプション**: `install.sh` は `--prefix <dir>`、`--addon-dir <dir>`、`--uninstall` に対応しています。
- **自動更新**: fcitx5 の起動時に 1 日 1 回まで新しいリリースを確認し、デスクトップ通知（`notify-send`）で知らせます。通知または設定アプリの **更新する** を選ぶと、アーカイブをダウンロードして署名付き SHA-256 を検証し、`pkexec`（polkit）経由で同じ場所へ `install.sh` を実行して fcitx5 を再起動します。
- **Nix Flake / NixOS**: Flake と Cachix の設定は [README](../README.ja.md#インストール) を参照してください。NixOS 以外で Nix を使う場合は `cachix use sweet-ime && nix build github:frost-1256/sweet-ime` で `./result` にビルドできます。Nix ビルドはリリース通知のみ行い自動更新はしません。

- **GNOME（Wayland）**: GNOME には `wlr-layer-shell` がないため、候補ウィンドウは Sweet IME 独自のものではなく [Input Method Panel (KIMPanel)](https://extensions.gnome.org/extension/261/kimpanel/) GNOME Shell 拡張機能または fcitx5 の classicui で表示されます。そのため Sweet IME の候補ウィンドウテーマは適用されません。
- **Ubuntu（Snap 版 Firefox）**: 既定の Snap 版 Firefox では、どの fcitx5 IME でも変換中文字列や確定文字が出ない・候補がウィンドウ左上に寄る問題が起きることがあります。[Mozilla の APT リポジトリ](https://support.mozilla.org/kb/install-firefox-linux) から `.deb` 版を導入してください。
- **Niri での最初の 1 文字の診断**: Niri で入力欄にフォーカスした直後、最初の文字が直接入力になる場合は、`fcitx5 -r --verbose default=4,sweetime=5` で起動してログを確認できます。`First letter after input-context activation` のログには入力モード・修飾キーの状態・Sweet IME がキーを処理したかが出ます（入力した文字自体は含まれません）。

### Android
- **Simeji クラウド変換**: 任意機能（既定オフ、パスワード欄・シークレット欄では無効。[Simeji プライバシーポリシー](https://simeji.me/privacy/)）。
- **カスタムフォント**: 端末内の TTF / OTF フォントを指定できます。
- **フリック配列**: [フリック配列ガイド](../assets/android/flick-guide.png)を参照してください。

## 設定ファイル一覧・`config.txt` リファレンス

| ファイル | Windows (`%APPDATA%\SweetIME\`) | Linux (`$XDG_CONFIG_HOME/sweet-ime/`) | macOS (`~/Library/Application Support/SweetIME/`) |
|---|---|---|---|
| `config.txt` | 一般設定 | 一般設定 | 一般設定 |
| `keymap.txt` | キー割り当て | キー割り当て | キー割り当て |
| `romaji.tsv` | ローマ字テーブル（Mozc 形式） | ローマ字テーブル | ローマ字テーブル |
| `user_theme.txt` | 現在のユーザーテーマ | 現在のユーザーテーマ | — |
| `user_themes.txt` | 名前付き保存ユーザーテーマ | 名前付き保存ユーザーテーマ | — |
| `history.tsv` | 学習履歴 | 学習履歴 | 学習履歴 |
| `user_dict.tsv` | ユーザー辞書（Mozc / MS IME 形式インポート対応） | ユーザー辞書 | ユーザー辞書 |
| `reports.tsv` | 誤変換レポート | 誤変換レポート | 誤変換レポート |
| `apps.txt` | アプリ別初期モード | — | — |
| `zenz.swz` | `%LOCALAPPDATA%\SweetIME\` | `$XDG_DATA_HOME/sweet-ime/` | `~/Library/Application Support/SweetIME/` |

`config.txt` の例:

```ini
live_conversion = on          # ライブ変換
live_debounce_ms = 0          # バックグラウンド AI ライブ変換の待機時間 (ms, 0〜500)
suggestions = on              # 予測変換
halfwidth_space = off         # 未入力時の Space で半角スペースを入力 (Android は既定 on)
always_show_suggestions = off # 1 文字入力時などにも予測候補を表示
simeji_cloud = off            # Space 変換に Simeji 顔文字候補を追加 (プライベート時は無効)
show_typed_input = off        # 打ったローマ字を近くに表示 (Windows)
neural = on                   # zenz モデルによる並べ替え
learning = on                 # 選んだ候補の学習
private_mode = off            # 学習・ユーザー辞書を使わず、入力内容を保存しない
mode_indicator = on           # 入力モード切替時にカーソル付近へ「あ」/「A」を表示
theme = default               # default, light, dark, sakura, matcha, midnight, lavender, dracula, adwaita, custom
window_fade = on              # 候補ウィンドウのフェードと設定画面のアニメーション
animation_speed = fast        # fast, normal, slow
gaming_mode = off             # 虹色アニメーション枠線 (Windows / Linux)
update_check = on             # GitHub Releases の更新確認
dates = on                    # きょう / いま -> 日付・時刻候補
emoji = on                    # えがお -> 😊, かお -> 顔文字
calculator = on               # 1+2*3= -> 7
undo_commit = on              # 確定直後の Ctrl+Backspace で読みに戻す
private_fields = on           # パスワード欄・シークレットウィンドウで学習しない
english_words = on            # 文中の英単語変換
english_katakana = on         # カタカナ語を優先表示 (best -> ベスト)
shift_one_word = on           # Shift 英字入力を 1 単語で日本語へ戻す
auto_low_load = on            # システム高負荷時に CPU・メモリ使用量を自動で抑える
```
