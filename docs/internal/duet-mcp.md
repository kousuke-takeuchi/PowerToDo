# Duet MCP サーバー

`powertodo-mcp` (`src-tauri/mcp/`) は、PowerToDo のデータを Claude から読み書きするための MCP サーバーである。`powertodo-core` だけを使い、Tauri は使わない。データフォルダの xlsx を正本として扱い、NAS と同期する。設計は [設計仕様](../superpowers/specs/2026-12-03-duet-mcp-design.md) にある (末尾の 2026-12-03 の追記: 配備は ラズパイの Ansible + systemd + Tailscale Funnel、arm64 のバイナリは GitHub Actions で作る。これは計画 3 で行う)。

## 環境変数

| 変数 | 内容 |
|---|---|
| `POWERTODO_MCP_DATA_DIR` | 必須。データフォルダ (xlsx を置く) |
| `POWERTODO_MCP_STATE_DIR` | 必須。同期の記録など、この端末だけのものを置く |
| `POWERTODO_MCP_LISTEN` | 待ち受けるアドレス。既定は `127.0.0.1:8787` |
| `POWERTODO_MCP_AUTHOR` | コメントなどの書き手の名前。既定は `Claude` |
| `POWERTODO_NAS_URL`、`POWERTODO_NAS_USER`、`POWERTODO_NAS_PASSWORD` | NAS (WebDAV) の接続。3 つとも付けるか、3 つとも付けないか |
| `POWERTODO_NAS_PROXY` | 任意。NAS へ出るプロキシ (例: `socks5h://127.0.0.1:1055`) |
| `TZ` | 「今日」を決めるタイムゾーン |

## ループバックだけ (計画 3 まで)

認証はまだ無い。計画 3 で認証を足すまで、待ち受けは `127.0.0.1` のままにする。`POWERTODO_MCP_LISTEN` を外向きのアドレスにしない。

## 動かす

エンドポイントは `http://127.0.0.1:8787/mcp` である。Streamable HTTP で、状態を持たず (stateless)、応答は JSON。`GET` と `DELETE` は 405 を返す。

NAS なし (一時フォルダで試す):

```bash
export POWERTODO_MCP_DATA_DIR=$(mktemp -d) POWERTODO_MCP_STATE_DIR=$(mktemp -d)
cargo run --manifest-path src-tauri/Cargo.toml -p powertodo-mcp
```

NAS あり: 上に `POWERTODO_NAS_URL`、`POWERTODO_NAS_USER`、`POWERTODO_NAS_PASSWORD` (必要なら `POWERTODO_NAS_PROXY`) を足す。データフォルダが空で NAS を付けて初めて起動すると、先に NAS の中身をコピーする (MirrorRemote)。コピーに失敗したら起動を止める。

## MCP Inspector で試す

サーバーを動かしたまま、別のターミナルで実行する。

```bash
npx @modelcontextprotocol/inspector --cli http://127.0.0.1:8787/mcp --transport http --method tools/list
npx @modelcontextprotocol/inspector --cli http://127.0.0.1:8787/mcp --transport http --method tools/call --tool-name list_projects
```

## ツール

12 個ある。書き込みの 6 つはすべて destructive として印が付くので、Claude は書き込みのたびに確認を取る。削除のツールは無い。

| 名前 | 種類 | 内容 |
|---|---|---|
| `list_projects` | 読む | プロジェクトの一覧 (セクション、未完了数、お気に入り、受信箱、アーカイブ済み)。ファイルを読み込めなかったプロジェクトには `loadError` が付く (セクションと件数は空) |
| `list_tasks` | 読む | タスクの一覧。view は today、overdue、upcoming、all。project、section、label で絞れる。結果は `{ "tasks": [...], "warnings": [...] }`。読み込めなかったプロジェクトがあると、`warnings` に「プロジェクト「X」を読み込めませんでした: 理由」が入る (無ければ `warnings` は付かない)。project にそのプロジェクトを指すとエラーになる |
| `search_tasks` | 読む | 題名、メモ、ラベルから言葉で探す |
| `get_task` | 読む | 1 つのタスクを、サブタスクとコメントとともに返す (project と no で指す) |
| `add_task` | 書く | クイック追加の書き方でタスクを足す |
| `update_task` | 書く | タスクの項目を直す。渡した項目だけ変わる。空にするときは `clear` |
| `complete_task` | 書く | 完了にする。繰り返しは次の日付へ進む。`done` を false にすると戻す |
| `add_comment` | 書く | タスクにコメントを足す |
| `list_docs` | 読む | プロジェクトのドキュメントの一覧 (本文なし) |
| `read_doc` | 読む | ドキュメントを本文とともに返す |
| `create_doc` | 書く | ドキュメントを作る |
| `update_doc` | 書く | 題名か本文を直す。body を渡すと本文全体が置き換わる。title と body のどちらも無いとエラー。`read_doc` が返した `updated` を `base_updated` に渡すと、読んだあとに別の場所で直されていたとき、上書きせず競合 (`conflict`) として別のドキュメントに残す。`base_updated` を省くと、書く直前に読んだ版が基準になり、読んでから書くまでの間の変更は守られない |

## 何をどこに書くか

- データフォルダ: 書き込みは、すぐ xlsx に保存し、同期を頼む。そのほかに 5 分ごとにも同期する。
- 状態フォルダ: 同期の記録など、この端末だけのもの。
- ログ (標準エラー、英語): ツールの名前、ok か err の種類、かかった時間 (ms) と、同期の状態、件数 (例: `sync conflict: 1 file`) だけを出す。プロジェクト名、ファイル名、タスクの内容は出さない。
- 状態フォルダの `initial-mirror`: NAS の最初の取り込みが終わったかの印。取り込みが途中で失敗すると `pending` のまま残り、次の起動も空のフォルダとして取り込み直す。印は 2 行で、1 行目が状態 (`pending` か `done`)、2 行目がそのときのデータフォルダの絶対パスである。パスが今の `POWERTODO_MCP_DATA_DIR` と違う印は、無いものとして扱う (1 行だけの古い印は、今のフォルダのものとして扱う)。データフォルダには何も足さない。

## 止まる書き込み (hold)

保存していない変更があるプロジェクトのファイルが、ディスク上で別に変わっていたら、そのプロジェクトを止める。止めたプロジェクトへの書き込みは「…ほかの場所で変更されています…」で失敗する。アプリでファイルを確かめてから、サービスを再起動すると解ける。止めた記録はメモリの中だけにある。

止められた書き込みは、メモリの中では適用されたままなので、再起動までは読み取りに出ることがある。ただし保存も同期もされず、再起動で捨てられる。

## 同期が止まったとき

ログに同期が `suspect` で止まったと出たときは、ローカルのデータフォルダが消えたように見えている。サーバーは自分では直さない。NAS の内容から始め直すには、次の順に行う。ラズパイの Ansible の役割では、データフォルダは `/var/lib/powertodo-mcp/data`、状態フォルダは `/var/lib/powertodo-mcp/state` である。

1. サービスを止める。
2. データフォルダ (`/var/lib/powertodo-mcp/data`) を別の場所へ移す。
3. `/var/lib/powertodo-mcp/state/initial-mirror` を消す。
4. サービスを始める。空のデータフォルダとして、NAS の内容を取り込む。

サービスを止めるとき、サーバーは同期の実行中のものを最大 20 秒待ってから止まる。ログに `shutdown: sync idle=<true か false>` と出る。

## エラー

エラーの文は日本語である。ただし、MCP のライブラリが返す引数のエラー (例: 必須の項目が無い) は英語で、ツールのエラーとして返る。

## 検査

`scripts/check-core-deps.sh` が、`powertodo-core` と `powertodo-mcp` が Tauri、キーチェーン、ObjC の crate に依存しないことを確かめる。CI (Linux) は、この検査と `cargo build -p powertodo-mcp` を動かす。
