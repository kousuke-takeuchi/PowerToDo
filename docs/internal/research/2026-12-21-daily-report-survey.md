# 日報と作業記録の調査 (2026-12-21)

その日の作業記録と日報を残し、後から見直す機能を作る前の調べ。日報のテンプレートと、日報、作業記録、一日の計画のアプリを見た。**[未確認]** は、製品の公式ページで確かめられなかったもの。

## 1. 日報のテンプレート

| テンプレート | 項目 | よく使う人 | 出典 |
|---|---|---|---|
| 業務日報 (標準) | 目標、業務内容、成果と達成率、課題、改善案 | 上司に報告する会社員 | [MoneyForward](https://biz.moneyforward.com/work-efficiency/basic/3078/) |
| 日報 (Asana) | 業務内容 (事実、時間、数)、所感、解決策と次の行動、共有したいアイデア | チーム | [Asana](https://asana.com/ja/resources/daily-report) |
| 明日の予定と引き継ぎ付き | 上に、明日のタスクと引き継ぎを足す | 在宅勤務、交代勤務 | [MoneyForward](https://biz.moneyforward.com/work-efficiency/basic/17396/) |
| 訪問日報、作業日報 | 訪問ごとの行 (時間、訪問先、目的、資料) と、下にコメント | 営業、現場 | [kintone ガイドブック](https://kintone.cybozu.co.jp/material/pdf/kintone_guidebook_vol01.pdf) |
| KPT | Keep (続ける)、Problem (困った)、Try (次に試す)。Try が溜まって読み返されない、という弱点がよく言われる | 開発チーム、週報 | [カオナビ](https://www.kaonavi.jp/dictionary/kptho)、[Zenn](https://zenn.dev/watty/articles/34b7720c2b5637) |
| YWT | やったこと (事実だけ)、わかったこと、次にやること。日本能率協会の発案とされる **[未確認]** | 個人 | [Indeed](https://jp.indeed.com/lead/what-is-a-ywt-reflection-framework) |
| デイリースタンドアップの 3 つの問い | 昨日、今日、困っていること。2020 年のスクラムガイドからは外れたが、今も広く使われる | アジャイルのチーム、Slack のボット | [scrum.org](https://www.scrum.org/resources/blog/scrum-guide-2020-update-what-has-been-removed) |
| 一日の締め (shutdown) | やったことを見る、やらなかったことを書く、良かったことを選ぶ、短い振り返り、明日の計画 | 個人 | [Sunsama](https://help.sunsama.com/docs/daily-shutdown)、[Akiflow](https://akiflow.featurebase.app/en/help/articles/0805246-rituals) |
| インタースティシャル日誌 | タスクを切り替えるたびに、時刻つきの 1 行 (「10:04 …」) を書く | 個人 | [Ness Labs](https://nesslabs.com/interstitial-journaling) |

どのテンプレートも、次の 4 つの塊に分けられる。

```mermaid
flowchart LR
  F["事実<br/>やったこと、時間、数"] --> E["評価<br/>課題、わかったこと"]
  E --> N["次<br/>明日の予定、試すこと"]
  M["自由なメモ"]
```

## 2. アプリ

| アプリ | 一日の記録の作り方 | 項目 | 過去の見方 | 共有 | 借りたい点 |
|---|---|---|---|---|---|
| [gamba!](https://www.getgamba.com/) | 手で書く (テンプレート) | 変えられる項目、KPI の数 | 検索 | チームのタイムライン、コメント | 文と並べて、その日の数を目標とグラフにする |
| NipoPlus ([App Store](https://apps.apple.com/us/app/nipoplus/id1625797169)) **[未確認]** | 手で書く (フォーム) | 自由な項目、写真、署名 | 一覧、PDF と CSV | 承認 | テンプレートを複数持ち、書き出せる |
| 日報くん **[未確認]** | プロジェクトごとの時間を手で書く | プロジェクト、時間、文 | 集計 | チーム | 日々の記録から、プロジェクトごとの時間を足し上げる |
| [kintone の日報](https://kintone.cybozu.co.jp/material/pdf/kintone_guidebook_vol01.pdf) | 手で書く (行の表つきフォーム) | 自由 | レコードの一覧 | コメント | 1 件の日報の中に、行数の変わる表 |
| [Notion の日報](https://www.notion.com/ja/templates/dailyrecord) | 1 日 1 ページを手で作る | **[未確認]** | データベースの表示 | ページの共有 | 1 日を 1 行にする |
| [Geekbot](https://geekbot.com/) | 決まった時刻に、ボットが Slack で質問する | 質問の答え | 定期のまとめ (参加、困りごと) | チャンネルに投稿 | 時刻を決めて問いかける |
| [Sunsama](https://help.sunsama.com/docs/daily-shutdown) | 自動。「今日の振り返り」に、合計時間、手を付けたタスク、届かなかったタスクが出る。良かったことの下書きは AI | 良かったこと (並べ替え、星)、「今日は…」で始まる振り返り、自分で決める問い | 日付ごとの「良かったこと」 | Slack、メール、リンク | いちばん近い。自動の下書きを人が直して出す。締めの時刻に知らせる |
| [Akiflow](https://akiflow.featurebase.app/en/help/articles/0805246-rituals) | 締めで、完了したタスクを見て、一日を点で付ける。明日の計画もできる | 一日の点 | 統計 **[未確認]** | なし | 一日の点。締め忘れた日は、翌朝の計画の最初に「昨日のまとめ」として出る |
| [Todoist](https://www.todoist.com/help/articles/view-completed-tasks-in-todoist-J19h2s) | 完了から自動。日報という物は無い | 完了したタスクだけ | 今日と近日に完了が出る。期間を選ぶ記録 (無料は 7 日) | なし | 過去の日付の画面に、その日に完了したタスクを出す |
| [Things](https://culturedcode.com/things/support/articles/4001304/) | 自動。完了と取り消しを「ログブック」に残す | タスク、完了日 | ログブック、検索 | なし | 手間なしで、ずっと残り、探せる記録 |
| [Toggl Track](https://toggl.com/track/features/) | タイマー。自動のときは、カレンダーとアプリから下書きを作って確かめさせる | プロジェクト、タスク、請求 | 絞り込める集計 | 定期の集計 | 下書きを出し、人が認める |
| [Clockify](https://clockify.me/features/) | タイマー、週の表、カレンダー | 作業、時間 | 集計、明細、週 | PDF、CSV、Excel | 日の上に、週の表示を置く |
| [Timing](https://timingapp.com/) | Mac で全自動 | アプリ、文書、プロジェクト | 日、週、時間の流れ | PDF、XLSX | 一日の AI のまとめ。iPhone のスクリーンタイムも取り込む |
| [RescueTime](https://www.rescuetime.com/features) | 全自動 | 分類、生産性 | 日の集計、週のメール | なし | 「今日の一言」: 自動の記録に、短い手書きのメモを添える |
| [Obsidian](https://obsidian.md/help/plugins/daily-notes) | 開くと、テンプレートから 1 日 1 ノートを作る | 自由な Markdown | 日付の名前のファイル | ファイル | 日付の差し込みがある、自分のテンプレート |
| [Logseq](https://blog.logseq.com/how-to-set-up-an-automated-daily-template-in-logseq) | 1 日 1 ページ。テンプレートを自動で当てる | アウトライン | 日誌の流れ | ファイル | 今日のページに、テンプレートを自動で当てる |
| [Reflect](https://reflect.app/) | 今日のノートから始める | 自由な文、逆リンク | 検索 | 未確認 | 今日のノートを最初の画面にする |
| Day One **[未確認]** | 手で書く。テンプレートと問いかけ、「この日」 | | | | 過去の同じ日を見せる |

Amie と Motion には、一日の記録にあたる機能が見つからなかった。

## 3. PowerToDo に合う形

PowerToDo には、完了したタスク、カレンダーの予定、コメント、ヘルスケアの値が既にある。そこで次の 3 つが合う。

- **事実は自動、振り返りは手で。** Sunsama、Akiflow、RescueTime は、「何があったか」を自動で作り、人には短いメモか点だけを求める。業務内容を手で打つ日報は、PowerToDo が既に持つものの書き直しになる。
- **明日の予定は、予定から作る。** 明日が期限のタスクを並べ、締めのときに直せるようにする (Akiflow)。
- **過去は日付で引く。** 1 日 1 件 (Obsidian、Logseq、Notion)。カレンダーか一覧で開き、検索と週のまとめを足す (Clockify、RescueTime)。

### 作り方の案

| 案 | 中身 | 良い点 | 悪い点 |
|---|---|---|---|
| A | **その日のページは計算し、メモだけ保存する。** 完了、予定、ヘルスケアは日付ごとにその場で集める。保存するのは振り返りの文と点だけ (1 日 1 行) | データが少ない。ずれない。カレンダーのタブに合う | 後でタスクを直すと、過去のページも変わる。固まった報告ではない |
| B | **締めで固める。** 「一日を締める」で、完了の一覧、明日の予定、メモをそのまま記録に残す | 本当の日報になる。文や Markdown で書き出せる。過去が変わらない | 同じデータを二重に持つ。締めなかった日の扱いが要る (Akiflow は翌朝に回す) |
| C | **テンプレートを選べる (A か B の上に)。** 標準 (実績、課題、明日、所感)、KPT、YWT、自由 | 日本の形を安く広く覆える。YWT の Y と明日は自動で埋まる | 画面と列が増える。途中でテンプレートを変えると、過去の見方と検索が難しくなる |
| D | **時刻つきの 1 行メモ。** 日中に 1 行ずつ書き、完了と時刻順に混ぜて見せる | タスクにない仕事と流れが残る。時間ごとの作業記録になる | 書く習慣が要る。タスクのコメントと重なる |
| E | **週のまとめ。** 件数、点、ヘルスケア、日々のメモを週で並べる | 読み返す価値が出る (KPT の Try が読まれない問題への答え) | A か B の記録が溜まってから。2 段目向き |

調べた人の勧めは、A から始め、形は YWT に寄せること。やったこと (自動)、わかったこと と 所感 (手書き)、次にやること (自動)、一日の点。共有できる報告が要るなら、次に B の締めと書き出し、その後に E。
