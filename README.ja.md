<p align="center">
  <img src="resources/icons/Ugurugu.png" width="112" alt="Ugurugu アプリアイコン">
</p>

<h1 align="center">Ugurugu</h1>

<p align="center">
  絵がゆらゆら動き出すお絵かきアプリです。
</p>

<p align="center">
  <a href="https://github.com/nyabi-gh/Ugurugu/releases/latest"><img src="https://img.shields.io/github/v/release/nyabi-gh/Ugurugu?style=flat-square&color=ffc94a" alt="Latest release"></a>
  <a href="https://github.com/nyabi-gh/Ugurugu/releases"><img src="https://img.shields.io/endpoint?url=https%3A%2F%2Fraw.githubusercontent.com%2Fnyabi-gh%2FUgurugu%2Fdownload-badge%2Fdownloads.json&style=flat-square" alt="Downloads"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0--or--later-ffc94a?style=flat-square" alt="License"></a>
</p>

<p align="center"><a href="README.md">KR</a> · <a href="README.en.md">EN</a> · <b>JP</b></p>

線を引くだけで、手描きアニメーションのように絵が生き生きと動き出します。
動く絵は GIF や WebP で保存して、どこにでも投稿できます。

## ダウンロード

[正式版 3.9.2](https://github.com/nyabi-gh/Ugurugu/releases/tag/v3.9.2) · [3.9.2 の変更点（英語）](release-notes/3.9.2.en.md) · [最新リリース](https://github.com/nyabi-gh/Ugurugu/releases/latest)

| プラットフォーム | 動作環境 | 3.9.2 のファイル |
| --- | --- | --- |
| Windows | Windows 10 以降、x64 | `Ugurugu-3.9.2-Windows-x64-Setup.exe` |
| macOS | macOS 14 以降、Apple Silicon | `Ugurugu-3.9.2-macOS-arm64.dmg` |
| Linux | x86_64、glibc 2.35 以降、X11 または Wayland、Vulkan ドライバー | `Ugurugu-3.9.2-Linux-x64.AppImage` |

Windows ではインストーラーを実行します。macOS では DMG を開き、`Ugurugu 3.app` をアプリケーションフォルダーにドラッグします。Linux ではダウンロード先で `chmod +x Ugurugu-3.9.2-Linux-x64.AppImage` を実行し、AppImage を開きます。

macOS 版と Linux 版は、実際のペンタブレットでの検証がまだ限られています。どの版でもアプリ内で更新を確認できます。

## はじめに

1. ブラシを選んで線を描きます。
2. **ゆらぎ** パネルで動きを選び、再生ボタンを押します。
3. 編集用の `.ugurugu` プロジェクトを保存します。
4. **ファイル** メニューから GIF や WebP で書き出します。

ヘルプ（初期設定は F1）で使い方や現在のショートカットを検索できます。2.1.0 以降で保存した `.ugu` ファイルも開けます。古いファイルは [2.2.13](https://github.com/nyabi-gh/Ugurugu/releases/tag/v2.2.13) で保存し直してください。

**3.9.2 では**、描画中に Ctrl＋クリック（Mac では ⌘＋クリック）でその位置のレイヤーを選択できます。**レイヤーカラー**で暗部と明部の色を指定すると、元の絵と透明度を保ったまま色を変えられます。この効果をオンにして保存したファイルは 3.9.1 以前では開けません。

**滑らかな線を描くには**、ブラシを選んで F5 でツール設定を開き、**手ぶれ補正**を強くします。速く描くときにペンが遅れて感じられる場合は **速度による調整** をオンにしてください。

## できること

- **ゆらぎ**で線の動き方を決め、レイヤーごとに動かすかどうかを選べます。
- **アニメーション → アニメーションツール**で、キーを使ってレイヤーを移動・回転・拡大縮小したり、アニメーションフォルダーでコマごとに描いたりできます。
- **色や質感**はグラデーション、グラデーションマップ、スクリーントーン、パターンで調整できます。ピクセルモードの絵は整数倍に拡大して書き出せます。
- **編集 → 設定**（Ctrl＋K、macOS ではアプリメニューの ⌘＋K）で作業環境やショートカットを変更できます。起動時に復旧データが見つかったら、内容を確認して保存してください。

## 開発版で変わること

以下は[次のバージョンの変更点（英語）](release-notes/3.10.0.en.md)です。3.9.2 の配布版には含まれません。

<img src="docs/manual/layer-bar.png" width="420" alt="開発版のレイヤー操作。左にその他の操作、右にレイヤー追加、グループ化、下のレイヤーと結合、マスク、削除。上がダーク、下がライト。">

- **レイヤーパネル**の下部右側に、レイヤー追加、選択したレイヤーのグループ化、下のレイヤーと結合、マスク追加、削除が並びます。左の **⋯** から複製、グループ解除、上下への移動、フィルターレイヤーの追加ができます。マスクを追加すると選択範囲内だけが表示され、選択範囲がなければ全体が表示されます。
- **通過グループ**にクリッピングすると、グループ内のレイヤーに描かれた部分だけが表示されます。参照レイヤーしかないグループでは、クリッピングした絵も書き出されません。
- **レイヤーの結合**で現在のフレームの色が変わる場合は、元のレイヤーを置き換える前に確認が表示されます。アニメーションを残して静止画を作るには、**表示レイヤーのコピーを結合**を選びます。
- **描画ツール**に色混ぜ、線の入り抜き、自由変形、選択ペンが加わります。
- **ヒストリー**で編集した時点に戻れます。編集中のマスクがなくなると、描画先はレイヤーに戻ります。**サブビュー**で新しい資料画像を開けなかった場合は、前の画像と表示設定が維持されます。
- **PSD** で現在のフレームのレイヤーを受け渡せます。色調補正やぼかしのフィルターを適用した場合は、合成済みの画像の下に編集用レイヤーが非表示で保存されます。アニメーションとフィルター設定は `.ugurugu` に保存してください。新機能を使う前に 3.9.2 用の原本も残しておきましょう。

## よく使うショートカット（初期設定は CLIP STUDIO PAINT風）

| 操作 | 正式版 3.9.2 | 開発版 |
| --- | --- | --- |
| 描画 | `P` と `B` はどちらもブラシ | `P` ペン · `B` ブラシ · `J` 色混ぜ |
| 描画中のレイヤー選択 | `Ctrl`＋クリック | `Ctrl+Shift`＋クリック |
| 選択と変形 | `M` 選択 · `Ctrl+T` 変形 | 同じキーに加え、`Ctrl+Shift+T` で自由変形 |
| レイヤー移動 | アニメーションツールをオンにして `K` でキーを編集 | `K` で絵を移動。アニメーションツールがオンならキーを編集 |
| レイヤーの結合 | `Ctrl+E` 下のレイヤーと結合 | `Ctrl+E` 下のレイヤーと結合 · `Ctrl+Shift+E` 表示レイヤーを結合 |
| 描画中の移動 | `Space`＋ドラッグで表示を移動 | `Ctrl`＋ドラッグで絵を移動 · `Space`＋ドラッグで表示を移動 |

どちらの版でも `E` で消しゴム、`I` でスポイトを選べます。`Ctrl+Z` で元に戻し、`Ctrl+Y` でやり直します。macOS ではこれらの Ctrl を ⌘ に置き換えます。

再生には再生ボタンを使います。P で再生するには **設定 → ショートカット** で **Ugurugu** の配列を選んでください。個別に設定したキーが優先されます。

## 困ったときは

[GitHub の Issue](https://github.com/nyabi-gh/Ugurugu/issues) に、何をしていて何が
起きたかを書いてください。**設定 → 情報** の診断情報とログを添えていただくと、
早く直せます。

セキュリティ上の問題は [SECURITY.md](SECURITY.md) に従って非公開で報告してください。

## クレジットとライセンス

- App icon artwork by seuppi

Copyright (C) 2026 Nyabi (nyabi-gh). [GPL-3.0-or-later](LICENSE) で配布しています。
ソースからのビルドは [BUILDING.md](BUILDING.md)、貢献の手順は
[CONTRIBUTING.md](CONTRIBUTING.md) をご覧ください。使用しているフォントと
ライブラリの通知は、アプリと一緒にインストールされる `THIRD_PARTY_NOTICES.txt` にあります。
