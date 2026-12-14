# Maplay

[English](README.md)

Rust で書いた、軽量でネイティブな macOS 用の音楽プレーヤーです。

Maplay は、すでに持っているファイルをそのまま再生します。取り込みもコピーも不要です。
音楽フォルダを指定すると、検索できる高速なライブラリを常に最新に保ちます。音は Core Audio に直接出力し、
ギャップレス再生と、任意で使えるビットパーフェクトモードに対応しています。

Maplay は個人のプロジェクトです。Apple Silicon の Mac で毎日使っていて、動作確認は 1 台の Mac で行っています。
Apple とは関係がなく、Apple の承認を受けたものでもありません。

![ダークモードで全曲一覧を表示し、1曲を再生している Maplay](docs/screenshots/tracks-dark.png)

<sub>スクリーンショットは、架空のアーティストと生成したジャケットで作ったデモ用ライブラリです。</sub>

## 主な機能

- FLAC、ALAC、MP3、AAC（HE-AAC を含む）、WAV、AIFF、Ogg Vorbis
- ギャップレス再生（AAC / MP3 のエンコーダ遅延と末尾のパディングも補正）
- ビットパーフェクトモード: 出力デバイスのサンプルレートを曲ごとに合わせ、ソフトウェア音量を使いません。
  任意で排他アクセス（hog mode）も使えます。成立しない Bluetooth や AirPlay の出力では選べません
- 出力デバイスの選択（デバイスが抜かれたときはデフォルトの出力に切り替え）
- 選んだフォルダからライブラリを作成: ファイルはコピーも移動もせず、変更は自動で検知し（FSEvents）、
  再スキャンは差分だけです
- アルバム・アーティスト・ジャンル・全曲で閲覧でき、すぐに検索できます。一覧は仮想化していて、数万曲でも軽快です
- プレイリスト（通常の `.m3u8` ファイル）、キュー（Up Next）、シャッフル、リピート
- アルバムアート（タグの画像か `cover.jpg` / `folder.png`。サムネイルをキャッシュ）
- メディアキーと「再生中」表示
- ライト・ダーク・システム連動のテーマ。日本語などの CJK 文字も正しく表示します

## プライバシー

- Maplay はネットワークを使いません。
- 音楽ファイルは読むだけです。タグの書き込みやファイルの変更はしません。
- 保存するものは、すべて Mac の中の `~/Library/Application Support/Maplay/` に置きます。

  | パス | 内容 |
  |---|---|
  | `library.db` | ライブラリのキャッシュ（SQLite）。消しても再スキャンで復元されます |
  | `playlists/*.m3u8` | プレイリスト |
  | `settings.txt` | テーマ、ビットパーフェクトモード、排他アクセス、出力デバイス |
  | `artwork/` | サムネイルのキャッシュ。消しても問題ありません |

## 動作環境

- macOS 14 以降、Apple Silicon（arm64）
- Rust 1.100.1（edition 2024）。`rust-toolchain.toml` で固定していて、rustup が自動で入れます
- Xcode Command Line Tools（リンカと `codesign` のため）

## ビルドとインストール

```sh
git clone https://github.com/salmonshake/mac_musicplayer.git
cd mac_musicplayer

# 1. Maplay.app を作る（target/dist/Maplay.app）
scripts/bundle.sh

# 2. /Applications にインストールする
scripts/install.sh
```

インストールしたら Maplay を開き、サイドバーの **Add folder…** で音楽フォルダを選びます。
曲をダブルクリックすると再生します。

アプリはアドホック署名で、ハードンドランタイムを有効にしています。自分の Mac でビルドしたものを使うには
これで十分です。ほかの人に配るには、Developer ID での署名と公証が必要です。

更新するときは、Maplay を終了してから pull し、上の 2 つの手順をもう一度実行します。削除するには:

```sh
scripts/install.sh --remove
```

ライブラリ・プレイリスト・設定は、`~/Library/Application Support/Maplay/` を消すまで残ります。

### 使い方

![ライトモードのアルバム画面](docs/screenshots/album-light.png)

| キー | 動作 |
|---|---|
| Space | 再生 / 一時停止 |
| ⌘→ / ⌘← | 次の曲 / 前の曲 |
| ⌘F | 検索（Esc で内容を消去） |
| メディアキー | 再生 / 一時停止、次、前 |

曲を右クリックするとプレイリストに追加できます。ツールバーの ⚙ メニューに、ビットパーフェクトモード・
排他アクセス・出力デバイスがあります。その隣のボタンでテーマを切り替えます。

## 開発

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run --release -p maplay-app
```

| クレート | 役割 |
|---|---|
| `core`（`maplay-core`） | Core Audio の出力とデバイス（`unsafe` はここだけで、安全なラッパーの中）、デコード、再生エンジン、ライブラリのスキャンとクエリ、プレイリスト、アートワーク、設定 |
| `app`（`maplay-app`、バイナリ名 `maplay`） | egui / eframe の UI |

音声は AudioToolbox（`ExtAudioFile`）でデコードします。Ogg Vorbis だけは
[symphonia](https://github.com/pdeljanov/Symphonia) を使います。デコードスレッドがロックフリーのリングバッファ
（[rtrb](https://github.com/mgeier/rtrb)）に書き込み、Core Audio のレンダーコールバックがそれを読み出します。
このコールバックの中では、ロック・メモリ確保・I/O を一切行いません。ライブラリは、
[lofty](https://github.com/Serial-ATA/lofty-rs) で読んだタグの SQLite キャッシュです。

音源ファイルが必要なテストは、`testdata/` がなければ自動でスキップされます。生成するには（`sox`、`lame`、
macOS の `afconvert` が必要）:

```sh
brew install sox lame
scripts/gen-test-audio.sh
```

実際の出力デバイスを開くテストもありますが、音は必ずミュートです。ビットパーフェクトのテストは、
デフォルトデバイスのサンプルレートを一時的に切り替えて、元に戻します。出力デバイスがなければスキップされます。

`MAPLAY_SCREENSHOT=<file.png>` を指定すると、アプリは 1 フレームをそのファイルに描画して終了します。
`MAPLAY_THEME=light|dark`、`MAPLAY_NAV=albums|artists|genres|album`、`MAPLAY_PLAY=<行>`（ミュートで再生）、
`MAPLAY_SELECT=<行>`、`MAPLAY_WINDOW=1440x900`、`MAPLAY_VOLUME=<0-100>`（無音のライブラリでない限り既定の 0 のまま）
で撮影する状態を決めます。画面のロックを解除しておく必要があります。

設計と守るべきルールは [docs/spec.md](docs/spec.md)、UI の元にしたモックアップは
[docs/gui-mockup.webp](docs/gui-mockup.webp) にあります。

予定していないもの: CUE シート、ネットワーク共有、DSD / APE / WMA、タグ編集、EQ、クロスフェード、ReplayGain、
歌詞、スクロブル。Opus は将来追加するかもしれません。

## 謝辞

Maplay は多くのオープンソースの成果の上に成り立っています。特に
[egui](https://github.com/emilk/egui)、[objc2](https://github.com/madsmtm/objc2)、
[symphonia](https://github.com/pdeljanov/Symphonia)、[lofty](https://github.com/Serial-ATA/lofty-rs)、
[rusqlite](https://github.com/rusqlite/rusqlite) と [SQLite](https://sqlite.org/)、
[rtrb](https://github.com/mgeier/rtrb)、[notify](https://github.com/notify-rs/notify)、
[souvlaki](https://github.com/Sinono3/souvlaki)、[image](https://github.com/image-rs/image) の開発者の皆さんに感謝します。

## 不具合の報告・貢献・セキュリティ

Issue やプルリクエストを歓迎します。セキュリティの問題は、[SECURITY.md](SECURITY.md) の手順で非公開で
報告してください。変更点は [CHANGELOG.md](CHANGELOG.md) にまとめています。

## ライセンス

次のいずれかを選んで利用できます。

- Apache License, Version 2.0（[LICENSE-APACHE](LICENSE-APACHE)）
- MIT ライセンス（[LICENSE-MIT](LICENSE-MIT)）

別途明示しない限り、このプロジェクトに対して意図的に提出された貢献は、Apache-2.0 ライセンスの定義に従い、
追加の条件なしに上記のデュアルライセンスで提供されたものとみなします。
