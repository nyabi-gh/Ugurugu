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

| プラットフォーム | 動作環境 | 3.11.2 のファイル |
| --- | --- | --- |
| Windows | Windows 10 以降、x64 | [Windows インストーラー](https://github.com/nyabi-gh/Ugurugu/releases/download/v3.11.2/Ugurugu-3.11.2-Windows-x64-Setup.exe) |
| macOS | macOS 14 以降、Apple Silicon | [macOS ディスクイメージ](https://github.com/nyabi-gh/Ugurugu/releases/download/v3.11.2/Ugurugu-3.11.2-macOS-arm64.dmg) |
| Linux | x86_64、glibc 2.35 以降、X11 または Wayland、Vulkan ドライバー | [Linux AppImage](https://github.com/nyabi-gh/Ugurugu/releases/download/v3.11.2/Ugurugu-3.11.2-Linux-x64.AppImage) |

macOS では DMG を開き、`Ugurugu 3.app` をアプリケーションフォルダーに移します。Linux ではダウンロード先で `chmod +x Ugurugu-3.11.2-Linux-x64.AppImage` を実行してからファイルを開きます。

## はじめに

1. ブラシを選んで線を描きます。
2. **ゆらぎ** パネルで動きを選び、再生ボタンを押します。
3. 編集用の `.ugurugu` プロジェクトを保存します。
4. **ファイル** メニューから GIF や WebP で書き出します。

**F1** でヘルプを開くと、機能やショートカットを検索できます。

[ドキュメント一覧（韓国語）](docs/README.md)

起動時に未保存の作業が見つかったら、**復元** を選び、内容を確認して保存してください。

## アップデート

**ヘルプ → アップデートを確認…** · [3.11.2 の変更点（英語）](https://github.com/nyabi-gh/Ugurugu/releases/tag/v3.11.2)

[3.11.2 マニュアル（韓国語）](https://github.com/nyabi-gh/Ugurugu/blob/v3.11.2/docs/manual/ko/README.md)

**開発版**では、左のツールバーは初期設定で 2 列です。上部の **« ツール** をクリックすると 1 列になります。列数とツールの並び順は次回の起動時にも引き継がれます。

3.11.2 では、ツールバーのペンとエアブラシのボタンを分けました。初期設定では P でペン、B でエアブラシを選べます。レイヤーのプロパティと編集ボタンはレイヤー一覧の上に 2 段で並びます。

旧バージョンでも編集する場合は、元のファイルを別に保存してください。画像のゆらぎには 3.11.0 以降が必要です。レイヤーマスクや自由変形を使ったファイルは 3.9.2 では開けません。

[不具合の報告](https://github.com/nyabi-gh/Ugurugu/issues) · [セキュリティの問題を非公開で報告](SECURITY.md)

## クレジットとライセンス

- App icon artwork by seuppi

Copyright (C) 2026 Nyabi (nyabi-gh). [GPL-3.0-or-later](LICENSE) で配布しています。
ソースからのビルドは [BUILDING.md](BUILDING.md)、貢献の手順は
[CONTRIBUTING.md](CONTRIBUTING.md) をご覧ください。使用しているフォントと
ライブラリの通知は、アプリと一緒にインストールされる `THIRD_PARTY_NOTICES.txt` にあります。
