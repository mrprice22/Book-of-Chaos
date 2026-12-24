#!/usr/bin/env bash
# THE quality gate. One command, one verdict.
#
# Everything funnels through this script: the Claude Code Stop hook, CI, and you.
# There is deliberately no second way to ask "is the build green?" — if a check
# matters, it belongs here, and if it is here, nothing merges without it.
#
#   ./scripts/verify.sh          run every applicable stage
#   ./scripts/verify.sh --list   show stages and whether they would run
#
# Stage semantics:
#   RUN  — the stage applies and must pass
#   SKIP — the code it checks does not exist yet (expected during early milestones)
#   FAIL — the stage applies and did not pass
#
# A stage whose source exists but whose toolchain is missing is a FAIL, not a SKIP.
# Silently skipping real checks is how a green build starts lying.
set -uo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO"

# Colour only for a human at a terminal. Hook output and CI logs get plain text, so
# `grep FAIL` works on them without fighting escape sequences.
if [ -t 1 ] && [ -z "${NO_COLOR:-}" ]; then
  RED=$'\033[1;31m'; GREEN=$'\033[1;32m'; DIM=$'\033[2m'; OFF=$'\033[0m'
else
  RED=''; GREEN=''; DIM=''; OFF=''
fi
LIST_ONLY=0
[ "${1:-}" = "--list" ] && LIST_ONLY=1

# One run at a time. The e2e stages start a real SpacetimeDB and a real vite on fixed
# ports (3000, 5173) and share client/test-results, so two overlapping runs tear down
# each other's servers. The symptom is ERR_CONNECTION_REFUSED, artifact ENOENTs and
# timeouts, none of which names the cause. On 2026-11-20 the Stop hook had six runs
# going at once. A second run now waits its turn, and says so.
#
# The lock lives in the git dir: shared by the host and the dev container (same bind
# mount), never committed, and present in CI's checkout. No git dir or no flock means
# no lock, which is the old behaviour, not a failure.
#
# The file was `boc-verify.lock` until 2026-12-24, when a dev container that had
# inherited it (see `tc` below) held it for good. A held lock is freed only by ending the
# process that holds it, and that container could not be restarted by an unattended run,
# so the name moved on with the fix. The old file is inert.
VERIFY_LOCK_WAIT="${VERIFY_LOCK_WAIT:-1800}"
if [ "$LIST_ONLY" = 0 ] && command -v flock >/dev/null 2>&1 &&
  git_dir="$(git -C "$REPO" rev-parse --git-common-dir 2>/dev/null)"; then
  case "$git_dir" in /*) ;; *) git_dir="$REPO/$git_dir" ;; esac
  exec 9>"$git_dir/boc-verify-gate.lock"
  if ! flock -n 9; then
    echo "another verify.sh is running; waiting up to ${VERIFY_LOCK_WAIT}s for it to finish"
    if ! flock -w "$VERIFY_LOCK_WAIT" 9; then
      echo "VERIFY RED    gave up after ${VERIFY_LOCK_WAIT}s waiting for another verify.sh run"
      exit 1
    fi
  fi
fi

FAILED=(); RAN=0; SKIPPED=0

in_container() { [ -f /run/.containerenv ] || [ -f /.dockerenv ]; }

BOOTSTRAP='[ -s "$HOME/.boc-env" ] && . "$HOME/.boc-env";'

# Toolchain reachable? Either we are inside the dev container, or CI installed it
# directly, or the container exists on the host and dev.sh can enter it.
toolchain_ready() {
  if in_container || [ -n "${CI:-}" ]; then
    bash -c "$BOOTSTRAP command -v cargo >/dev/null 2>&1"
  else
    podman container exists boc-dev 2>/dev/null
  fi
}

# Execute inside whichever environment owns the toolchain.
#
# `9>&-`: a stage does not inherit the lock. A flock is held by every process that has
# the file open, and a stage can start the stopped dev container, whose conmon outlives
# this run. On 2026-12-24 one did, at 07:19: the container held the lock all day, and
# every later run waited out VERIFY_LOCK_WAIT and went red without running a stage.
tc() {
  if in_container || [ -n "${CI:-}" ]; then
    bash -c "$BOOTSTRAP cd '$REPO' && $*" 9>&-
  else
    "$REPO/scripts/dev.sh" run "$*" 9>&-
  fi
}

# stage <name> <guard-path> <command...>
#   guard-path missing        -> SKIP
#   guard-path present, no toolchain -> FAIL (loudly)
stage() {
  local name="$1" guard="$2"; shift 2
  local cmd="$*"

  if [ ! -e "$REPO/$guard" ]; then
    printf '%s  SKIP%s  %-22s %s(%s not present yet)%s\n' "$DIM" "$OFF" "$name" "$DIM" "$guard" "$OFF"
    SKIPPED=$((SKIPPED + 1)); return 0
  fi

  if [ "$LIST_ONLY" = 1 ]; then
    printf '   RUN   %-22s %s%s%s\n' "$name" "$DIM" "$cmd" "$OFF"; return 0
  fi

  if ! toolchain_ready; then
    printf '%s  FAIL%s  %-22s toolchain unavailable — run ./scripts/dev.sh setup\n' "$RED" "$OFF" "$name"
    FAILED+=("$name (no toolchain)"); return 0
  fi

  printf '   ....  %-22s\r' "$name"
  local out status
  out="$(tc "$cmd" 2>&1)"; status=$?
  RAN=$((RAN + 1))

  if [ $status -eq 0 ]; then
    printf '%s  PASS%s  %-22s\n' "$GREEN" "$OFF" "$name"
  else
    printf '%s  FAIL%s  %-22s\n' "$RED" "$OFF" "$name"
    printf '%s\n' "$out" | tail -40 | sed 's/^/         /'
    FAILED+=("$name")
  fi
}

# --- Stages that need no toolchain -----------------------------------------
if [ "$LIST_ONLY" = 0 ]; then
  syntax_bad=()
  while IFS= read -r f; do
    bash -n "$f" 2>/dev/null || syntax_bad+=("$f")
  done < <(find "$REPO/scripts" -name '*.sh' -type f 2>/dev/null)
  if [ ${#syntax_bad[@]} -eq 0 ]; then
    printf '%s  PASS%s  %-22s\n' "$GREEN" "$OFF" "shell-syntax"
  else
    printf '%s  FAIL%s  %-22s %s\n' "$RED" "$OFF" "shell-syntax" "${syntax_bad[*]}"
    FAILED+=("shell-syntax")
  fi
  RAN=$((RAN + 1))

  # The core names no integration (v0.3 Definition of Done, item 7). Self-test first:
  # a guard that has stopped finding planted names must not get to call the tree clean.
  # Needs only git and grep, so it runs where it stands, like shell-syntax, and cannot
  # SKIP: a missing name list is a FAIL inside the guard.
  if guard_out="$(bash scripts/agnostic-guard.test.sh 2>&1 && bash scripts/agnostic-guard.sh 2>&1)"; then
    printf '%s  PASS%s  %-22s\n' "$GREEN" "$OFF" "agnostic-guard"
  else
    printf '%s  FAIL%s  %-22s\n' "$RED" "$OFF" "agnostic-guard"
    printf '%s\n' "$guard_out" | tail -40 | sed 's/^/         /'
    FAILED+=("agnostic-guard")
  fi
  RAN=$((RAN + 1))

  # Timeline nodes are append-only (v0.3 Definition of Done, item 2): server code may
  # reach the `nodes` table only to insert or read. Self-tested first, as above, and
  # needs only bash and grep, so it cannot SKIP.
  if append_out="$(bash scripts/append-only.test.sh 2>&1 && bash scripts/append-only.sh 2>&1)"; then
    printf '%s  PASS%s  %-22s\n' "$GREEN" "$OFF" "append-only"
  else
    printf '%s  FAIL%s  %-22s\n' "$RED" "$OFF" "append-only"
    printf '%s\n' "$append_out" | tail -40 | sed 's/^/         /'
    FAILED+=("append-only")
  fi
  RAN=$((RAN + 1))
fi

# --- Toolchain --------------------------------------------------------------
# First, so that "the environment is wrong" is reported as itself rather than as
# whichever later stage happens to trip over it. Guarded on the pins file, which
# always exists, so this stage can never SKIP.
stage "preflight"    "scripts/toolchain-versions.sh" "bash scripts/preflight.sh"

# --- Server (SpacetimeDB Rust module) --------------------------------------
stage "rust-fmt"     "server/Cargo.toml" "cd server && cargo fmt --all -- --check"
stage "rust-clippy"  "server/Cargo.toml" "cd server && cargo clippy --all-targets -- -D warnings"
stage "rust-test"    "server/Cargo.toml" "cd server && cargo test --all"
stage "rust-wasm"    "server/Cargo.toml" "cd server && cargo build --release --target wasm32-unknown-unknown"

# --- Client (Vite + React + TS) --------------------------------------------
stage "ts-typecheck"  "client/package.json" "cd client && npx tsc --noEmit"
stage "ts-lint"       "client/package.json" "cd client && npm run --silent lint"
stage "ts-test"       "client/package.json" "cd client && npm run --silent test -- --run"
stage "client-build"  "client/package.json" "cd client && npm run --silent build"

# --- Repo scripts written in TypeScript -------------------------------------
# scripts/seed.ts imports the generated bindings, so it is checked with the client's
# toolchain. ESLint cannot reach it (flat config refuses files outside its base path),
# so tsc is the gate here — which is what catches a binding that changed shape.
stage "seed-typecheck" "scripts/seed.ts" "cd client && npx tsc --noEmit -p tsconfig.seed.json"

# --- End to end -------------------------------------------------------------
# Two Playwright projects, two stages, so "authorization is broken" never arrives
# wearing a label that says "smoke". Each invocation brings the stack up itself
# (~25s); sharing one would mean one stage's failure could mask the other's.
stage "e2e-smoke"     "client/e2e/smoke.spec.ts" \
  "cd client && npm run --silent test:e2e -- --project=chromium"

# The only check that would notice a `rules::require_owner` call being deleted.
stage "auth-reject"   "client/e2e/auth-reject.spec.ts" \
  "cd client && npm run --silent test:e2e -- --project=auth-reject"

# The only check that would notice `public` being added to the quiz answer key —
# the one change that would quietly reduce v0.2 to v0.1 with extra steps.
stage "answer-key"    "client/e2e/answer-key.spec.ts" \
  "cd client && npm run --silent test:e2e -- --project=answer-key"

# The reader-side twin of `auth-reject`: the only check that would notice
# `complete_block` starting to accept a quiz block, or a failing score completing
# one. Both are single-call bypasses of the whole release.
stage "quiz-gate"     "client/e2e/quiz-gate.spec.ts" \
  "cd client && npm run --silent test:e2e -- --project=quiz-gate"

# The only check that a caller who is not signed in reads just the books open to it,
# from views over private tables, and calls no writing reducer (M15.3). It is also the
# only check that runs real ID tokens through the module's sign-in rule: a valid token
# from an issuer nobody chose, a wrong audience, and SpacetimeAuth's anonymous login
# must all count as not signed in.
stage "anonymous"     "client/e2e/anonymous.spec.ts" \
  "cd client && npm run --silent test:e2e -- --project=anonymous"

# The generic core (M16): only the owner changes a work or its workers, only they
# register its schemas, a revoked worker is refused from its next call, a malformed
# view is refused on write, a private work reaches only its owner and workers, and the
# work tables cannot be subscribed to. Since M17.2 it also holds a work's branches: a
# trunk made with each work, never more visible than the work, and its nodes (M17.3),
# appended only at a branch's head by its owner or a worker.
stage "works"         "client/e2e/works.spec.ts" \
  "cd client && npm run --silent test:e2e -- --project=works"

# The only check that a work's owner-only state (M18.3) reaches its owner and its
# workers and nobody else: not a stranger who reads the work and owns state of its own,
# not a worker of another work, not an anonymous caller, not a query narrowed to the
# owner's work, and not a worker once revoked (M18.4, decision 0001).
stage "owner-state"   "client/e2e/owner-state.spec.ts" \
  "cd client && npm run --silent test:e2e -- --project=owner-state"

# The work routes in a browser (M20.4): a work, a branch and a step open the story as it
# was there, and every subscription the page sends for a work table carries a WHERE.
# The client cache is shared per table, so one unfiltered query would pull every work's
# rows (decision 0004). This reads the page's own websocket frames to hold it.
stage "work-routes"   "client/e2e/work-routes.spec.ts" \
  "cd client && npm run --silent test:e2e -- --project=work-routes"

# --- Verdict ----------------------------------------------------------------
[ "$LIST_ONLY" = 1 ] && exit 0

echo
if [ ${#FAILED[@]} -eq 0 ]; then
  printf '%sVERIFY GREEN%s  %d ran, %d skipped\n' "$GREEN" "$OFF" "$RAN" "$SKIPPED"
  [ "$SKIPPED" -gt 0 ] && printf '%s(skips are expected until the matching milestone lands)%s\n' "$DIM" "$OFF"
  exit 0
fi

printf '%sVERIFY RED%s    %d failed: %s\n' "$RED" "$OFF" "${#FAILED[@]}" "${FAILED[*]}"
exit 1
