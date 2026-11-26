#!/usr/bin/env bash
# Self-test for append-only.sh. It runs before the guard is trusted on the real tree,
# inside the same verify stage, so a guard that has quietly stopped finding anything
# turns the stage red instead of green.
set -uo pipefail

GUARD="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/append-only.sh"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

failures=0
n=0

# fresh <name>: a tree whose server declares the table and only inserts and reads it.
fresh() {
  local dir="$WORK/$1"
  mkdir -p "$dir/server/src"
  cat >"$dir/server/src/lib.rs" <<'RS'
#[spacetimedb::table(accessor = nodes)]
pub struct Node {
    #[primary_key]
    pub node_id: String,
}

pub fn append(ctx: &ReducerContext, node: Node) {
    ctx.db.nodes().insert(node);
    let _ = ctx.db.nodes().try_insert(other);
}

pub fn read(ctx: &ReducerContext, id: String) {
    let parent = ctx
        .db
        .nodes()
        .node_id()
        .find(id);
    let on_branch = ctx.db.nodes().branch_id().filter(7).count();
    let all = ctx.db.nodes().iter().count() + ctx.db.nodes().count();
}
RS
  printf '%s' "$dir"
}

# expect <pass|fail> <description> <dir>
expect() {
  local want="$1" what="$2" dir="$3"
  local out status got
  out="$(bash "$GUARD" "$dir" 2>&1)"; status=$?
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
expect pass "inserts and reads, one call split over lines" "$d"

d="$(fresh update)"
printf 'fn f(ctx: &ReducerContext, n: Node) {\n    ctx.db.nodes().node_id().update(n);\n}\n' >>"$d/server/src/lib.rs"
expect fail "an update through the primary key" "$d"
case "$LAST_OUT" in *server/src/lib.rs*) ;; *)
  printf '  WRONG the failure does not name the offending file\n'; failures=$((failures + 1)) ;;
esac

d="$(fresh delete-split)"
cat >>"$d/server/src/lib.rs" <<'RS'
fn f(ctx: &ReducerContext, id: String) {
    ctx.db
        .nodes()
        .node_id()
        .delete(id);
}
RS
expect fail "a delete that rustfmt split over four lines" "$d"

d="$(fresh table-delete)"
printf 'fn f(ctx: &ReducerContext, n: Node) { ctx.db.nodes().delete(n); }\n' >>"$d/server/src/lib.rs"
expect fail "a delete on the table itself" "$d"

d="$(fresh handle)"
printf 'fn f(ctx: &ReducerContext) { let t = ctx.db.nodes(); t.clear(); }\n' >>"$d/server/src/lib.rs"
expect fail "a handle kept in a variable" "$d"

d="$(fresh other-file)"
mkdir -p "$d/server/src/timeline"
printf 'fn f(ctx: &ReducerContext, n: Node) { ctx.db.nodes().node_id().try_update(n); }\n' >"$d/server/src/timeline/mod.rs"
expect fail "a change in another file, in a subdirectory" "$d"

# purge <name>: a fresh tree with the one sanctioned purge, M17.5's.
purge() {
  local d
  d="$(fresh "$1")"
  cat >>"$d/server/src/lib.rs" <<'RS'
#[spacetimedb::reducer]
pub fn purge_branch(ctx: &ReducerContext, branch_id: u64) -> Result<(), String> {
    ctx.db.nodes().branch_id().delete(branch_id);
    Ok(())
}
RS
  printf '%s' "$d"
}

d="$(purge purge)"
expect pass "the one purge, on one line, inside fn purge_branch" "$d"

d="$(purge purge-twice)"
printf 'fn purge_again(ctx: &ReducerContext) { ctx.db.nodes().branch_id().delete(1); }\n' >>"$d/server/src/lib.rs"
expect fail "a second purge, in another function" "$d"

d="$(purge purge-twice-in-place)"
sed -i 's/^\(    ctx.db.nodes().branch_id().delete(branch_id);\)$/\1\n\1/' "$d/server/src/lib.rs"
expect fail "the purge's delete written twice inside fn purge_branch" "$d"

d="$(fresh purge-elsewhere)"
printf 'pub fn tidy(ctx: &ReducerContext) {\n    ctx.db.nodes().branch_id().delete(1);\n}\n' >>"$d/server/src/lib.rs"
expect fail "the purge's delete outside fn purge_branch" "$d"

d="$(fresh purge-split)"
cat >>"$d/server/src/lib.rs" <<'RS'
pub fn purge_branch(ctx: &ReducerContext, branch_id: u64) {
    ctx.db
        .nodes()
        .branch_id()
        .delete(branch_id);
}
RS
expect fail "the purge's delete split over lines, so its place cannot be checked" "$d"

d="$(purge purge-other-index)"
printf 'pub fn purge_branch_too(ctx: &ReducerContext) { ctx.db.nodes().work_id().delete(1); }\n' >>"$d/server/src/lib.rs"
expect fail "a delete through another index, beside the purge" "$d"

d="$(purge purge-plus-update)"
printf 'fn f(ctx: &ReducerContext, n: Node) { ctx.db.nodes().branch_id().update(n); }\n' >>"$d/server/src/lib.rs"
expect fail "an update through the purge's index" "$d"

d="$(fresh renamed)"
sed -i 's/accessor = nodes/accessor = timeline_nodes/' "$d/server/src/lib.rs"
expect fail "the table renamed, leaving the guard nothing to guard" "$d"

d="$(fresh twice)"
printf '#[spacetimedb::table(accessor = nodes, public)]\npub struct Again {}\n' >>"$d/server/src/lib.rs"
expect fail "the table declared twice" "$d"

d="$(fresh no-server)"
rm -rf "$d/server"
expect fail "no server source at all" "$d"

if [ $failures -gt 0 ]; then
  echo "append-only self-test: $failures of $n cases wrong"
  exit 1
fi
echo "append-only self-test: $n cases ok"
