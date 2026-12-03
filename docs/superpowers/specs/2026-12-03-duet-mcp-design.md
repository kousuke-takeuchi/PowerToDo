# Claude Duet から PowerToDo を使う (2026-12-03 設計、2026-12-03 承認)

Claude Duet (Anthropic の、先に知らせてくる代理の AI。2026-10-21 に研究プレビュー) が、PowerToDo のタスクとドキュメントを読み書きできるようにする。Duet は Claude のアカウントにつないだコネクタを使うので、PowerToDo の **リモート MCP サーバー** を作り、Claude の「カスタムコネクタ」として足す。

## 決まっていること (所有者の要望と 2026-12-03 の合意)

- Duet でやりたいこと: タスクを読んで知らせる、タスクを足す、直す、ドキュメントも扱う。
- つなぎ方は自前の MCP サーバー。置き場所は、InfoDesk 用にも動かしている自宅の raspi。
- インターネットからの入口は Tailscale Funnel。
- 所有者の Claude では、カスタムコネクタを足せて、Duet にも出る (2026-12-03 に所有者が確かめた)。
- サーバーは「もう 1 台の端末」として、今のアプリと同じ同期で NAS のデータフォルダを読み書きする。NAS のフォルダを直接書かない。

## 調べたこと (2026-12-03)

- Duet は Anthropic のクラウドで動き、Claude につないだコネクタを使う。数時間ごとにつないだ先を見に来る。送る、払う、消すなどの前に確認を求める ([Introducing Claude Duet](https://claude.com/blog/claude-duet)、[安全とプライバシー](https://claude.com/resources/articles/claude-duet-safety-privacy-and-security))。
- カスタムコネクタは Free から Enterprise までの全プランで使える。Streamable HTTP を推奨し、SSE は古い形。URL は HTTPS でポート 443 だけ。Anthropic のクラウド (`160.79.104.0/21`) から届くことが要る ([Getting started with custom connectors](https://support.claude.com/en/articles/11175166-getting-started-with-custom-connectors-using-remote-mcp))。
- 認証は、なし、OAuth (動的なクライアント登録 RFC 7591、CIMD)、固定のヘッダー (一部の組織だけのベータ) がある。OAuth の要点は次のとおり ([Authentication](https://claude.com/docs/connectors/building/authentication.md)、[MCP の認可](https://modelcontextprotocol.io/specification/2025-06-18/basic/authorization))。
  - 戻り先は `https://claude.ai/api/mcp/auth_callback`。
  - PKCE は S256。
  - 保護リソースのメタデータ (RFC 9728) は必須で、認証なしの要求に `401` と `WWW-Authenticate: Bearer resource_metadata="..."` を返す。
  - `resource` (RFC 8707) を確かめる。
  - 更新トークンは使うたびに替える。
- ツールには `title` と、`readOnlyHint: true` (読むだけ) か `destructiveHint: true` (変える) を付ける。Claude はこの印で、使う前に確かめるかを決める。読む操作と書く操作は別のツールにする ([Review criteria](https://claude.com/docs/connectors/building/review-criteria.md))。

## 全体

```mermaid
flowchart LR
  duet["Claude Duet / Claude (クラウド)"] -->|"HTTPS 443、OAuth"| funnel["Tailscale Funnel"]
  subgraph pod["raspi の k3s の Pod"]
    ts["tailscale のコンテナ"]
    mcp["powertodo-mcp"]
    pvc[("控え (PVC)")]
  end
  funnel --> ts
  ts -->|"localhost"| mcp
  mcp --- pvc
  mcp -->|"WebDAV (SOCKS5 で tailnet へ)"| nas["NAS のデータフォルダ"]
  app["Mac / iPhone の PowerToDo"] -->|"今の同期"| nas
```

- `powertodo-mcp` は、今のアプリの `domain` (タスク、繰り返し、クイック追加) と `store` (xlsx、コメント、ドキュメントの読み書き) と `sync` (WebDAV の同期、タスク単位の合わせ) を使う。xlsx の形、知らない列を残すこと、`archive/` へ移すこと、競合の合わせ方は、アプリと同じになる。
- 手元の控え (データフォルダの写し、同期の記録、OAuth の記録) は PVC に置く。

## 1. サーバー (`powertodo-mcp`)

- Rust のバイナリ。Linux arm64 で、Tauri と画面の依存なしに作れること。
  - 今の `src-tauri` は Tauri のアプリの crate で、`domain` と `store` は Tauri を使っていない。`sync` は `engine.rs` の 1 か所だけ使う。
  - 作り方は計画で決める。案は、`domain`、`store`、`sync` を新しい crate (`powertodo-core`) に分け、アプリとサーバーの両方が使う形。アプリの振る舞いは変えない。
- MCP は Streamable HTTP で、`/mcp` の 1 つの口。
- 同期: 起動したとき、書くツールで変えた直後、5 分ごとに NAS と同期する。読むツールは手元の控えを返す (最大 5 分前の内容。下の「確かめてほしい点」)。
- 同期の相手は NAS (WebDAV) だけ。Google Drive は範囲外。
- 書いた内容は、アプリの保存と同じ関数で xlsx に書き、すぐ同期を頼む。保存の予約 (アプリの 1 秒の待ち) は使わない。
- リマインダー、通知、Google カレンダーの取り込みは動かさない (Duet は自分でカレンダーを読める)。

## 2. ツール

| ツール | 種類 | 入力 | 返すもの |
|---|---|---|---|
| `list_projects` | 読む | なし | プロジェクトの名前、セクション、未完了の件数、お気に入り、アーカイブ済み |
| `list_tasks` | 読む | 絞り込み: `view` (`today`、`overdue`、`upcoming` (7 日)、`all`)、`project`、`section`、`label`、`include_done`、`limit` | タスク: プロジェクト、No、名前、セクション、期限 (時刻)、開始日、優先度、ラベル、繰り返し、進捗、親の No |
| `search_tasks` | 読む | `query` | 名前とメモで探した結果 (アプリの検索と同じ) |
| `get_task` | 読む | `project`、`no` | タスクのすべての項目、サブタスク、コメント |
| `add_task` | 書く | `text` (クイック追加と同じ書き方: 「明日 15時 #仕事 p1 @電話」)、任意で `project`、`section`、`parent_no`、`note` | 足したタスク |
| `update_task` | 書く | `project`、`no`、変える項目 (名前、期限、期限の時刻、開始日、優先度、ラベル、メモ、繰り返し) | 直したタスク |
| `complete_task` | 書く | `project`、`no`、`done` (false で戻す) | 結果 (繰り返しなら次の期限) |
| `add_comment` | 書く | `project`、`no`、`text` | 足したコメント |
| `list_docs` | 読む | `project`、任意で `section` | ドキュメントの題名、セクション、更新日時 |
| `read_doc` | 読む | `project`、`id` | 題名と本文 (Markdown) |
| `create_doc` | 書く | `project`、`title`、`body`、任意で `section` | 作ったドキュメント |
| `update_doc` | 書く | `project`、`id`、`title` と `body` の一方か両方 | 直したドキュメント (競合したときは、競合の写しを作ったことも) |

- 読むツールには `readOnlyHint: true`、書くツールには `destructiveHint: true` を付ける。
- 削除、プロジェクトとセクションの作成、変更、移動、並べ替えは付けない (範囲外)。
- 書いた人の名前: コメントとドキュメントの `author` は「Claude」。
- エラーは日本語で返す。例: 「プロジェクト「仕事」が見つかりません」「同期できていません: NAS につながりません」。
- 返す日付は `YYYY-MM-DD`、時刻は `HH:MM` (端末の時刻ではなく、設定の時間帯。既定は Asia/Tokyo)。

## 3. 認証 (1 人用の OAuth)

- サーバーが、MCP の口と OAuth の認可サーバーを兼ねる。1 人用。
  - `/.well-known/oauth-protected-resource`: `resource` は公開の URL (`https://<名前>.<tailnet>.ts.net/mcp`)。認可サーバーは自分。
  - `/.well-known/oauth-authorization-server`: エンドポイントと、`code_challenge_methods_supported: ["S256"]`。
  - `/register`: 動的なクライアント登録。戻り先が `https://claude.ai/api/mcp/auth_callback` のときだけ受ける。
  - `/authorize`: 合言葉を入れる画面 (日本語)。合言葉はデプロイのときに Secret に入れ、ハッシュだけを持つ。間違いが続くと、しばらく受けない。
  - `/token`: 認可コード (PKCE S256、1 回だけ、5 分) と更新トークン。アクセストークンは 1 時間、更新トークンは 30 日で、使うたびに替える。
- `/mcp` は、トークンが無いか無効なら `401` と `WWW-Authenticate: Bearer resource_metadata="<メタデータの URL>"` を返す。トークンの `resource` が自分であることを確かめる。
- トークンとクライアントは、ハッシュにして PVC に置く。合言葉を変えると、すべてのトークンが無効になる。
- 認可サーバーを自分で書くか、Rust の OAuth の部品を使うかは、計画で決める (オープンソースを優先する。2 週間たった版だけ)。

## 4. 公開 (Tailscale Funnel)

- Pod に tailscale の公式のコンテナを横に置く (userspace の動き方)。
  - Funnel で、443 を `powertodo-mcp` の localhost のポートへ通す。公開するのはこの口だけ。
  - SOCKS5 のプロキシを localhost に開き、`powertodo-mcp` は今の WebDAV の部品の `socks5h://127.0.0.1:<ポート>` の形で NAS につなぐ。
- tailnet の端末の名前は `powertodo-mcp`。tailnet の ACL で Funnel を許し、NAS の WebDAV のポートにだけ届くようにする。
- Tailscale の認証キーと状態は Secret と PVC に置く。
- 今の `tailnet` のサイドカー (Go、tsnet) を使わないのは、Funnel の口を持たないため。公式のコンテナなら設定だけで済む。

## 5. 置き方 (raspi の k3s)

- InfoDesk の `deploy/k8s` と同じ形: arm64 のイメージを作って送るスクリプト、名前空間 `powertodo`、PVC、Secret、Deployment (1 つ、raspi のノードに固定)。
- Secret の中身は次のとおり。値は対話で 1 つずつ入れ、シェルの履歴や git に残さない。
  - NAS の WebDAV の URL、ユーザー、パスワード
  - Tailscale の認証キー
  - OAuth の合言葉
  - 時間帯
- 手順は `docs/internal/duet-mcp.md` (新しい内部資料) に書く: デプロイ、Claude にカスタムコネクタを足す、Duet で確かめる、トークンを取り消す。

## 6. 安全

- 公開するのは `/mcp` と OAuth の口だけ。データフォルダのファイルを、そのまま渡す口は作らない。
- ログにタスクの名前、メモ、ドキュメントの本文、トークン、合言葉を書かない。書くのは、ツールの名前、結果、かかった時間だけ。
- 削除のツールが無いので、Duet が消せるものは無い。完了と戻すは書くツールで、Duet が確かめてから使う。
- 取り消し: Claude のコネクタを外す、合言葉を変える、Funnel を止める、のどれでも止まる。
- 秘密 (合言葉、トークン、NAS のパスワード、Tailscale のキー) は Secret と PVC だけに置き、リポジトリに入れない。

## データ

- データフォルダに新しいファイルは作らない。サーバーは今のアプリと同じ xlsx、`_comments/`、`_docs/` を同期で読み書きする。
- サーバー自身の状態 (控え、同期の記録、OAuth の記録) は PVC に置く。端末ごとのものなので、データフォルダには入れない。
- 古い版の端末: サーバーは今の版のふつうの端末なので、古い版との混ざり方は今の同期と同じ。

## 分け方 (計画を分ける)

| | 中身 | 確かめ方 |
|---|---|---|
| 1 | 共通の crate (`domain`、`store`、`sync` を Tauri から離す)。アプリは変わらない | 今のテストがすべて通る。デスクトップと iOS のビルドが通る |
| 2 | `powertodo-mcp`: 同期、読むツール、書くツール、ドキュメントのツール (認証なしで localhost だけ) | Rust のテスト (仮のデータフォルダと仮の WebDAV)。MCP Inspector で手で確かめる |
| 3 | OAuth と公開: 認可サーバー、Tailscale のコンテナ、k3s の設定、内部資料 | OAuth の流れのテスト。Claude にカスタムコネクタを足し、Claude と Duet で確かめる |

1 から順に、計画と実装を回す。

## テスト

- ツール: 仮のデータフォルダで、絞り込み (今日、期限切れ、近日、プロジェクト、ラベル)、クイック追加の解釈、直す、完了と戻す (繰り返し)、コメント、ドキュメントの作成と直し (競合の写し)。
- 同期: 書いたあとに同期が頼まれること。NAS につながらないとき、書いた内容が控えに残り、次の同期で送られること。Mac と同じタスクを直したときに、今の合わせ方どおりになること。
- OAuth: メタデータ、401 と `WWW-Authenticate`、登録 (戻り先の制限)、PKCE、コードの使い回しを断る、更新トークンの付け替え、`resource` の確かめ、合言葉の間違いが続いたとき。
- 実機: Claude (claude.ai) にカスタムコネクタを足し、ツールが動くこと。Duet で「今日のタスク」「タスクを足して」が動くこと。

## 範囲外

- 削除、プロジェクトとセクションの作成、変更、移動、並べ替え、添付ファイル。
- Google Drive を同期先にしているデータ。
- 複数の利用者。
- Duet 以外の外部サービスとの連携。
- 通知を PowerToDo から Duet へ送ること。Duet が数時間ごとに見に来るのに任せる。

## 確かめてほしい点 (仕様を書くときに決めたもの)

- 読むツールは手元の控えを返し、最大 5 分前の内容になる (毎回 NAS と同期するより速く、NAS が止まっていても読める)。
- ログインは合言葉 1 つ (1 人用)。Tailscale の ID などは使わない。
- コメントとドキュメントの書いた人は「Claude」。
- 削除は付けない。完了と戻すは付ける。
- Google Drive の同期先は対象外 (今のデータは NAS)。

## 引き継ぎ (次の担当へ)

- まず所有者にこの仕様を確かめてもらう (特に「確かめてほしい点」)。承認されたら、分け方の 1 から順に計画を書く (`docs/superpowers/plans/2026-12-03-duet-mcp-1-core-crate.md` など、superpowers:writing-plans)。
- 計画の前に確かめること:
  - `sync/engine.rs` の Tauri への依存の場所と、`SyncHost` をサーバーで持つ形。
  - Rust の MCP の部品 (公式の `rmcp` など) と OAuth の部品の版と公開日 (2 週間たった版だけ)。
  - tailscale の公式コンテナでの Funnel と SOCKS5 の設定。
  - raspi のノード名と、InfoDesk の `deploy/k8s` の形。
- 進め方は今までと同じ: 実装は sonnet のサブエージェント、レビューと修正は opus。コミットに AI の関与を示す行を付けない。push とマージは所有者に聞いてから。

## 追記 (2026-12-03): 置き方を Ansible と systemd にする

所有者の指示で、4 と 5 の置き方を次のとおり変える。ほかの節はそのまま。

- raspi には k3s の Pod ではなく、**Ansible** で直接入れる。形は tcvision の `deploy/ansible` と同じ (role、inventory、vault の秘密)。
- Ansible が raspi に Tailscale を入れ、Funnel で 443 を `powertodo-mcp` の localhost のポートへ通す。NAS には raspi の Tailscale で直接つなぐ (SOCKS5 のプロキシは使わない)。
- `powertodo-mcp` は systemd のサービスにする。データの控えと同期の記録は raspi のディスクに置く。
- raspi 用 (Linux arm64) のバイナリは **GitHub Actions** で作り、Ansible がそれを取ってきて置く。
- 秘密 (NAS のパスワード、OAuth の合言葉) は Ansible の vault に置き、リポジトリには暗号化したものだけを入れるか、手元だけに置く (計画 3 で決める)。
