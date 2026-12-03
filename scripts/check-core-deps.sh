#!/usr/bin/env bash
# Fails when powertodo-core (src-tauri/core) or powertodo-mcp (src-tauri/mcp) depends on Tauri, the OS keychain crates or the
# Apple ObjC crates, directly or through another crate. The Duet MCP server builds on this
# crate for Linux arm64 without GUI libraries (spec 2026-12-03).
set -euo pipefail
cd "$(dirname "$0")/../src-tauri"
forbidden='^(tauri|tauri-[a-z0-9-]+|keyring|keyring-core|apple-native-keyring-store|objc2|objc2-foundation|webkit2gtk|gtk|wry|tao) '
for pkg in powertodo-core powertodo-mcp; do
  tree=$(cargo tree -p "$pkg" -e normal --prefix none --target all)
  if bad=$(printf '%s\n' "$tree" | grep -E "$forbidden" | sort -u) && [ -n "$bad" ]; then
    echo "$pkg must not depend on:" >&2
    printf '%s\n' "$bad" >&2
    exit 1
  fi
  echo "$pkg: no Tauri, keychain or ObjC dependencies"
done
