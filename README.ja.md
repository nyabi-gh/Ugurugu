<p align="center">
  <img src="resources/icons/Ugurugu.png" width="112" alt="Ugurugu アプリアイコン">
</p>

<h1 align="center">Ugurugu</h1>

<p align="center">
  線を引くだけで絵がゆらゆら動き出します。GIF や WebP で保存して共有できます。
</p>

<p align="center">
  <a href="https://github.com/nyabi-gh/Ugurugu/releases/latest"><img src="https://img.shields.io/github/v/release/nyabi-gh/Ugurugu?style=flat-square&color=ffc94a" alt="Latest release"></a>
  <a href="https://github.com/nyabi-gh/Ugurugu/releases"><img src="https://img.shields.io/endpoint?url=https%3A%2F%2Fraw.githubusercontent.com%2Fnyabi-gh%2FUgurugu%2Fdownload-badge%2Fdownloads.json&style=flat-square" alt="Downloads"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0--or--later-ffc94a?style=flat-square" alt="License"></a>
</p>

<p align="center"><a href="README.md">KR</a> · <a href="README.en.md">EN</a> · <b>JP</b></p>

<p align="center">
  <strong><a href="docs/manual/ko/README.md">使い方ガイド（韓国語）</a></strong> ·
  <a href="docs/manual/ko/shortcuts.md">ショートカット（韓国語）</a> ·
  <a href="#ダウンロード">ダウンロード</a>
</p>

<p align="center">
  <img src="docs/images/nyabi.gif" width="640" alt="ゆらぎを使った手描きアニメーションの例">
</p>

## ダウンロード

**[3.10.2 ユーザーマニュアル（韓国語）](https://github.com/nyabi-gh/Ugurugu/blob/v3.10.2/docs/manual/ko/README.md)**

| プラットフォーム | 動作環境 | 3.10.2 のファイル |
| --- | --- | --- |
| Windows | Windows 10 以降、x64 | [Windows インストーラー](https://github.com/nyabi-gh/Ugurugu/releases/download/v3.10.2/Ugurugu-3.10.2-Windows-x64-Setup.exe) |
| macOS | macOS 14 以降、Apple Silicon | [macOS ディスクイメージ](https://github.com/nyabi-gh/Ugurugu/releases/download/v3.10.2/Ugurugu-3.10.2-macOS-arm64.dmg) |
| Linux | x86_64、glibc 2.35 以降、X11 または Wayland、Vulkan ドライバー | [Linux AppImage](https://github.com/nyabi-gh/Ugurugu/releases/download/v3.10.2/Ugurugu-3.10.2-Linux-x64.AppImage) |

macOS では DMG を開き、`Ugurugu 3.app` をアプリケーションフォルダーに移します。Linux ではダウンロード先で `chmod +x Ugurugu-3.10.2-Linux-x64.AppImage` を実行してからファイルを開きます。

## はじめに

1. ブラシを選んで線を描きます。
2. **ゆらぎ** パネルで動きを選び、再生ボタンを押します。
3. 編集用の `.ugurugu` プロジェクトを保存します。
4. **ファイル** メニューから GIF や WebP で書き出します。

**F1** でヘルプを開くと、機能やショートカットを検索できます。

[ドキュメント一覧（韓国語）](docs/README.md)

起動時に未保存の作業が見つかったら、**復元** を選び、内容を確認して保存してください。

## 3.10.2 へのアップデート

**ヘルプ → アップデートを確認…** を選びます。インストール済みのバージョンは **設定 → 情報** で確認できます。3.10.0 で保存したプロジェクトはそのまま開けます。

- **3.9.2 でも編集する場合は、元のファイルを別名で保存してください。** レイヤーマスクや自由変形を使ったファイルは 3.9.2 では開けません。
- 初期設定では **P** でペン、**B** でブラシ、**J** で色混ぜを選べます。描画ツールの使用中は **Ctrl+ドラッグ** で絵を移動し、**Ctrl+Shift+クリック** でレイヤーを選択します。Mac では Ctrl の代わりに ⌘ を使います。
- PSD でほかのアプリとレイヤーをやり取りできます。PSD に書き出されるのは現在のフレームだけなので、アニメーションは `.ugurugu` 形式で保存してください。

## 3.10.2 の変更点

- ツール設定の一番上でブラシを選びます。一覧が折りたたまれているときはプリセット名をクリックしてください。
- テキストツールで TTF・OTF ファイルを開くと、インストールせずに現在のウィンドウで使えます。
- 色混ぜ、選択ペン、選択消しゴムでドラッグ中もブラシの円が表示されます。自由変形では変更された範囲だけを更新します。
- トーンカーブをクリックすると制御点を追加できます。F1 ヘルプでメニュー名を検索すると、そのメニューのショートカットがすべて表示されます。

[変更点の一覧（英語）](https://github.com/nyabi-gh/Ugurugu/releases/tag/v3.10.2)

## 開発版のレイヤーパネル

レイヤー一覧の下には、上段に追加・結合・削除などの操作、下段にクリッピング・参照・ロックなどの設定が並びます。参照レイヤーのアイコンは従来どおり灯台です。

[ボタンの配置を見る](docs/manual/layer-bar.png) · [開発版の変更点（英語）](release-notes/3.10.3.en.md)

[不具合の報告](https://github.com/nyabi-gh/Ugurugu/issues) · [セキュリティの問題を非公開で報告](SECURITY.md)

## クレジットとライセンス

- App icon artwork by seuppi

Copyright (C) 2026 Nyabi (nyabi-gh). [GPL-3.0-or-later](LICENSE) で配布しています。
ソースからのビルドは [BUILDING.md](BUILDING.md)、貢献の手順は
[CONTRIBUTING.md](CONTRIBUTING.md) をご覧ください。使用しているフォントと
ライブラリの通知は、アプリと一緒にインストールされる `THIRD_PARTY_NOTICES.txt` にあります。
