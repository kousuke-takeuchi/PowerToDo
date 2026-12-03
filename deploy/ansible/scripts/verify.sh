#!/usr/bin/env bash
# Read-only checks of the MCP server on the raspi: scripts/verify.sh inventories/<name>
set -euo pipefail
inv="${1:?usage: scripts/verify.sh <inventory>}"
cd "$(dirname "$0")/.."

vault=()
[ ! -f .vault_pass ] || vault=(--vault-password-file .vault_pass)

vars=$(ansible-inventory -i "$inv" ${vault[@]+"${vault[@]}"} --list | python3 -c '
import json, sys
d = json.load(sys.stdin)
h = d["powertodo_mcp"]["hosts"][0]
v = d["_meta"]["hostvars"][h]
print(v["mcp_public_host"])
print(v.get("mcp_listen", "127.0.0.1:8787"))
print(v.get("funnel_port", 443))')
public_host=$(sed -n 1p <<<"$vars")
listen=$(sed -n 2p <<<"$vars")
funnel_port=$(sed -n 3p <<<"$vars")
public_url="https://${public_host}"
[ "$funnel_port" = 443 ] || public_url="${public_url}:${funnel_port}"

run() { ansible powertodo_mcp -i "$inv" ${vault[@]+"${vault[@]}"} -b -m command -a "$1"; }
fail=0
check() { # <title> <expected text> <command>
  echo "== $1"
  out=$(run "$3") || { echo "$out"; fail=1; return; }
  echo "$out"
  grep -Fq -- "$2" <<<"$out" || { echo "MISSING: $2"; fail=1; }
}

check "service is active" "active" "systemctl is-active powertodo-mcp"
check "/mcp without a token is refused" "401" \
  "curl -s -o /dev/null -w %{http_code} -H 'Host: 127.0.0.1' http://${listen}/mcp -X POST"
check "protected resource metadata" "${public_url}" \
  "curl -s http://${listen}/.well-known/oauth-protected-resource -H 'Host: ${public_host}'"
check "funnel mapping" "${public_host}" "tailscale funnel status"
echo "== recent log"
run "journalctl -u powertodo-mcp -n 20 --no-pager" || fail=1
exit "$fail"
