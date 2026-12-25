#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 TJ Downes
#
# Refuse to commit secrets. Checks (1) file NAMES that usually hold secrets and (2) added lines that look like keys, tokens or passwords.
#   tools/check-secrets.sh            check what is staged (used by the pre-commit hook)
#   tools/check-secrets.sh --all      check every tracked file (used by CI)
# To allow a reviewed false positive on one line, end that line with:  # secret-ok
# This is a safety net, not a scanner: it cannot find every secret. Never put real tokens in tests; use obvious fakes.
set -eu
cd -P "$(dirname "$0")/.."

NAMES='(^|/)(\.env(\..*)?|\.netrc|\.npmrc|\.pypirc|id_(rsa|dsa|ecdsa|ed25519)(\.pub)?|session\.json|seed\.json|env|config\.json|config\.prev\.json|credentials(\..*)?|secrets?(\..*)?)$|\.(pem|key|p8|p12|pfx|jks|keystore|kdbx|gpg|asc|token|b64|bak|env)$'
LINES='(-----BEGIN [A-Z ]*PRIVATE KEY-----|AKIA[0-9A-Z]{16}|ghp_[A-Za-z0-9]{30,}|gho_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{30,}|xox[abprs]-[A-Za-z0-9-]{10,}|sk-[A-Za-z0-9]{32,}|AIza[0-9A-Za-z_-]{35}|eyJ[A-Za-z0-9_-]{20,}\.[A-Za-z0-9_-]{20,}\.[A-Za-z0-9_-]{10,}|(password|passwd|secret|api[_-]?key|access[_-]?token|auth[_-]?token|private[_-]?key|signing[_-]?key|token|p12[_-]?base64)["'"'"' ]*[:=]["'"'"' ]*[A-Za-z0-9/+_=.!@#$%^&*-]{16,}|bearer +[A-Za-z0-9._~+/=-]{20,})'
SKIP='^(Cargo\.lock|THIRD-PARTY-NOTICES\.md|docs/licence-audit\.md|vendor/|docs/screenshots/)'

bad=0
if [ "${1:-}" = "--all" ]; then
  files=$(git -c core.quotePath=false ls-files)
  added() { git grep -I -n -E -i "$LINES" -- . ':!Cargo.lock' ':!THIRD-PARTY-NOTICES.md' ':!docs/licence-audit.md' ':!vendor' | grep -v 'secret-ok' || true; }
else
  files=$(git -c core.quotePath=false diff --cached --name-only --diff-filter=ACMR)
  added() { git diff --cached -U0 --no-color | grep -E '^\+' | grep -v '^+++' | grep -I -E -i "$LINES" | grep -v 'secret-ok' || true; }
fi

hits=$(printf '%s\n' "$files" | grep -v -E "$SKIP" | grep -i -E "$NAMES" || true)
if [ -n "$hits" ]; then
  echo "check-secrets: these file names usually hold secrets and must not be committed:" >&2
  printf '%s\n' "$hits" | sed 's/^/  /' >&2
  bad=1
fi
text=$(added)
if [ -n "$text" ]; then
  echo "check-secrets: these lines look like a key, token or password (add '# secret-ok' to a reviewed false positive):" >&2
  printf '%s\n' "$text" | cut -c1-140 | sed 's/^/  /' >&2
  bad=1
fi
[ "$bad" -eq 0 ] || { echo "check-secrets: commit refused. Remove the secret (and rotate it if it was ever pushed)." >&2; exit 1; }
