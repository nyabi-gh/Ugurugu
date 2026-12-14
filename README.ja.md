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

> [!NOTE]
> macOS 版と Linux 版は 3.6.3 で初めて公開しました。実際のペンタブレットではまだ十分に試していないので、おかしな点があればお知らせください。
> 2.1.0 以降に保存した `.ugu` ファイルは Ugurugu 3 で開けます。それより古いファイルは [2.2.13](https://github.com/nyabi-gh/Ugurugu/releases/tag/v2.2.13) で一度保存し直してください。

## ダウンロード

[最新リリース](https://github.com/nyabi-gh/Ugurugu/releases/latest)からお使いのコンピューターに合うファイルをダウンロードしてください。

| プラットフォーム | 動作環境 |
| --- | --- |
| Windows | Windows 10 以降、64 ビット |
| macOS | macOS 14 以降、Apple Silicon |
| Linux | 64 ビット (x86_64)、glibc 2.35 以降 (Ubuntu 22.04 以降など)、X11 または Wayland、Vulkan ドライバー |

- **Windows**: インストール時に「Windows によって PC が保護されました」と表示されたら、**詳細情報 → 実行** を選んでください。
- **macOS**: dmg を開き、`Ugurugu 3.app` をアプリケーションフォルダーにドラッグします。ショートカットの `Ctrl` は macOS では `⌘` です。
- **Linux**: ファイルに実行権限を付けて (`chmod +x Ugurugu-*.AppImage`) 実行します。

どの版も、新しいバージョンが出るとアプリが自分で知らせます。

## はじめに

1. ブラシを選んで線を描きます。
2. **ゆらぎ** パネルで動きを選び、再生ボタンを押します。
3. 編集用の `.ugurugu` プロジェクトを保存します。
4. **ファイル** メニューから GIF や WebP で書き出します。

ヘルプ（初期設定は F1）で使い方や現在のショートカットを検索できます。

**3.9.2 での変更点** · 描画ツールを切り替えずに Ctrl＋クリック（Mac は⌘＋クリック）で絵のレイヤーを選べます。**レイヤーカラー**で暗部と明部の色を指定すると、元の絵と透明度を保ったまま色を変えられます。この効果をオンにして保存したファイルは 3.9.1 以前では開けません。[変更点（英語）](release-notes/3.9.2.en.md)

**滑らかな線を描くには**、ブラシを選んで F5 でツール設定を開き、**手ぶれ補正**を強くします。速く描くときにペンが遅れて感じられる場合は **速度による調整** をオンにしてください。

## できること

- **ゆらぎ** — 動きの強さや雰囲気を選び、レイヤーごとに動かしたり止めたりできます。
- **アニメーション** — レイヤーにキーを置いて移動・回転・拡大縮小したり、アニメーションフォルダーでコマごとに描いたりできます(アニメーション → アニメーションツール)。
- **描画** — ペン・マーカー・エアブラシ・スプレー・色混ぜブラシと筆圧カーブ、入り抜き、直線・図形、グラデーション、折れ線・選択ペン／選択範囲消し、囲って塗る（線画認識）、領域拡縮、自由変形、テキスト。
- **レイヤーとフィルター** — 18種の合成モード、非破壊レイヤーマスク、レイヤーカラー・境界効果に加え、色相・彩度・明度／明るさ・コントラスト／レベル補正／トーンカーブ／カラーバランス／ガウスぼかし／グラデーションマップ／スクリーントーンのフィルターレイヤー。
- **ドット絵** — ピクセルモードでくっきりしたドット絵を描き、大きく拡大して書き出せます。
- **作業パネルと PSD** — カラーセット・ヒストリー・サブビューパネル、複数タブ作業、マルチレイヤー `.psd` の読み込み・書き出しに対応します。
- **自分好みに** — パネル配置、ライト・ダークテーマ、ショートカットと修飾キー設定を変えられます。復元データが残っていれば次の起動時に作業を復元できます。

設定は **編集 → 設定**(`Ctrl+K`)にあります。macOS ではアプリメニュー(`⌘K`)にあります。

## よく使うショートカット（初期設定は CLIP STUDIO PAINT風）

| キー | 操作 |
| --- | --- |
| `B` · `P` / `E` | ブラシ / 消しゴム |
| `M` / `Ctrl+T` | 選択 / 選択範囲を変形（未選択なら現在のペイントレイヤーの絵全体） |
| `Space` + ドラッグ、スクロール | キャンバスの移動、拡大・縮小 |
| `Ctrl+Z` / `Ctrl+Y` | 元に戻す / やり直す |
| `I` または `Alt` + クリック | 色を拾う |

初期設定では P はブラシです。再生ボタンを押すか、**設定 → ショートカット** で再生キーを割り当ててください。以前のように P で再生するには **Ugurugu** の配列を選びます。個別に設定したキーはそのまま使えます。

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
