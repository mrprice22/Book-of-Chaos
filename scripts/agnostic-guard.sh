#!/usr/bin/env bash
# Fail if the core names an integration.
#
#   ./scripts/agnostic-guard.sh [root] [names-file]
#
# Scans every file under server/, client/ and scripts/ that git would track (committed,
# staged, or new and not ignored), so dependencies and build output (node_modules/,
# target/, dist/) are out of scope by the same .gitignore that keeps them out of commits.
# A name matches in any letter case and as any part of a word, in a file's contents or
# its path: `Foo_core`, `FOO` and `client/src/kinds/foo/` all count.
#
# The names come from docs/contracts/integration/known-integrations.txt. An empty list
# is a failure, not a pass: a guard with nothing to look for would be green forever.
#
# Exit 0 clean, 1 a name was found or the list is unusable.
set -uo pipefail

ROOT="${1:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)}"
NAMES="${2:-$ROOT/docs/contracts/integration/known-integrations.txt}"

if [ ! -f "$NAMES" ]; then
  echo "agnostic-guard: $NAMES is missing"
  exit 1
fi

patterns="$(mktemp)"
files="$(mktemp)"
trap 'rm -f "$patterns" "$files"' EXIT

sed -e 's/#.*//' -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//' "$NAMES" | grep -v '^$' >"$patterns"
if [ ! -s "$patterns" ]; then
  echo "agnostic-guard: $NAMES lists no names, so there is nothing to guard against"
  exit 1
fi

# -z throughout: a path with a space or newline must not split into two half-paths.
if ! git -C "$ROOT" ls-files -z --cached --others --exclude-standard -- server client scripts >"$files"; then
  echo "agnostic-guard: git ls-files failed in $ROOT"
  exit 1
fi

found=0

# Paths first. A directory named for an integration is the parked `kinds/<kind>/`
# registry arriving by the back door, even if every file in it is neutral.
path_hits="$(tr '\0' '\n' <"$files" | grep -F -i -f "$patterns" || true)"
if [ -n "$path_hits" ]; then
  echo "agnostic-guard: integration name in a path:"
  printf '%s\n' "$path_hits" | sed 's/^/  /'
  found=1
fi

# Contents. Files listed by --cached but deleted from the work tree are skipped. Any
# grep output, including an error reading a file, is treated as a hit: this fails
# closed rather than passing a file it could not read.
content_hits="$(
  cd "$ROOT" &&
    while IFS= read -r -d '' f; do
      [ -f "$f" ] && printf '%s\0' "$f"
    done <"$files" | xargs -0 -r grep -F -i -n -H -I -f "$patterns" -- 2>&1
)"
if [ -n "$content_hits" ]; then
  echo "agnostic-guard: integration name in file contents:"
  printf '%s\n' "$content_hits" | head -40 | sed 's/^/  /'
  found=1
fi

if [ "$found" = 1 ]; then
  echo "The core is integration-agnostic (CLAUDE.md). Use a neutral kind string such as"
  echo "\`demo\`, or move the integration's concept into docs/contracts/integration/."
  exit 1
fi
exit 0
