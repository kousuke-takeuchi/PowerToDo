# MCP サーバーを raspi に置く (Ansible)

Raspberry Pi (Debian 12、arm64) に、Claude Duet 用の MCP サーバー `powertodo-mcp` を置く。Tailscale Funnel で外へ出し、認証は OAuth (パスフレーズ) で行う。サーバーの設定は [docs/internal/duet-mcp.md](../../docs/internal/duet-mcp.md)。

## 入れるもの

| role | 内容 |
|---|---|
| tailscale | Tailscale の apt のソースとパッケージ、`tailscaled`。まだログインしていなければ auth key で tailnet に入る。Funnel の 1 つの対応 (`https://<ホスト>:<funnel_port>` から `127.0.0.1:8787`) |
| powertodo_mcp | ユーザー `powertodo-mcp`、リリースの配置 (`/opt/powertodo-mcp/<版>/`、`current` で切り替え、新しい 3 つを残す)、環境ファイル `/etc/powertodo-mcp/env`、systemd のサービス `powertodo-mcp` |

| 場所 | 内容 |
|---|---|
| `/opt/powertodo-mcp/current/powertodo-mcp` | 実行ファイル (GitHub のリリース `mcp-v<版>` から取り、sha256 を確かめる) |
| `/var/lib/powertodo-mcp/{data,state}` | データフォルダと状態 (0700) |
| `/etc/powertodo-mcp/env` | 環境変数 (0600、root だけ。パスフレーズのハッシュと NAS のパスワードが入る) |
| `/etc/systemd/system/powertodo-mcp.service` | サービス (権限を絞ってある) |

## 準備 (手元の Mac で)

1. `brew install ansible`
2. `cd deploy/ansible && ansible-galaxy collection install -r requirements.yml`
3. `cp -r inventories/example inventories/production` を作り、`hosts.yml` (接続先) と `group_vars/all/main.yml` (版、`mcp_public_host` など) を直す。`inventories/production` は git に入らない。
4. `inventories/production/group_vars/all/vault.example.yml` を `vault.yml` に直して値を入れ、暗号化する。

   ```bash
   openssl rand -base64 32 > .vault_pass && chmod 600 .vault_pass   # 1 回だけ。パスワードマネージャーにも控える
   ansible-vault encrypt inventories/production/group_vars/all/vault.yml --vault-password-file .vault_pass
   ```

   `.vault_pass` (vault の鍵) と `vault.yml` は git に入らない。

| 鍵 | 内容 |
|---|---|
| `vault_tailscale_authkey` | Tailscale の auth key。ログインしていないときだけ使う |
| `vault_nas_url`、`vault_nas_user`、`vault_nas_password` | NAS の WebDAV。3 つとも入れるか、3 つとも空にする |
| `vault_mcp_passphrase_hash` | 承認ページのパスフレーズの argon2 ハッシュ (`$argon2` で始まる) |

vault の値は Jinja で展開される。`{{` や `{%` を含む値は、`!unsafe` を付けて書く (例: `vault_nas_password: !unsafe "ab{{cd"`)。

`mcp_public_host` (tailnet でのこのノードの名前) が空、またはハッシュが argon2 でないときは、Funnel を開けないよう、実行の最初で止まる。

### パスフレーズのハッシュ

最初の実行はハッシュが無いと止まるので、デプロイの前に作る。パスフレーズ (12 文字以上) は標準入力から読み、ハッシュだけが出る。履歴に残らないシェルで行う。出た `$argon2id$...` を `vault_mcp_passphrase_hash` に入れる。ハッシュを替えると、出した認可がすべて無効になる。

**a. 手元の Mac で (リポジトリから)**

```bash
cd src-tauri && read -rs PASS && printf '%s\n' "$PASS" | cargo run -q -p powertodo-mcp -- hash-passphrase; unset PASS
```

**b. raspi で (デプロイの前に、リリースの実行ファイルで)**

```bash
cd "$(mktemp -d)"
V=<version>   # 例: 0.1.0
N=powertodo-mcp-$V-aarch64-linux-gnu
B=https://github.com/<owner>/PowerToDo/releases/download/mcp-v$V   # <owner> は mcp_release_repo の前半
curl -fsSLO "$B/$N.tar.gz" && curl -fsSLO "$B/$N.tar.gz.sha256"
sha256sum -c "$N.tar.gz.sha256"
tar -xzf "$N.tar.gz"
read -rs PASS && printf '%s\n' "$PASS" | "./$N/powertodo-mcp" hash-passphrase; unset PASS
cd - >/dev/null && rm -rf "$OLDPWD"   # 作業用のフォルダを消す
```

### Tailscale 側で、playbook ではできないこと

- auth key を作る (1 回きり。タグを使うならタグ付き)。
- tailnet のポリシーファイルで、このノードに Funnel を許す (`funnel` のノード属性)。
- raspi の tailnet 名で NAS に届くことを確かめる (`vault_nas_url` のホスト)。

## 初めての構築

Tailscale にまだ入っていないノードは、auth key で入る。ログイン済みなら `tailscale up` はしない。ノードの名前が `mcp_public_host` と違えば、Funnel を開ける前に止まる。承認待ち (`NeedsMachineAuth`) のときは、管理画面でマシンを承認してから、もう一度実行する。`tailscale down` で止まっていたノードは、鍵なしの `tailscale up` で戻す。

```bash
ansible-playbook -i inventories/production site.yml --tags setup --vault-password-file .vault_pass
scripts/verify.sh inventories/production
```

`scripts/verify.sh` は読み取りだけで、サービスの稼働、トークン無しの `/mcp` が `401` になること、認可のメタデータ、Funnel の対応、最近のログを見る。2 回目の実行で `changed=0` になること。

Funnel を開けるコマンドが 60 秒で打ち切られたら、tailnet で HTTPS 証明書か `funnel` のノード属性が有効になっていない。管理画面で有効にして、もう一度実行する。

## 更新

`docs/internal/release.md` の手順で新しい `mcp-vX.Y.Z` を出し、`mcp_version` を替えてから実行する。

```bash
ansible-playbook -i inventories/production site.yml --tags deploy --vault-password-file .vault_pass
```

## 戻す

`mcp_version` を前の版に戻して、同じく `--tags deploy` で実行する。

apt のタスクには、対象側の `python3-apt` が要る (Debian 12 には入っている)。

## 触らないもの

nginx、Vaultwarden、データベース、Docker、ほかの systemd のユニット、ファイアウォール。Funnel は `funnel_port` の対応 1 つだけを扱い、同じポートにほかの対応があれば、上書きせずに止まる。
