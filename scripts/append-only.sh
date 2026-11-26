#!/usr/bin/env bash
# Fail if server code can change or delete a timeline node (M17.1).
#
#   ./scripts/append-only.sh [root]
#
# The `nodes` table is append-only (docs/v0.3-scope.md, Definition of Done item 2).
# Rather than list the ways a row can be changed (update, delete, clear, a handle kept
# in a variable and used later, whatever the SDK adds next), this lists the ways the
# table may be reached, and fails on anything else:
#
#   .nodes().insert(          .nodes().try_insert(
#   .nodes().iter(            .nodes().count(
#   .nodes().<index>().find(  .nodes().<index>().filter(
#
# Every `.nodes()` under server/src, in code or in a comment, must be one of those,
# with one exception the scope names: "the owner purging a hidden branch whole"
# (M17.5). Exactly this, on one line, inside `fn purge_branch`, at most once in the
# whole tree:
#
#   .nodes().branch_id().delete(
#
# A copy anywhere else, a second copy, or the call split over lines fails.
# Whitespace is removed first, so a call rustfmt has split over several lines is read
# as one. The table must be declared exactly once as `accessor = nodes`: renaming it
# would otherwise leave this guard looking for nothing, and green.
#
# Exit 0 clean, 1 a forbidden use was found or the table is not where it should be.
set -uo pipefail

ROOT="${1:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)}"
SRC="$ROOT/server/src"

if [ ! -d "$SRC" ]; then
  echo "append-only: $SRC is missing"
  exit 1
fi

ALLOWED='\.nodes\(\)(\.(insert|try_insert|iter|count)\(|\.[a-z_][a-z0-9_]*\(\)\.(find|filter)\()'
PURGE_FLAT='\.nodes\(\)\.branch_id\(\)\.delete\('
PURGE_LINE='.nodes().branch_id().delete(' # a fixed string, for awk's index()

declared=0
found=0
purges=0          # the purge's delete, wherever it is, however it is spread
purges_in_place=0 # the same, on one line, inside fn purge_branch
while IFS= read -r -d '' f; do
  flat="$(tr -d '[:space:]' <"$f")" || { echo "append-only: cannot read $f"; exit 1; }
  declared=$((declared + $(grep -oE 'table\(accessor=nodes[,)]' <<<"$flat" | wc -l)))
  purges=$((purges + $(grep -oE "$PURGE_FLAT" <<<"$flat" | wc -l)))
  purges_in_place=$((purges_in_place + $(awk -v pat="$PURGE_LINE" '
    match($0, /^[[:space:]]*(pub(\([^)]*\))?[[:space:]]+)?fn[[:space:]]+[a-z_][a-z0-9_]*/) {
      fn = substr($0, RSTART, RLENGTH); sub(/.*fn[[:space:]]+/, "", fn)
    }
    fn == "purge_branch" && index($0, pat) { n++ }
    END { print n + 0 }' "$f")))
  uses="$(grep -oE '\.nodes\(\).{0,60}' <<<"$flat" || true)"
  [ -z "$uses" ] && continue
  bad="$(grep -vE "^$ALLOWED" <<<"$uses" | grep -vE "^$PURGE_FLAT" || true)"
  if [ -n "$bad" ]; then
    echo "append-only: ${f#"$ROOT"/} reaches the nodes table other than to insert or read:"
    printf '%s\n' "$bad" | sed 's/^/  /'
    found=1
  fi
done < <(find "$SRC" -name '*.rs' -type f -print0)

if [ "$declared" -ne 1 ]; then
  echo "append-only: expected one table declared as \`accessor = nodes\` under server/src, found $declared"
  exit 1
fi

if [ "$purges" -gt 1 ] || [ "$purges" -ne "$purges_in_place" ]; then
  echo "append-only: a node may be deleted in one place only: one line,"
  echo "  .nodes().branch_id().delete(  inside fn purge_branch (M17.5)."
  echo "  Found $purges such deletes, $purges_in_place of them there."
  found=1
fi

if [ "$found" = 1 ]; then
  echo "Nodes are append-only (docs/v0.3-scope.md). A change to a node is a new node,"
  echo "and a different response is a fork (M17.4). Reach the table only to insert or read."
  exit 1
fi
exit 0
