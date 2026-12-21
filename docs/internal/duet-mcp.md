# Duet MCP サーバー

`powertodo-mcp` (`src-tauri/mcp/`) は、PowerToDo のデータを Claude から読み書きするための MCP サーバーである。`powertodo-core` だけを使い、Tauri は使わない。データフォルダの xlsx を正本として扱い、NAS と同期する。設計は [設計仕様](../superpowers/specs/2026-12-03-duet-mcp-design.md) にある (末尾の 2026-12-03 の追記: 配備はラズパイの Ansible + systemd + Tailscale Funnel、arm64 のバイナリは GitHub Actions で作る。手順は [deploy/ansible/README.md](../../deploy/ansible/README.md))。

## 環境変数

| 変数 | 内容 |
|---|---|
| `POWERTODO_MCP_DATA_DIR` | 必須。データフォルダ (xlsx を置く) |
| `POWERTODO_MCP_STATE_DIR` | 必須。同期の記録など、この端末だけのものを置く |
| `POWERTODO_MCP_LISTEN` | 待ち受けるアドレス。既定は `127.0.0.1:8787` |
| `POWERTODO_MCP_AUTHOR` | コメントなどの書き手の名前。既定は `Claude` |
| `POWERTODO_NAS_URL`、`POWERTODO_NAS_USER`、`POWERTODO_NAS_PASSWORD` | NAS (WebDAV) の接続。3 つとも付けるか、3 つとも付けないか |
| `POWERTODO_NAS_PROXY` | 任意。NAS へ出るプロキシ (例: `socks5h://127.0.0.1:1055`) |
| `POWERTODO_MCP_PUBLIC_URL` | 任意。公開する https のアドレス (例: `https://<node>.<tailnet>.ts.net`)。パスは付けない。付けると OAuth が必須になる |
| `POWERTODO_MCP_PASSPHRASE_HASH` | `POWERTODO_MCP_PUBLIC_URL` を付けるときは必須。合言葉の Argon2id ハッシュ |
| `TZ` | 「今日」を決めるタイムゾーン |

## 認証と公開

待ち受けは `127.0.0.1` のままにする。`POWERTODO_MCP_LISTEN` を外向きのアドレスにはできない (起動を止める)。外から使うときは、Tailscale Funnel が `https://<node>.<tailnet>.ts.net` をこのポートへ中継する。

- `POWERTODO_MCP_PUBLIC_URL` を付けると、OAuth が必須になる。`/mcp` は `Authorization: Bearer <token>` が無いと 401 を返す。`POWERTODO_MCP_PASSPHRASE_HASH` が無いと起動しない。
- Tailscale Funnel は、`POWERTODO_MCP_PUBLIC_URL` を付けずに有効にしない。付けないと bearer が要らず、守りは中継が渡す `Host` だけになる。
- 付けないとき (手元の開発) は、OAuth の経路も bearer の検査も無い。
- どちらの場合も、`Host` (ポートを除く) が `localhost`、`127.0.0.1`、`::1`、公開アドレスのホスト名のどれでもない要求は 421 で断る。公開アドレスを付けていないときの Funnel 経由の要求は、ここで止まる。同じ一覧を rmcp の `allowed_hosts` にも渡している。
- 合言葉のハッシュは、履歴に残らないシェルで作る。12 文字以上。

```bash
printf '%s\n' "$PASS" | powertodo-mcp hash-passphrase
```

出た文字列 (`$argon2id$...`) を `POWERTODO_MCP_PASSPHRASE_HASH` に入れる。

### エンドポイント

| 経路 | 内容 |
|---|---|
| `GET /.well-known/oauth-protected-resource` (と `/mcp` を付けたもの) | 保護された資源の情報 |
| `GET /.well-known/oauth-authorization-server` | 認可サーバーの情報 |
| `POST /register` | クライアントの登録。リダイレクト先は Claude のものだけ。本文は 16 KiB まで |
| `GET /authorize` | 合言葉の入力ページ |
| `POST /authorize` | 合言葉を確かめ、`redirect_uri?code=…&state=…` へ 302 |
| `POST /token` | コードとトークンの交換、更新 (更新のたびに新しい組に替わる) |
| `/mcp` | bearer が要る。無いか違うと 401 と `WWW-Authenticate: Bearer resource_metadata="…"` |

ログには `oauth register ok|err`、`oauth authorize ok|denied|locked`、`oauth token ok|err=<code>`、`mcp 401` だけが出る。トークン、コード、合言葉、クライアント名は出さない。

### Claude にコネクタを足す

1. Claude の Settings、Connectors を開き、「カスタムコネクタを追加」を選ぶ。
2. URL に `https://<node>.<tailnet>.ts.net/mcp` を入れる。
3. 合言葉のページが開くので、合言葉を入れて「許可する」を押す。

### Duet で確かめる

Duet に「今日のタスクは?」と聞いて、タスクの一覧が返るか見る。次に「明日 歯医者 を足して」と頼み、確認のあとにタスクが増えるか見る。

### 使えなくする

合言葉を変えてハッシュを作り直し、`POWERTODO_MCP_PASSPHRASE_HASH` を替えて再起動する。ハッシュが変わると、登録も更新トークンもすべて捨てられる。Claude 側は、コネクタをつなぎ直す。

### 覚えておくこと

- 合言葉のページの失敗は、全体でまとめて数える。続けて 5 回間違えると 15 分止まる。URL を知っている人が間違え続ければ、止めたままにできる。これは受け入れた折り合いで、再起動で解ける。
- 状態フォルダの `oauth.json` が壊れていると、サーバーは起動しない。別の場所へ移してから起動し直す。すべてのクライアントがつなぎ直しになる。

## 動かす

エンドポイントは `http://127.0.0.1:8787/mcp` である。Streamable HTTP で、状態を持たず (stateless)、応答は JSON。`GET` と `DELETE` は 405 を返す。

NAS なし (一時フォルダで試す):

```bash
export POWERTODO_MCP_DATA_DIR=$(mktemp -d) POWERTODO_MCP_STATE_DIR=$(mktemp -d)
cargo run --manifest-path src-tauri/Cargo.toml -p powertodo-mcp
```

NAS あり: 上に `POWERTODO_NAS_URL`、`POWERTODO_NAS_USER`、`POWERTODO_NAS_PASSWORD` (必要なら `POWERTODO_NAS_PROXY`) を足す。データフォルダが空で NAS を付けて初めて起動すると、先に NAS の中身をコピーする (MirrorRemote)。コピーに失敗したら起動を止める。

## raspi に置く

Raspberry Pi に置く手順は `deploy/ansible/` にある ([README](../../deploy/ansible/README.md))。Tailscale Funnel で公開し、リリースの `mcp-v<版>` の実行ファイルを入れる。

| 項目 | 値 |
|---|---|
| サービス | `powertodo-mcp` (`systemctl status powertodo-mcp`) |
| ログ | `journalctl -u powertodo-mcp` |
| 実行ファイル | `/opt/powertodo-mcp/current/powertodo-mcp` |
| データと状態 | `/var/lib/powertodo-mcp/{data,state}` |
| 環境ファイル | `/etc/powertodo-mcp/env` (0600) |

## MCP Inspector で試す

サーバーを動かしたまま、別のターミナルで実行する。

```bash
npx @modelcontextprotocol/inspector --cli http://127.0.0.1:8787/mcp --transport http --method tools/list
npx @modelcontextprotocol/inspector --cli http://127.0.0.1:8787/mcp --transport http --method tools/call --tool-name list_projects
```

## ツール

16 個ある。書き込みの 8 つはすべて destructive として印が付くので、Claude は書き込みのたびに確認を取る。削除のツールは無い。

| 名前 | 種類 | 内容 |
|---|---|---|
| `list_projects` | 読む | プロジェクトの一覧 (セクション、未完了数、お気に入り、受信箱、アーカイブ済み)。ファイルを読み込めなかったプロジェクトには `loadError` が付く (セクションと件数は空) |
| `list_tasks` | 読む | タスクの一覧。view は today、overdue、upcoming、all。project、section、label で絞れる。結果は `{ "tasks": [...], "warnings": [...] }`。読み込めなかったプロジェクトがあると、`warnings` に「プロジェクト「X」を読み込めませんでした: 理由」が入る (無ければ `warnings` は付かない)。project にそのプロジェクトを指すとエラーになる |
| `search_tasks` | 読む | 題名、メモ、ラベルから言葉で探す |
| `get_task` | 読む | 1 つのタスクを、サブタスクとコメントとともに返す (project と no で指す) |
| `add_task` | 書く | クイック追加の書き方でタスクを足す |
| `update_task` | 書く | タスクの項目を直す。渡した項目だけ変わる。空にするときは `clear`。重さ `weight` (1〜5) と見積もり `estimate_minutes` (分、1〜1440) も直せる |
| `complete_task` | 書く | 完了にする。繰り返しは次の日付へ進む。`done` を false にすると戻す |
| `add_comment` | 書く | タスクにコメントを足す |
| `list_docs` | 読む | プロジェクトのドキュメントの一覧 (本文なし) |
| `read_doc` | 読む | ドキュメントを本文とともに返す |
| `create_doc` | 書く | ドキュメントを作る |
| `update_doc` | 書く | 題名か本文を直す。body を渡すと本文全体が置き換わる。title と body のどちらも無いとエラー。`read_doc` が返した `updated` を `base_updated` に渡すと、読んだあとに別の場所で直されていたとき、上書きせず競合 (`conflict`) として別のドキュメントに残す。`base_updated` を省くと、書く直前に読んだ版が基準になり、読んでから書くまでの間の変更は守られない |
| `get_daily_report` | 読む | その日の日報。`report` は手で書いた欄 (すべての端末の分を合わせた値)、`auto` は自動の部分 (その日に完了したタスク、カルマの点、次の日が期限のタスク)、`health` はその日のヘルスケア。カレンダーの予定は返さない (サーバーは Google のトークンを持たない) |
| `list_daily_reports` | 読む | `from` から `to` までの書いた日を、新しい日から返す。日付、評価、タグ、各一覧の件数、わかったことの最初の行。`tag` で絞れる。`from` が `to` より後だとエラー。`to` は先の日でもよい |
| `update_daily_report` | 書く | 渡した欄だけを書き換える。一覧の欄は丸ごと置き換わる。空にするときは `clear` (同じ欄を書き換えと `clear` の両方に入れるとエラー)。明日へのメモは `tomorrow_note` と `tomorrowNote` のどちらの名前でも受け取る。知らない名前の欄はエラー。先の日はエラー |
| `add_daily_report_items` | 書く | `notes`、`consult`、`concerns` のどれかの最後に項目を足す。ほかの端末で書いた項目は残る。空の項目は無視し、すべて空ならエラー |

## 何をどこに書くか

- データフォルダ: 書き込みは、すぐ xlsx に保存し、同期を頼む。そのほかに 5 分ごとにも同期する。
- 日報: サーバーは端末 ID `mcp` として `_journal/mcp.jsonl` だけに書く (完了の記録 `_activity/mcp.jsonl` と同じ ID)。ログに日報の文は出さない。
- 状態フォルダ: 同期の記録など、この端末だけのもの。
- ログ (標準エラー、英語): ツールの名前、ok か err の種類、かかった時間 (ms) と、同期の状態、件数 (例: `sync conflict: 1 file`) だけを出す。プロジェクト名、ファイル名、タスクの内容は出さない。
- 状態フォルダの `initial-mirror`: NAS の最初の取り込みが終わったかの印。取り込みが途中で失敗すると `pending` のまま残り、次の起動も空のフォルダとして取り込み直す。印は 2 行で、1 行目が状態 (`pending` か `done`)、2 行目がそのときのデータフォルダの絶対パスである。パスが今の `POWERTODO_MCP_DATA_DIR` と違う印は、無いものとして扱う (1 行だけの古い印は、今のフォルダのものとして扱う)。データフォルダには何も足さない。

## 止まる書き込み (hold)

保存していない変更があるプロジェクトのファイルが、ディスク上で別に変わっていたら、そのプロジェクトを止める。止めたプロジェクトへの書き込みは「…ほかの場所で変更されています…」で失敗する。アプリでファイルを確かめてから、サービスを再起動すると解ける。止めた記録はメモリの中だけにある。

止められた書き込みは、メモリの中では適用されたままなので、再起動までは読み取りに出ることがある。ただし保存も同期もされず、再起動で捨てられる。

## 同期が止まったとき

ログに同期が `suspect` で止まったと出たときは、ローカルのデータフォルダが消えたように見えている。サーバーは自分では直さない。NAS の内容から始め直すには、次の順に行う。ラズパイの Ansible のロールでは、データフォルダは `/var/lib/powertodo-mcp/data`、状態フォルダは `/var/lib/powertodo-mcp/state` である。

1. サービスを止める。
2. データフォルダ (`/var/lib/powertodo-mcp/data`) を別の場所へ移す。
3. `/var/lib/powertodo-mcp/state/initial-mirror` を消す。
4. サービスを始める。空のデータフォルダとして、NAS の内容を取り込む。

サービスを止めるとき、サーバーは同期の実行中のものを最大 20 秒待ってから止まる。ログに `shutdown: sync idle=<true か false>` と出る。

## エラー

エラーの文は日本語である。ただし、MCP のライブラリが返す引数のエラー (例: 必須の項目が無い) は英語で、ツールのエラーとして返る。

## 検査

`scripts/check-core-deps.sh` が、`powertodo-core` と `powertodo-mcp` が Tauri、キーチェーン、ObjC の crate に依存しないことを確かめる。CI (Linux) は、この検査と `cargo build -p powertodo-mcp` を動かす。
