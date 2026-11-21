#!/usr/bin/env bash
# Self-test for agnostic-guard.sh. It runs before the guard is trusted on the real
# tree, inside the same verify stage, so a guard that has quietly stopped finding
# anything turns the stage red instead of green.
#
# Every case builds a throwaway git repo with a made-up integration name, `zorblax`,
# which no real list will ever contain.
set -uo pipefail

GUARD="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/agnostic-guard.sh"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

failures=0
n=0

# fresh <name>: a clean repo with neutral files in all three scanned roots.
fresh() {
  local dir="$WORK/$1"
  mkdir -p "$dir/server/src" "$dir/client/src" "$dir/scripts" "$dir/docs/contracts/integration"
  git -C "$dir" init -q
  printf 'node_modules/\ntarget/\n' >"$dir/.gitignore"
  printf 'fn kind() -> &%sstatic str { "demo" }\n' "'" >"$dir/server/src/lib.rs"
  printf 'export const kind = "demo";\n' >"$dir/client/src/kind.ts"
  printf '#!/usr/bin/env bash\necho demo\n' >"$dir/scripts/run.sh"
  printf '# a comment that is not a name\n\nzorblax\n' >"$dir/docs/contracts/integration/known-integrations.txt"
  git -C "$dir" add -A
  printf '%s' "$dir"
}

# expect <pass|fail> <description> <dir> [names-file]
expect() {
  local want="$1" what="$2" dir="$3"; shift 3
  local out status got
  out="$(bash "$GUARD" "$dir" "$@" 2>&1)"; status=$?
  n=$((n + 1))
  if [ $status -eq 0 ]; then got=pass; else got=fail; fi
  if [ "$got" = "$want" ]; then
    printf '  ok    %s\n' "$what"
  else
    printf '  WRONG %s (wanted %s, got %s)\n' "$what" "$want" "$got"
    printf '%s\n' "$out" | sed 's/^/        /'
    failures=$((failures + 1))
  fi
  LAST_OUT="$out"
}

d="$(fresh clean)"
expect pass "a neutral tree passes" "$d"

d="$(fresh in-server)"
printf '// ZorBlax_core turn handling\n' >>"$d/server/src/lib.rs"
expect fail "a name in tracked server code, in mixed case and inside a word" "$d"
case "$LAST_OUT" in *server/src/lib.rs*) ;; *)
  printf '  WRONG the failure does not name the offending file\n'; failures=$((failures + 1)) ;;
esac

d="$(fresh untracked)"
printf 'export const k = "zorblax";\n' >"$d/client/src/new.ts"
expect fail "a name in a new file nobody has staged yet" "$d"

d="$(fresh in-scripts)"
printf 'echo zorblax\n' >>"$d/scripts/run.sh"
expect fail "a name in scripts/" "$d"

d="$(fresh in-path)"
mkdir -p "$d/client/src/kinds/zorblax"
printf 'export {};\n' >"$d/client/src/kinds/zorblax/index.ts"
expect fail "a name only in a path, with neutral contents" "$d"

d="$(fresh ignored)"
mkdir -p "$d/client/node_modules/pkg" "$d/server/target"
printf 'zorblax\n' >"$d/client/node_modules/pkg/index.js"
printf 'zorblax\n' >"$d/server/target/out.txt"
expect pass "a name in dependencies or build output is not the core's" "$d"

d="$(fresh outside)"
printf 'zorblax is our first integration\n' >"$d/docs/readme.md"
expect pass "a name outside server/, client/ and scripts/" "$d"

d="$(fresh empty-list)"
printf '# only comments\n\n   \n' >"$d/docs/contracts/integration/known-integrations.txt"
expect fail "a list with no names fails rather than passing vacuously" "$d"

d="$(fresh no-list)"
rm "$d/docs/contracts/integration/known-integrations.txt"
expect fail "a missing list fails" "$d"

if [ $failures -gt 0 ]; then
  echo "agnostic-guard self-test: $failures of $n cases wrong"
  exit 1
fi
echo "agnostic-guard self-test: $n cases ok"
