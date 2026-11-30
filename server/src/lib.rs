//! Book of Chaos — SpacetimeDB module.
//!
//! Content is a dependency graph, not a page sequence. This crate owns the graph,
//! the unlock rules, and the trust boundary: every reducer validates authorization
//! first, then inputs, then mutates. Client-side checks are UX, never security.
//!
//! Domain reducers arrive in M2 and the unlock engine in M3.

pub mod documents;
pub mod rules;
pub mod sanitize;
pub mod signin;
pub mod ulid;
pub mod unlock;

use spacetimedb::{
    Identity, ReducerContext, ScheduleAt, SpacetimeType, Table, Timestamp, ViewContext,
};

// ---------------------------------------------------------------------------
// Enums
// ---------------------------------------------------------------------------

/// v0.1 recognises no third state. `Archived` is in the design doc and deferred.
#[derive(SpacetimeType, Clone, Copy, Debug, PartialEq, Eq)]
pub enum BookStatus {
    Draft,
    Published,
}

/// v0.2 adds `Quiz` — the block type that makes an unlock *earned* rather than
/// self-reported. `Assignment`, `Reflection` and `Milestone` remain deferred:
/// each is a submission or meta-block subsystem, and `Quiz` is the one that
/// closes v0.1's gap.
#[derive(SpacetimeType, Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockType {
    Reading,
    ResourceLink,
    Quiz,
}

// ---------------------------------------------------------------------------
// Tables
// ---------------------------------------------------------------------------

/// A user row exists only once an identity has claimed a username. Anonymous
/// identities simply have no row here, which is what lets `username` carry a real
/// unique constraint instead of a placeholder value that every unclaimed identity
/// would collide on.
#[spacetimedb::table(accessor = users, public)]
pub struct User {
    #[primary_key]
    pub identity: Identity,
    /// Unique across the platform and immutable once claimed (M2.1).
    #[unique]
    pub username: String,
    /// Editable, no uniqueness constraint.
    pub display_name: String,
    pub created_at: Timestamp,
}

#[spacetimedb::table(accessor = books)]
pub struct Book {
    #[primary_key]
    #[auto_inc]
    pub book_id: u64,
    /// The creator. The only Owner — ownership transfer is deferred.
    #[index(btree)]
    pub owner: Identity,
    pub title: String,
    pub description: String,
    pub status: BookStatus,
    /// Unpopulated in v0.1. Carried forward from the design doc because a nullable
    /// column now is minutes and a backfill later is days.
    pub locale: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    /// Whether a reader who is not signed in may read this book (M15.3). Set by the
    /// owner, off by default. Indexed because the reading views reach books only
    /// through an index (decision 0001), and this is the column they select on.
    #[default(false)]
    #[index(btree)]
    pub anonymous_access: bool,
}

#[spacetimedb::table(accessor = chapters)]
pub struct Chapter {
    #[primary_key]
    #[auto_inc]
    pub chapter_id: u64,
    #[index(btree)]
    pub book_id: u64,
    pub title: String,
    pub description: String,
    /// Author-defined order within the book. Fixed ordering only in v0.1.
    pub position: u32,
    /// Optional chapters do not count toward book completion.
    pub is_optional: bool,
    /// Pinned chapters are reachable regardless of dependency state (glossary,
    /// appendix). Both flags are cheap and they materially change the graph.
    pub is_pinned: bool,
    pub locale: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[spacetimedb::table(accessor = knowledge_blocks)]
pub struct KnowledgeBlock {
    #[primary_key]
    #[auto_inc]
    pub block_id: u64,
    #[index(btree)]
    pub chapter_id: u64,
    pub title: String,
    pub block_type: BlockType,
    /// Sanitized server-side on write (M2.4). Never trust the client's HTML.
    pub body_html: String,
    /// Target for a `ResourceLink`; `None` for a `Reading` block.
    pub url: Option<String>,
    pub position: u32,
    /// A chapter is Complete when every non-optional block in it is complete,
    /// so optionality lives on the block as well as the chapter.
    pub is_optional: bool,
    pub locale: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// One row per edge: `chapter_id` requires `depends_on_chapter_id` to be complete.
/// Chapter-level hard dependencies only — block-level prerequisites are deferred.
#[spacetimedb::table(accessor = chapter_deps)]
pub struct ChapterDep {
    #[primary_key]
    #[auto_inc]
    pub dep_id: u64,
    /// The dependent chapter — the one that stays Blocked.
    #[index(btree)]
    pub chapter_id: u64,
    /// The prerequisite chapter.
    #[index(btree)]
    pub depends_on_chapter_id: u64,
}

/// One row per edge: `block_id` requires `depends_on_block_id` to be complete.
///
/// The block-level twin of `ChapterDep`, and deliberately the same shape — the
/// same cycle search runs over both, so an edge is an edge. The difference is
/// scope: a chapter's prerequisites must be siblings in the same *chapter list*,
/// while a block's may sit in any chapter of the same book. That is the v0.2
/// scope's wording — "within its chapter or across chapters" — and it is why
/// `set_block_deps` gathers candidates book-wide rather than chapter-wide.
#[spacetimedb::table(accessor = block_deps)]
pub struct BlockDep {
    #[primary_key]
    #[auto_inc]
    pub dep_id: u64,
    /// The dependent block — the one that stays locked.
    #[index(btree)]
    pub block_id: u64,
    /// The prerequisite block.
    #[index(btree)]
    pub depends_on_block_id: u64,
}

/// One row per (reader, completed block). Absence means "not complete", so
/// `complete_block` is naturally idempotent (M3.3).
#[spacetimedb::table(accessor = reader_progress, public)]
pub struct ReaderProgress {
    #[primary_key]
    #[auto_inc]
    pub progress_id: u64,
    #[index(btree)]
    pub identity: Identity,
    #[index(btree)]
    pub block_id: u64,
    pub completed_at: Timestamp,
}

// ---------------------------------------------------------------------------
// Quiz tables
// ---------------------------------------------------------------------------
//
// Six tables, five of them public. SpacetimeDB pushes the rows of a public
// table to every subscribed client, so "which option is correct" cannot be a
// column on anything a reader can subscribe to — it would be a "Mark as
// complete" button with extra steps. The split below is the load-bearing
// architecture of v0.2:
//
//   quiz_config     public   — the pass threshold, which the reader is entitled to
//   quiz_questions  public   — prompt text, order, and how many answers to accept
//   quiz_options    public   — option text and order, and nothing about truth
//   quiz_attempts   public   — a reader's score and verdict, never their answers
//   quiz_attempt_results
//                   public   — which questions an attempt got right, never which
//                              options it picked
//   quiz_answer_key PRIVATE  — which options are correct. Reducer code only.
//
// `quiz_answer_key` carries no `public` attribute, so it is absent from the
// client schema entirely: `spacetime generate` emits no binding for it and a
// subscription naming it is refused by the server. That is asserted by
// `client/e2e/answer-key.spec.ts`, against a live database, rather than assumed.

/// Per-`Quiz`-block settings. One row per block, keyed by it, so a block either
/// has a quiz or does not — there is no "which config is current" question.
#[spacetimedb::table(accessor = quiz_config)]
pub struct QuizConfig {
    /// The `KnowledgeBlock` this quiz belongs to. Its `block_type` is `Quiz`.
    #[primary_key]
    pub block_id: u64,
    /// Percentage of questions that must be fully correct to pass, `1..=100`.
    /// Validated in `set_quiz` (M10.2).
    pub pass_threshold: u32,
}

#[spacetimedb::table(accessor = quiz_questions)]
pub struct QuizQuestion {
    #[primary_key]
    #[auto_inc]
    pub question_id: u64,
    #[index(btree)]
    pub block_id: u64,
    /// Sanitized server-side on write, exactly like `KnowledgeBlock::body_html`.
    pub prompt_html: String,
    /// Author-defined order within the quiz.
    pub position: u32,
    /// Whether more than one option is correct.
    ///
    /// This is the one fact about the answer key the reader is given, and it has
    /// to be: a radio group and a checkbox group are different controls, and the
    /// client cannot choose between them from private data. It reveals how many
    /// answers to select, never which — `set_quiz` keeps it consistent with the
    /// key rather than accepting it from the author.
    pub is_multi_answer: bool,
}

#[spacetimedb::table(accessor = quiz_options)]
pub struct QuizOption {
    #[primary_key]
    #[auto_inc]
    pub option_id: u64,
    #[index(btree)]
    pub question_id: u64,
    /// Sanitized server-side on write.
    pub text_html: String,
    pub position: u32,
}

/// One graded submission. Public, and per-reader like `ReaderProgress`.
///
/// It stores the verdict, not the submission: the score and whether it passed,
/// never which options were chosen. That keeps the table from becoming an oblique
/// copy of the answer key — rows saying "this selection scored 100%" would carry
/// exactly the fact `quiz_answer_key` exists to withhold, on a public table, for
/// every reader to read.
///
/// A row per attempt rather than a row per reader: retakes are unlimited in v0.2
/// and a passing attempt is not undone by a later failing one, so the history has
/// to survive. Attempt *policy* — caps, cooldowns, best-vs-last — is deferred, and
/// keeping every attempt is what leaves it implementable.
#[spacetimedb::table(accessor = quiz_attempts, public)]
pub struct QuizAttempt {
    #[primary_key]
    #[auto_inc]
    pub attempt_id: u64,
    #[index(btree)]
    pub identity: Identity,
    #[index(btree)]
    pub block_id: u64,
    /// Percentage of questions answered fully correctly, rounded down.
    pub score_percent: u32,
    /// `score_percent >= QuizConfig::pass_threshold`, decided server-side.
    pub passed: bool,
    pub submitted_at: Timestamp,
}

/// Per-question feedback for one attempt: which questions the reader got right.
///
/// Public, and the narrowest thing that can answer "which questions were wrong",
/// which the v0.2 scope lists as part of the feedback a reader gets on submission.
/// A reducer cannot return a value to its caller, so feedback has to be a row.
///
/// **What it deliberately does not store: the selections.** A row says "question 7
/// of attempt 12 was correct" and nothing about which options were ticked, for the
/// same reason `QuizAttempt` stores a verdict rather than a submission. To another
/// reader these rows are unreadable — they do not know what was selected, so
/// "correct" names no option.
///
/// To the reader who submitted it, though, this *is* a slow channel onto the answer
/// key: they know what they ticked, so a handful of retakes on a single-answer
/// question with three options will identify the right one. That is inherent to
/// telling anybody which questions they got wrong, under unlimited retakes — the
/// same information leaks through the score alone on a one-question quiz. It is
/// accepted rather than overlooked: the alternative is withholding the feedback the
/// release promised, and retake *policy*, which is where a cap on this would live,
/// is deferred. Nothing here widens it beyond the reader's own attempts.
#[spacetimedb::table(accessor = quiz_attempt_results, public)]
pub struct QuizAttemptResult {
    #[primary_key]
    #[auto_inc]
    pub result_id: u64,
    /// The `QuizAttempt` this belongs to. Results live and die with their attempt.
    #[index(btree)]
    pub attempt_id: u64,
    #[index(btree)]
    pub question_id: u64,
    pub is_correct: bool,
}

/// The answer key. **Not public** — this table has no `public` attribute and must
/// never gain one.
///
/// Correctness is the presence of a row rather than a boolean column, for the same
/// reason `ReaderProgress` works that way: there is no third state to represent,
/// and a missing row cannot be a stale `false`. It also means the private table
/// holds only the correct option ids, so even a future leak of its whole contents
/// is bounded by what it stores.
#[spacetimedb::table(accessor = quiz_answer_key)]
pub struct QuizAnswerKey {
    /// The correct option. One row per correct option, so a multi-answer question
    /// has several.
    #[primary_key]
    pub option_id: u64,
    /// Denormalised from `QuizOption` so grading can read a question's key without
    /// scanning every option in the book.
    #[index(btree)]
    pub question_id: u64,
}

/// **Retired** with the carry-over it served (M15.2, removed by M15.3 at the human's
/// call). Nothing reads or writes it. It stays only because SpacetimeDB refuses to drop
/// a table that still holds rows ("Cannot remove table `link_requests`: table contains
/// data"), and a database may hold an offer nobody took. Dropping it is in the backlog's
/// parking lot.
#[spacetimedb::table(accessor = link_requests)]
pub struct LinkRequest {
    #[primary_key]
    pub from_identity: Identity,
    pub to_identity: Identity,
    pub created_at: Timestamp,
}

/// Identities that have connected signed in (M15.3). Private.
///
/// A view cannot see the caller's token, only its identity, so the reading views
/// look the caller up here. `identity_connected` writes the row, from the token the
/// connection opened with. That is sound because SpacetimeDB derives an identity from
/// its token's `iss` and `sub`: a signed-in identity is one subject at a trusted
/// issuer, and no anonymous token can arrive as it.
#[spacetimedb::table(accessor = signed_in)]
pub struct SignedIn {
    #[primary_key]
    pub identity: Identity,
    pub first_seen: Timestamp,
}

/// Who may see a work (M16.2). A private work is its owner's alone. A public one
/// is readable by anyone, including a caller who is not signed in.
#[derive(SpacetimeType, Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkVisibility {
    Private,
    Public,
}

/// A work of any kind (docs/v0.3-scope.md, M16). The core stores, permissions and
/// syncs it, and never interprets it: `kind` is a label the integration that
/// generates the work chooses, and no code here branches on its value.
///
/// Private, behind `visible_works`, so a private work reaches no one but its owner
/// (decision 0001's pattern).
#[spacetimedb::table(accessor = works)]
pub struct Work {
    #[primary_key]
    #[auto_inc]
    pub work_id: u64,
    /// The creator, and the only owner. Ownership transfer is not in scope.
    #[index(btree)]
    pub owner: Identity,
    /// Fixed at creation. Schemas and views are registered against a work, so a
    /// kind that changed afterwards would leave them describing something else.
    pub kind: String,
    pub title: String,
    /// Indexed because `visible_works` reaches public works through it.
    #[index(btree)]
    pub visibility: WorkVisibility,
    /// A JSON object. The core reads its own keys from it (the fork policy, M16.4)
    /// and ignores the rest.
    pub settings_json: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// An identity a work's owner has authorized to write on the work's behalf (M16.3):
/// an integration's worker, holding a saved SpacetimeDB token (decision 0005).
///
/// That token never expires and SpacetimeDB cannot revoke it, so this row *is* the
/// credential. Revoking deletes it, and every worker reducer looks the caller up
/// here on every call, through `rules::can_write_for_work`. Private, behind
/// `visible_work_workers`: the owner sees who is authorized, and a worker sees
/// which works authorized it.
#[spacetimedb::table(accessor = work_workers)]
pub struct WorkWorker {
    #[primary_key]
    #[auto_inc]
    pub work_worker_id: u64,
    #[index(btree)]
    pub work_id: u64,
    #[index(btree)]
    pub worker: Identity,
    pub authorized_at: Timestamp,
}

/// A schema a work's documents are tagged with, and how to draw them (M16.5).
///
/// The server checks a schema's size and that it is a JSON Schema, and a view
/// manifest's shape (every viewer's client interprets it). It never checks a
/// document against a schema. Private, behind `visible_work_schemas`, which shows a
/// work's schemas to whoever can read the work.
#[spacetimedb::table(accessor = work_schemas)]
pub struct WorkSchema {
    #[primary_key]
    #[auto_inc]
    pub work_schema_id: u64,
    #[index(btree)]
    pub work_id: u64,
    /// Unique within the work, such as `demo.sheet.v1`. It names one schema for good.
    pub schema_id: String,
    pub json_schema: String,
    /// `docs/contracts/integration/view-manifest.schema.json`. None draws documents
    /// as plain read-only JSON (M20.2).
    pub view_manifest: Option<String>,
    /// The owner or the worker that registered it, or last replaced its view.
    pub registered_by: Identity,
    pub registered_at: Timestamp,
}

/// Who wrote a node (M17.1): a person, or an integration's worker answering them.
#[derive(SpacetimeType, Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeRole {
    Human,
    Worker,
}

/// One step of a work's timeline (M17.1). The timeline is a tree: every node but
/// a work's first has a parent, and a fork is a sibling, never an edit.
///
/// Append-only. No reducer changes or deletes a node, and the `append-only` verify
/// stage (`scripts/append-only.sh`) turns red if code here reaches this table for
/// anything but an insert or a read. The one deletion the scope allows, purging a
/// hidden branch whole, is M17.5's to add, and to add to that stage.
///
/// Private. Nothing reads it yet: who may read a node is its branch's visibility,
/// and branches are M17.2.
#[spacetimedb::table(accessor = nodes)]
pub struct Node {
    /// A ULID (`ulid::encode`), so a node's id sorts by when it was made.
    #[primary_key]
    pub node_id: String,
    #[index(btree)]
    pub work_id: u64,
    /// None only for a work's first node.
    pub parent: Option<String>,
    /// The branch this node was appended to (M17.2).
    #[index(btree)]
    pub branch_id: u64,
    pub author: Identity,
    pub role: NodeRole,
    /// The integration's own JSON. The core stores it and never parses it.
    pub payload_json: String,
    pub created_at: Timestamp,
}

/// Who may read a branch (M17.2), within those who may read its work
/// (`rules::can_read_branch`): `Shared` adds every signed-in reader of the work, and
/// `Public` anonymous ones too (decided 2026-11-25). Set by the branch's owner with
/// `share_branch` (M17.5).
#[derive(SpacetimeType, Clone, Copy, Debug, PartialEq, Eq)]
pub enum BranchVisibility {
    Private,
    Shared,
    Public,
}

impl BranchVisibility {
    fn reach(self) -> rules::BranchReach {
        match self {
            BranchVisibility::Private => rules::BranchReach::Private,
            BranchVisibility::Shared => rules::BranchReach::Shared,
            BranchVisibility::Public => rules::BranchReach::Public,
        }
    }
}

/// A line through a work's timeline (M17.2). A work's first branch, its trunk, is
/// made with the work. Every other branch starts with a fork (M17.4).
///
/// Private, behind `visible_branches`.
#[spacetimedb::table(accessor = branches)]
pub struct Branch {
    #[primary_key]
    #[auto_inc]
    pub branch_id: u64,
    /// Indexed because `visible_branches` reaches a work's branches through it.
    #[index(btree)]
    pub work_id: u64,
    /// The branch's first node, the human node a fork made (M17.4). None for a trunk.
    pub fork_node: Option<String>,
    /// The work's owner for a trunk, the caller of `fork` otherwise.
    #[index(btree)]
    pub owner: Identity,
    /// The latest node on the branch, the only place one may be appended (M17.3).
    /// None only for a trunk nothing has been appended to yet.
    pub head: Option<String>,
    pub visibility: BranchVisibility,
    /// Set by the work's owner, and the only state in which a branch may be purged
    /// (M17.5). A hidden branch is read only by its owner, the work's owner and the
    /// work's workers, whatever its visibility.
    pub hidden: bool,
    pub created_at: Timestamp,
}

/// A typed document, stored on the node where it changes (M18.1). Its value at a
/// later node is the latest one along that node's ancestor path (M18.2).
///
/// The core checks who writes it, its size, and that its `schema_id` is registered
/// on the work, and never parses `body_json`. A document is written once: only at
/// its branch's head, at most one per node and schema id, and never changed, so a
/// node's documents are as fixed as the node. Purging a branch removes its documents
/// with its nodes.
///
/// Private, behind `visible_node_documents`, which reads a document as its node's
/// branch is read.
#[spacetimedb::table(accessor = node_documents)]
pub struct NodeDocument {
    #[primary_key]
    #[auto_inc]
    pub document_id: u64,
    /// Indexed so a node's documents are found without a scan.
    #[index(btree)]
    pub node_id: String,
    pub work_id: u64,
    /// The node's branch, kept here so the view and `purge_branch` reach a branch's
    /// documents by index.
    #[index(btree)]
    pub branch_id: u64,
    /// A schema registered on the work (`work_schemas`), such as `demo.sheet.v1`.
    pub schema_id: String,
    /// The integration's JSON, at most `rules::DOCUMENT_MAX` bytes. Never parsed here.
    pub body_json: String,
    /// The branch's owner or the worker that wrote it.
    pub author: Identity,
    pub created_at: Timestamp,
}

/// What a chunk of owner-only state belongs to (M18.3): a step's journal, or a
/// checkpoint the worker can resume the work from.
#[derive(SpacetimeType, Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerStateKind {
    Journal,
    Checkpoint,
}

/// Owner-only state (M18.3, decision 0001): the worker's backup of a work, a journal
/// and checkpoints per node, which never reach a viewer.
///
/// **Private, and must stay so.** It is read only through `visible_owner_state`,
/// which returns the rows of the caller's own works and of the works whose
/// `work_workers` names the caller. A view reaches rows only by index, so `work_id`
/// is indexed here, and `works.owner` and `work_workers.worker` are indexed there.
///
/// Written only by an authorized worker, as ordered chunks of at most
/// `rules::OWNER_CHUNK_MAX` (decision 0003): the worker splits, the reader joins by
/// `seq`. A chunk is never changed. Purging a branch removes its nodes' chunks.
#[spacetimedb::table(accessor = owner_state)]
pub struct OwnerStateChunk {
    #[primary_key]
    #[auto_inc]
    pub chunk_id: u64,
    /// The owning column: every read reaches a chunk through its work.
    #[index(btree)]
    pub work_id: u64,
    /// Indexed so a node's chunks are found without a scan.
    #[index(btree)]
    pub node_id: String,
    /// The node's branch, so `purge_branch` reaches its chunks by index.
    #[index(btree)]
    pub branch_id: u64,
    pub kind: OwnerStateKind,
    /// The chunk's place among its node's chunks of this kind, from 0, with no gaps.
    pub seq: u32,
    /// The worker's own text. The core stores it and never parses it.
    pub body: String,
    pub written_by: Identity,
    pub written_at: Timestamp,
}

/// What a reader asks a work's worker for (M19.1): the next step on a branch, or a
/// new branch grown from one of its nodes.
#[derive(SpacetimeType, Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestKind {
    Turn,
    Fork,
}

/// Where a request is in its life (M19.1). `Queued` until a worker claims it;
/// `Claimed` while that worker works on it, going back to `Queued` if the claim is
/// released or goes stale (M19.3); `Done` once the worker completes it.
#[derive(SpacetimeType, Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestStatus {
    Queued,
    Claimed,
    Done,
}

/// A reader's request for a turn or a fork (M19.1), queued for the work's workers.
/// Made by `request_turn` and `request_fork` (M19.2), and claimed, completed and
/// released by an authorized worker (M19.3).
///
/// Private, behind `visible_requests`: a request reaches the reader who made it, the
/// work's owner, and the work's authorized workers. Its text is the reader's own, so
/// another reader of the branch does not see it. A view reaches rows only by index,
/// so `work_id` and `requester` are indexed. Purging a branch removes its requests.
#[spacetimedb::table(accessor = requests)]
pub struct WorkRequest {
    #[primary_key]
    #[auto_inc]
    pub request_id: u64,
    /// The owning column: the owner and the workers reach a work's queue through it.
    #[index(btree)]
    pub work_id: u64,
    /// Indexed so `purge_branch` reaches a branch's requests.
    #[index(btree)]
    pub branch_id: u64,
    /// The node the request was made at: for a turn, the branch's head when it was
    /// asked, so a worker can tell the branch has moved on; for a fork, the node to
    /// grow the new branch from.
    pub node_id: String,
    pub kind: RequestKind,
    /// The reader's words. The core stores them and never interprets them.
    pub text: String,
    pub status: RequestStatus,
    /// Indexed because `visible_requests` reaches a reader's own requests through it.
    #[index(btree)]
    pub requester: Identity,
    pub requested_at: Timestamp,
    /// The worker holding the claim, while `status` is `Claimed`.
    pub claimed_by: Option<Identity>,
    /// When it was claimed, so a stale claim can be released (M19.3).
    pub claimed_at: Option<Timestamp>,
}

/// Whether a work's worker is online (M19.4), so a waiting request can say why: one
/// row per work, moved forward by `heartbeat` from any worker the work authorized.
/// It names no worker. Readers learn only whether someone is answering, not who.
///
/// Private, behind `visible_work_presence`, which shows it to whoever reads the work.
#[spacetimedb::table(accessor = work_presence)]
pub struct WorkPresence {
    #[primary_key]
    pub work_id: u64,
    /// The work reads as having a worker online until this time
    /// (`rules::online_until`). Past it, the worker has stopped calling.
    pub online_until: Timestamp,
}

/// A claim's expiry (M19.3): one row per claim, set by `claim_request` for when the
/// claim runs out, at which point the database's timer calls `release_stale_claim`.
/// It releases the request only if it is still held by the very claim this row was
/// set for (`rules::claim_has_expired`), so completing, releasing or claiming again
/// needs no row removed. Private, read by nothing but the timer.
#[spacetimedb::table(accessor = claim_expiries, scheduled(release_stale_claim))]
pub struct ClaimExpiry {
    #[primary_key]
    #[auto_inc]
    pub scheduled_id: u64,
    pub scheduled_at: ScheduleAt,
    pub request_id: u64,
    /// The `claimed_at` of the claim this expiry is for.
    pub claimed_at: Timestamp,
}

// ---------------------------------------------------------------------------
// Lifecycle reducers
// ---------------------------------------------------------------------------

/// Runs once, when the module is first published.
#[spacetimedb::reducer(init)]
pub fn init(_ctx: &ReducerContext) {
    log::info!("book-of-chaos module initialised");
}

/// A client opened a connection. Identity is anonymous until `claim_username` (M2.1).
#[spacetimedb::reducer(client_connected)]
pub fn identity_connected(ctx: &ReducerContext) {
    log::debug!("client connected: {}", ctx.sender());
    let caller = ctx.sender();
    if caller_signed_in(ctx) && ctx.db.signed_in().identity().find(caller).is_none() {
        ctx.db.signed_in().insert(SignedIn {
            identity: caller,
            first_seen: ctx.timestamp,
        });
    }
}

#[spacetimedb::reducer(client_disconnected)]
pub fn identity_disconnected(ctx: &ReducerContext) {
    log::debug!("client disconnected: {}", ctx.sender());
}

// ---------------------------------------------------------------------------
// Identity reducers
// ---------------------------------------------------------------------------

/// Claim a username for the calling identity. One-time and immutable.
///
/// A thin adapter: it reads the two facts the rule needs, delegates the decision,
/// and only then inserts. The `#[unique]` index on `username` is the real backstop
/// — the `username_taken` lookup is here so the caller gets a readable message
/// instead of a constraint violation.
#[spacetimedb::reducer]
pub fn claim_username(ctx: &ReducerContext, username: String) -> Result<(), String> {
    // Authorization first, and signing in is the first half of it (M15.3).
    rules::require_signed_in(caller_signed_in(ctx))?;
    let caller = ctx.sender();
    let caller_has_username = ctx.db.users().identity().find(caller).is_some();
    let username_taken = ctx.db.users().username().find(&username).is_some();

    rules::can_claim_username(caller_has_username, username_taken, &username)?;

    ctx.db.users().insert(User {
        identity: caller,
        display_name: username.clone(),
        username,
        created_at: ctx.timestamp,
    });
    Ok(())
}

/// Is the caller signed in by this module's rule? See `signin` for what that means.
fn caller_signed_in(ctx: &ReducerContext) -> bool {
    ctx.sender_auth().jwt().is_some_and(|jwt| {
        signin::is_signed_in(
            jwt.issuer(),
            jwt.audience(),
            jwt.raw_payload(),
            signin::trusted_clients(),
        )
    })
}

// ---------------------------------------------------------------------------
// Book reducers
// ---------------------------------------------------------------------------

/// Create a book. The caller becomes its Owner — the only writing role in v0.1.
#[spacetimedb::reducer]
pub fn create_book(ctx: &ReducerContext, title: String, description: String) -> Result<(), String> {
    // Authorization first, and signing in is the first half of it (M15.3).
    rules::require_signed_in(caller_signed_in(ctx))?;
    // The creator is the owner by definition, so the owner check is trivially
    // satisfied here; it is still routed through the same rule so that all four
    // book reducers share one code path.
    rules::can_write_book(true, &title, &description)?;

    ctx.db.books().insert(Book {
        book_id: 0, // assigned by #[auto_inc]
        owner: ctx.sender(),
        title: title.trim().to_string(),
        description,
        status: BookStatus::Draft,
        locale: None,
        created_at: ctx.timestamp,
        updated_at: ctx.timestamp,
        anonymous_access: false,
    });
    Ok(())
}

#[spacetimedb::reducer]
pub fn update_book(
    ctx: &ReducerContext,
    book_id: u64,
    title: String,
    description: String,
) -> Result<(), String> {
    // Authorization first, and signing in is the first half of it (M15.3).
    rules::require_signed_in(caller_signed_in(ctx))?;
    let book = find_book(ctx, book_id)?;
    rules::can_write_book(book.owner == ctx.sender(), &title, &description)?;

    ctx.db.books().book_id().update(Book {
        title: title.trim().to_string(),
        description,
        updated_at: ctx.timestamp,
        ..book
    });
    Ok(())
}

/// Flip `Draft` -> `Published`. No snapshots, no versioning — that is deferred.
///
/// Idempotent: publishing an already-published book succeeds and changes nothing,
/// so a double-click cannot produce an error the author has to reason about.
#[spacetimedb::reducer]
pub fn publish_book(ctx: &ReducerContext, book_id: u64) -> Result<(), String> {
    // Authorization first, and signing in is the first half of it (M15.3).
    rules::require_signed_in(caller_signed_in(ctx))?;
    let book = find_book(ctx, book_id)?;
    rules::require_owner(book.owner == ctx.sender())?;

    if book.status == BookStatus::Published {
        return Ok(());
    }
    ctx.db.books().book_id().update(Book {
        status: BookStatus::Published,
        updated_at: ctx.timestamp,
        ..book
    });
    Ok(())
}

/// Let readers who are not signed in read this book, or stop them (M15.3). Only a
/// published book is shown to them, so turning this on for a draft takes effect when
/// it is published.
#[spacetimedb::reducer]
pub fn set_anonymous_access(
    ctx: &ReducerContext,
    book_id: u64,
    enabled: bool,
) -> Result<(), String> {
    // Authorization first, and signing in is the first half of it (M15.3).
    rules::require_signed_in(caller_signed_in(ctx))?;
    let book = find_book(ctx, book_id)?;
    rules::require_owner(book.owner == ctx.sender())?;

    ctx.db.books().book_id().update(Book {
        anonymous_access: enabled,
        updated_at: ctx.timestamp,
        ..book
    });
    Ok(())
}

/// Shared lookup. The "not found" message is deliberately the same one a
/// non-owner would eventually see, so probing for book IDs reveals nothing.
fn find_book(ctx: &ReducerContext, book_id: u64) -> Result<Book, String> {
    ctx.db
        .books()
        .book_id()
        .find(book_id)
        .ok_or_else(|| "That book no longer exists.".to_string())
}

// ---------------------------------------------------------------------------
// Work reducers (M16)
// ---------------------------------------------------------------------------

/// Create a work. The caller becomes its owner.
#[spacetimedb::reducer]
pub fn create_work(
    ctx: &ReducerContext,
    kind: String,
    title: String,
    visibility: WorkVisibility,
    settings_json: String,
) -> Result<(), String> {
    // Authorization first, and signing in is the first half of it (M15.3).
    rules::require_signed_in(caller_signed_in(ctx))?;
    // The creator is the owner by definition, as in `create_book`.
    rules::can_create_work(&kind, &title, &settings_json)?;

    let work = ctx.db.works().insert(Work {
        work_id: 0, // assigned by #[auto_inc]
        owner: ctx.sender(),
        kind,
        title: title.trim().to_string(),
        visibility,
        settings_json,
        created_at: ctx.timestamp,
        updated_at: ctx.timestamp,
    });
    // The trunk (M17.2): the branch a work's first node is appended to. Public within
    // the work, so whoever may read the work reads it.
    ctx.db.branches().insert(Branch {
        branch_id: 0, // assigned by #[auto_inc]
        work_id: work.work_id,
        fork_node: None,
        owner: work.owner,
        head: None,
        visibility: BranchVisibility::Public,
        hidden: false,
        created_at: ctx.timestamp,
    });
    Ok(())
}

/// Change a work's title, visibility or settings. Owner only. The kind is fixed.
#[spacetimedb::reducer]
pub fn update_work(
    ctx: &ReducerContext,
    work_id: u64,
    title: String,
    visibility: WorkVisibility,
    settings_json: String,
) -> Result<(), String> {
    // Authorization first, and signing in is the first half of it (M15.3).
    rules::require_signed_in(caller_signed_in(ctx))?;
    let work = find_work(ctx, work_id)?;
    rules::can_update_work(work.owner == ctx.sender(), &title, &settings_json)?;

    ctx.db.works().work_id().update(Work {
        title: title.trim().to_string(),
        visibility,
        settings_json,
        updated_at: ctx.timestamp,
        ..work
    });
    Ok(())
}

/// Let `worker` write on this work's behalf. Owner only. Authorizing a worker
/// twice changes nothing.
#[spacetimedb::reducer]
pub fn authorize_worker(
    ctx: &ReducerContext,
    work_id: u64,
    worker: Identity,
) -> Result<(), String> {
    // Authorization first, and signing in is the first half of it (M15.3).
    rules::require_signed_in(caller_signed_in(ctx))?;
    let work = find_work(ctx, work_id)?;
    rules::require_work_owner(work.owner == ctx.sender())?;

    if !is_authorized_worker(ctx, work_id, worker) {
        ctx.db.work_workers().insert(WorkWorker {
            work_worker_id: 0, // assigned by #[auto_inc]
            work_id,
            worker,
            authorized_at: ctx.timestamp,
        });
    }
    Ok(())
}

/// Stop `worker` writing on this work's behalf, from its very next call. Owner
/// only. Revoking a worker that is not authorized changes nothing.
#[spacetimedb::reducer]
pub fn revoke_worker(ctx: &ReducerContext, work_id: u64, worker: Identity) -> Result<(), String> {
    // Authorization first, and signing in is the first half of it (M15.3).
    rules::require_signed_in(caller_signed_in(ctx))?;
    let work = find_work(ctx, work_id)?;
    rules::require_work_owner(work.owner == ctx.sender())?;

    let rows: Vec<WorkWorker> = ctx
        .db
        .work_workers()
        .work_id()
        .filter(work_id)
        .filter(|row| row.worker == worker)
        .collect();
    for row in rows {
        ctx.db
            .work_workers()
            .work_worker_id()
            .delete(row.work_worker_id);
    }
    Ok(())
}

/// Register a schema, and optionally its view, on a work (M16.5). The first worker
/// reducer: the owner or an authorized worker may call it, and the worker check reads
/// `work_workers` on every call, so a revoked worker is refused from its next call.
///
/// Registering a schema id again with the same schema is allowed, and replaces its
/// view. A different schema under the same id is refused.
#[spacetimedb::reducer]
pub fn register_schema(
    ctx: &ReducerContext,
    work_id: u64,
    schema_id: String,
    json_schema: String,
    view_manifest: Option<String>,
) -> Result<(), String> {
    // Authorization first: the owner, signed in, or one of the work's workers.
    let work = find_work(ctx, work_id)?;
    rules::can_register_schema(
        caller_signed_in(ctx),
        work.owner == ctx.sender(),
        is_authorized_worker(ctx, work_id, ctx.sender()),
        &schema_id,
        &json_schema,
        view_manifest.as_deref(),
    )?;

    let existing = ctx
        .db
        .work_schemas()
        .work_id()
        .filter(work_id)
        .find(|row| row.schema_id == schema_id);
    match existing {
        Some(row) => {
            rules::can_reregister_schema(&schema_id, &row.json_schema, &json_schema)?;
            ctx.db.work_schemas().work_schema_id().update(WorkSchema {
                view_manifest,
                registered_by: ctx.sender(),
                registered_at: ctx.timestamp,
                ..row
            });
        }
        None => {
            ctx.db.work_schemas().insert(WorkSchema {
                work_schema_id: 0, // assigned by #[auto_inc]
                work_id,
                schema_id,
                json_schema,
                view_manifest,
                registered_by: ctx.sender(),
                registered_at: ctx.timestamp,
            });
        }
    }
    Ok(())
}

/// Add a node at the end of a branch (M17.3): by the branch's owner, as a human, or
/// by a worker its work authorized. `parent` must be the branch's head, None only for
/// a trunk nothing has been appended to, so a stale or backdated append is refused
/// rather than quietly growing a second end. The new node becomes the head.
#[spacetimedb::reducer]
pub fn append_node(
    ctx: &ReducerContext,
    branch_id: u64,
    parent: Option<String>,
    payload_json: String,
) -> Result<(), String> {
    // Authorization first: the branch's owner, signed in, or one of the work's workers.
    let branch = find_branch(ctx, branch_id)?;
    let role = rules::can_append_node(
        caller_signed_in(ctx),
        branch.owner == ctx.sender(),
        is_authorized_worker(ctx, branch.work_id, ctx.sender()),
        branch.head.as_deref(),
        parent.as_deref(),
        &payload_json,
    )?;

    let node = ctx
        .db
        .nodes()
        .try_insert(Node {
            node_id: new_node_id(ctx),
            work_id: branch.work_id,
            parent,
            branch_id,
            author: ctx.sender(),
            role: match role {
                rules::AppendAs::Human => NodeRole::Human,
                rules::AppendAs::Worker => NodeRole::Worker,
            },
            payload_json,
            created_at: ctx.timestamp,
        })
        // Two ids colliding needs the same millisecond and the same 80 random bits.
        .map_err(|_| "That step could not be saved. Try again.".to_string())?;
    ctx.db.branches().branch_id().update(Branch {
        head: Some(node.node_id),
        ..branch
    });
    Ok(())
}

/// Write a typed document on a node (M18.1): by the node's branch owner, signed in,
/// or by a worker its work authorized, as for `append_node`. The node must be its
/// branch's head, so a document never rewrites what an earlier step showed, and the
/// schema id must be registered on the work. The body is size-checked and never
/// parsed.
///
/// A node holds one document per schema id. Writing the same bytes again changes
/// nothing, so a worker may retry; anything else is refused.
#[spacetimedb::reducer]
pub fn put_document(
    ctx: &ReducerContext,
    node_id: String,
    schema_id: String,
    body_json: String,
) -> Result<(), String> {
    // Authorization first: the branch's owner, signed in, or one of the work's workers.
    let node = ctx
        .db
        .nodes()
        .node_id()
        .find(&node_id)
        .ok_or_else(|| rules::NODE_GONE.to_string())?;
    let branch = find_branch(ctx, node.branch_id)?;
    let schema_registered = ctx
        .db
        .work_schemas()
        .work_id()
        .filter(node.work_id)
        .any(|row| row.schema_id == schema_id);
    rules::can_put_document(
        caller_signed_in(ctx),
        branch.owner == ctx.sender(),
        is_authorized_worker(ctx, node.work_id, ctx.sender()),
        branch.head.as_deref() == Some(node_id.as_str()),
        &schema_id,
        schema_registered,
        &body_json,
    )?;

    let existing = ctx
        .db
        .node_documents()
        .node_id()
        .filter(&node_id)
        .find(|doc| doc.schema_id == schema_id);
    if let Some(doc) = existing {
        return rules::can_put_document_again(&schema_id, &doc.body_json, &body_json);
    }
    ctx.db.node_documents().insert(NodeDocument {
        document_id: 0, // assigned by #[auto_inc]
        node_id,
        work_id: node.work_id,
        branch_id: node.branch_id,
        schema_id,
        body_json,
        author: ctx.sender(),
        created_at: ctx.timestamp,
    });
    Ok(())
}

/// Store one chunk of a node's owner-only state (M18.3): its journal, or a
/// checkpoint. An authorized worker only, not even the work's owner. Chunks of a
/// node and kind are written in order from 0, at most 256 KiB each, and never changed:
/// the same bytes again change nothing, so a worker may retry.
#[spacetimedb::reducer]
pub fn put_owner_state(
    ctx: &ReducerContext,
    node_id: String,
    kind: OwnerStateKind,
    seq: u32,
    body: String,
) -> Result<(), String> {
    // Authorization first: one of the work's workers, and nobody else.
    let node = ctx
        .db
        .nodes()
        .node_id()
        .find(&node_id)
        .ok_or_else(|| rules::NODE_GONE.to_string())?;
    let signed_in = caller_signed_in(ctx);
    let is_worker = is_authorized_worker(ctx, node.work_id, ctx.sender());
    let chunks: Vec<OwnerStateChunk> = ctx
        .db
        .owner_state()
        .node_id()
        .filter(&node_id)
        .filter(|chunk| chunk.kind == kind)
        .collect();
    if let Some(stored) = chunks.iter().find(|chunk| chunk.seq == seq) {
        return rules::can_put_owner_state_again(signed_in, is_worker, &stored.body, &body);
    }
    let stored = u32::try_from(chunks.len()).unwrap_or(u32::MAX);
    rules::can_put_owner_state(signed_in, is_worker, seq, stored, &body)?;

    ctx.db.owner_state().insert(OwnerStateChunk {
        chunk_id: 0, // assigned by #[auto_inc]
        work_id: node.work_id,
        node_id,
        branch_id: node.branch_id,
        kind,
        seq,
        body,
        written_by: ctx.sender(),
        written_at: ctx.timestamp,
    });
    Ok(())
}

/// Fork the timeline at a node (M17.4): a new human node, a sibling of `node_id`
/// (its parent is that node's parent), on a new branch owned by the caller and
/// private to them. Nothing on the branch it came from changes.
///
/// The caller must be signed in and able to read the node, and the work's fork
/// policy (M16.4) must allow it: open, and under both daily caps. The work's owner
/// is bound by neither. A node the caller cannot read is refused as one that does
/// not exist.
#[spacetimedb::reducer]
pub fn fork(ctx: &ReducerContext, node_id: String, payload_json: String) -> Result<(), String> {
    // Authorization first. Every fact is gathered without returning early, so a caller
    // who is not signed in is told so whatever id it named.
    let me = ctx.sender();
    let source = ctx.db.nodes().node_id().find(&node_id);
    let found = source.as_ref().and_then(|node| {
        let branch = ctx.db.branches().branch_id().find(node.branch_id)?;
        let work = ctx.db.works().work_id().find(node.work_id)?;
        Some((branch, work))
    });
    let readable = found
        .as_ref()
        .is_some_and(|(branch, work)| caller_reads_branch(ctx, work, branch));
    let is_work_owner = found.as_ref().is_some_and(|(_, work)| work.owner == me);
    // Settings are validated on write, so this cannot fail; if it ever did, forking
    // would read as off.
    let policy = found
        .as_ref()
        .and_then(|(_, work)| rules::fork_policy(&work.settings_json).ok())
        .unwrap_or(rules::ForkPolicy::OFF);
    let today = found
        .as_ref()
        .map(|(_, work)| forks_today(ctx, work.work_id))
        .unwrap_or(rules::ForksToday {
            by_caller: 0,
            on_work: 0,
        });
    rules::can_fork(
        caller_signed_in(ctx),
        readable,
        is_work_owner,
        &policy,
        today,
        &payload_json,
    )?;
    let (Some(source), Some((_, work))) = (source, found) else {
        return Err(rules::NODE_GONE.to_string());
    };

    let new_id = new_node_id(ctx);
    let branch = ctx.db.branches().insert(Branch {
        branch_id: 0, // assigned by #[auto_inc]
        work_id: work.work_id,
        fork_node: Some(new_id.clone()),
        owner: me,
        head: Some(new_id.clone()),
        visibility: BranchVisibility::Private,
        hidden: false,
        created_at: ctx.timestamp,
    });
    ctx.db
        .nodes()
        .try_insert(Node {
            node_id: new_id,
            work_id: work.work_id,
            parent: source.parent,
            branch_id: branch.branch_id,
            author: me,
            role: NodeRole::Human,
            payload_json,
            created_at: ctx.timestamp,
        })
        // The error rolls the branch back with it.
        .map_err(|_| "That fork could not be saved. Try again.".to_string())?;
    Ok(())
}

/// Ask the work's worker for the next step on a branch (M19.2), answering its head.
/// Only the branch's owner takes its turns, as only they append to it as a human.
#[spacetimedb::reducer]
pub fn request_turn(ctx: &ReducerContext, branch_id: u64, text: String) -> Result<(), String> {
    // Authorization first. Every fact is gathered without returning early, so a caller
    // who is not signed in is told so whatever id it named.
    let me = ctx.sender();
    let found = ctx
        .db
        .branches()
        .branch_id()
        .find(branch_id)
        .and_then(|branch| {
            let work = ctx.db.works().work_id().find(branch.work_id)?;
            Some((branch, work))
        });
    let readable = found
        .as_ref()
        .is_some_and(|(branch, work)| caller_reads_branch(ctx, work, branch));
    let is_branch_owner = found.as_ref().is_some_and(|(branch, _)| branch.owner == me);
    let head = found.as_ref().and_then(|(branch, _)| branch.head.clone());
    let turn_waiting = ctx.db.requests().branch_id().filter(branch_id).any(|r| {
        r.requester == me && r.kind == RequestKind::Turn && r.status != RequestStatus::Done
    });
    rules::can_request_turn(
        caller_signed_in(ctx),
        readable,
        is_branch_owner,
        requests_this_hour(ctx),
        head.is_some(),
        turn_waiting,
        &text,
    )?;
    let (Some((branch, _)), Some(node_id)) = (found, head) else {
        return Err(rules::BRANCH_GONE.to_string());
    };

    ctx.db.requests().insert(WorkRequest {
        request_id: 0, // assigned by #[auto_inc]
        work_id: branch.work_id,
        branch_id,
        node_id,
        kind: RequestKind::Turn,
        text,
        status: RequestStatus::Queued,
        requester: me,
        requested_at: ctx.timestamp,
        claimed_by: None,
        claimed_at: None,
    });
    Ok(())
}

/// Ask the work's worker for a new branch grown from a node (M19.2), the request's
/// words in place of that node. It is held to everything `fork` is: the caller reads
/// the node, and the work's fork policy and its caps, which count this request
/// while it waits.
#[spacetimedb::reducer]
pub fn request_fork(ctx: &ReducerContext, node_id: String, text: String) -> Result<(), String> {
    // Authorization first, gathered as `fork` gathers it.
    let me = ctx.sender();
    let source = ctx.db.nodes().node_id().find(&node_id);
    let found = source.as_ref().and_then(|node| {
        let branch = ctx.db.branches().branch_id().find(node.branch_id)?;
        let work = ctx.db.works().work_id().find(node.work_id)?;
        Some((branch, work))
    });
    let readable = found
        .as_ref()
        .is_some_and(|(branch, work)| caller_reads_branch(ctx, work, branch));
    let is_work_owner = found.as_ref().is_some_and(|(_, work)| work.owner == me);
    // Settings are validated on write, so this cannot fail; if it ever did, forking
    // would read as off.
    let policy = found
        .as_ref()
        .and_then(|(_, work)| rules::fork_policy(&work.settings_json).ok())
        .unwrap_or(rules::ForkPolicy::OFF);
    let today = found
        .as_ref()
        .map(|(_, work)| forks_today(ctx, work.work_id))
        .unwrap_or(rules::ForksToday {
            by_caller: 0,
            on_work: 0,
        });
    rules::can_request_fork(
        caller_signed_in(ctx),
        readable,
        is_work_owner,
        &policy,
        today,
        requests_this_hour(ctx),
        &text,
    )?;
    let Some((branch, work)) = found else {
        return Err(rules::NODE_GONE.to_string());
    };

    ctx.db.requests().insert(WorkRequest {
        request_id: 0, // assigned by #[auto_inc]
        work_id: work.work_id,
        branch_id: branch.branch_id,
        node_id,
        kind: RequestKind::Fork,
        text,
        status: RequestStatus::Queued,
        requester: me,
        requested_at: ctx.timestamp,
        claimed_by: None,
        claimed_at: None,
    });
    Ok(())
}

/// Take a request off the queue (M19.3): an authorized worker of its work only. One
/// claim stands at a time, so of two workers racing for a request exactly one holds
/// it: reducers run one transaction at a time, and the second finds it claimed. The
/// claim runs out after `rules::claim_timeout_micros`, unless completed or released.
#[spacetimedb::reducer]
pub fn claim_request(ctx: &ReducerContext, request_id: u64) -> Result<(), String> {
    let me = ctx.sender();
    let request = ctx.db.requests().request_id().find(request_id);
    let is_worker = request
        .as_ref()
        .is_some_and(|r| is_authorized_worker(ctx, r.work_id, me));
    let state = request
        .as_ref()
        .map_or(rules::RequestState::Done, |r| request_state(r, me));
    rules::can_claim_request(caller_signed_in(ctx), is_worker, state)?;
    let Some(request) = request else {
        return Err(rules::NOT_QUEUE_WORKER.to_string());
    };
    if state != rules::RequestState::Queued {
        // The caller's own claim, claimed again by a retry: it stands as it was.
        return Ok(());
    }

    let claimed_at = ctx.timestamp;
    let runs_out = Timestamp::from_micros_since_unix_epoch(
        claimed_at.to_micros_since_unix_epoch() + rules::claim_timeout_micros(),
    );
    ctx.db.requests().request_id().update(WorkRequest {
        status: RequestStatus::Claimed,
        claimed_by: Some(me),
        claimed_at: Some(claimed_at),
        ..request
    });
    ctx.db.claim_expiries().insert(ClaimExpiry {
        scheduled_id: 0, // assigned by #[auto_inc]
        scheduled_at: runs_out.into(),
        request_id,
        claimed_at,
    });
    Ok(())
}

/// Mark a claimed request answered (M19.3): the worker holding the claim only. The
/// claim's worker and time stay on the row, as the record of who answered it.
#[spacetimedb::reducer]
pub fn complete_request(ctx: &ReducerContext, request_id: u64) -> Result<(), String> {
    let request = claimed_request(ctx, request_id)?;
    ctx.db.requests().request_id().update(WorkRequest {
        status: RequestStatus::Done,
        ..request
    });
    Ok(())
}

/// Give a claimed request back to the queue (M19.3): the worker holding the claim only.
#[spacetimedb::reducer]
pub fn release_request(ctx: &ReducerContext, request_id: u64) -> Result<(), String> {
    let request = claimed_request(ctx, request_id)?;
    ctx.db.requests().request_id().update(WorkRequest {
        status: RequestStatus::Queued,
        claimed_by: None,
        claimed_at: None,
        ..request
    });
    Ok(())
}

/// The database's timer, when a claim runs out (M19.3): the request goes back to the
/// queue if that claim still holds it. No client may call it.
#[spacetimedb::reducer]
pub fn release_stale_claim(ctx: &ReducerContext, expiry: ClaimExpiry) -> Result<(), String> {
    if ctx.sender() != ctx.database_identity() {
        rules::require_signed_in(caller_signed_in(ctx))?;
        return Err(rules::NOT_THE_TIMER.to_string());
    }
    let Some(request) = ctx.db.requests().request_id().find(expiry.request_id) else {
        return Ok(()); // purged with its branch since
    };
    let claimed_at = request.claimed_at.map(|t| t.to_micros_since_unix_epoch());
    if request.status == RequestStatus::Claimed
        && rules::claim_has_expired(claimed_at, expiry.claimed_at.to_micros_since_unix_epoch())
    {
        ctx.db.requests().request_id().update(WorkRequest {
            status: RequestStatus::Queued,
            claimed_by: None,
            claimed_at: None,
            ..request
        });
    }
    Ok(())
}

/// Where a request stands, as `caller` sees it.
fn request_state(request: &WorkRequest, caller: Identity) -> rules::RequestState {
    match request.status {
        RequestStatus::Queued => rules::RequestState::Queued,
        RequestStatus::Claimed => rules::RequestState::Claimed {
            by_caller: request.claimed_by == Some(caller),
        },
        RequestStatus::Done => rules::RequestState::Done,
    }
}

/// Shared by `complete_request` and `release_request`: the request, if the caller is
/// an authorized worker of its work holding its claim.
fn claimed_request(ctx: &ReducerContext, request_id: u64) -> Result<WorkRequest, String> {
    let me = ctx.sender();
    let request = ctx.db.requests().request_id().find(request_id);
    let is_worker = request
        .as_ref()
        .is_some_and(|r| is_authorized_worker(ctx, r.work_id, me));
    let state = request
        .as_ref()
        .map_or(rules::RequestState::Done, |r| request_state(r, me));
    rules::can_finish_request(caller_signed_in(ctx), is_worker, state)?;
    request.ok_or_else(|| rules::NOT_QUEUE_WORKER.to_string())
}

/// A worker reports itself online (M19.4), for every work that authorized it. It is
/// expected every `rules::HEARTBEAT_EVERY_SECS`, and shows the work's worker online
/// for `rules::ONLINE_FOR_MICROS` after.
#[spacetimedb::reducer]
pub fn heartbeat(ctx: &ReducerContext) -> Result<(), String> {
    let mut work_ids: Vec<u64> = ctx
        .db
        .work_workers()
        .worker()
        .filter(ctx.sender())
        .map(|row| row.work_id)
        .collect();
    work_ids.sort_unstable();
    work_ids.dedup();
    rules::can_heartbeat(caller_signed_in(ctx), work_ids.len())?;

    let online_until = Timestamp::from_micros_since_unix_epoch(rules::online_until(
        ctx.timestamp.to_micros_since_unix_epoch(),
    ));
    for work_id in work_ids {
        let row = WorkPresence {
            work_id,
            online_until,
        };
        if ctx.db.work_presence().work_id().find(work_id).is_some() {
            ctx.db.work_presence().work_id().update(row);
        } else {
            ctx.db.work_presence().insert(row);
        }
    }
    Ok(())
}

/// Set who reads a branch (M17.5): `Private`, `Shared` with every signed-in reader of
/// its work, or `Public` to anonymous readers too. The branch's owner only, on their
/// own branch. A branch is never more visible than its work, and a hidden one stays
/// hidden whatever this says.
#[spacetimedb::reducer]
pub fn share_branch(
    ctx: &ReducerContext,
    branch_id: u64,
    visibility: BranchVisibility,
) -> Result<(), String> {
    // Authorization first: signed in, then the branch's owner.
    rules::require_signed_in(caller_signed_in(ctx))?;
    let branch = find_branch(ctx, branch_id)?;
    rules::can_share_branch(true, branch.owner == ctx.sender())?;

    ctx.db.branches().branch_id().update(Branch {
        visibility,
        ..branch
    });
    Ok(())
}

/// Hide or unhide a branch of a work (M17.5), the work owner's moderation. A hidden
/// branch is read only by its owner, the work's owner and the work's workers.
#[spacetimedb::reducer]
pub fn hide_branch(ctx: &ReducerContext, branch_id: u64, hidden: bool) -> Result<(), String> {
    // Authorization first: signed in, then the owner of the branch's work.
    rules::require_signed_in(caller_signed_in(ctx))?;
    let branch = find_branch(ctx, branch_id)?;
    rules::can_hide_branch(true, work_owned_by_caller(ctx, branch.work_id))?;

    ctx.db
        .branches()
        .branch_id()
        .update(Branch { hidden, ..branch });
    Ok(())
}

/// Delete a hidden branch and every node on it (M17.5): the timeline's one deletion,
/// which `scripts/append-only.sh` allows here and nowhere else. The work's owner
/// only. Never the trunk, and never a branch another fork grew from, whose first
/// node would then name a parent that is gone.
#[spacetimedb::reducer]
pub fn purge_branch(ctx: &ReducerContext, branch_id: u64) -> Result<(), String> {
    // Authorization first: signed in, then the owner of the branch's work.
    rules::require_signed_in(caller_signed_in(ctx))?;
    let branch = find_branch(ctx, branch_id)?;
    let is_work_owner = work_owned_by_caller(ctx, branch.work_id);
    rules::can_hide_branch(true, is_work_owner)?;
    let target = rules::PurgeTarget {
        is_hidden: branch.hidden,
        is_trunk: branch.fork_node.is_none(),
        has_dependent_forks: forks_grown_from(ctx, &branch),
    };
    rules::can_purge_branch(true, is_work_owner, target)?;

    ctx.db.requests().branch_id().delete(branch_id);
    ctx.db.owner_state().branch_id().delete(branch_id);
    ctx.db.node_documents().branch_id().delete(branch_id);
    ctx.db.nodes().branch_id().delete(branch_id);
    ctx.db.branches().branch_id().delete(branch_id);
    Ok(())
}

/// Is the caller the owner of this work? False for a work that no longer exists.
fn work_owned_by_caller(ctx: &ReducerContext, work_id: u64) -> bool {
    ctx.db
        .works()
        .work_id()
        .find(work_id)
        .is_some_and(|work| work.owner == ctx.sender())
}

/// Did another branch of the work fork from a node on this one? A fork's first node
/// has its parent on the branch it forked from (M17.4).
fn forks_grown_from(ctx: &ReducerContext, branch: &Branch) -> bool {
    ctx.db
        .branches()
        .work_id()
        .filter(branch.work_id)
        .filter(|other| other.branch_id != branch.branch_id)
        .filter_map(|other| other.fork_node)
        .filter_map(|fork_node| ctx.db.nodes().node_id().find(&fork_node)?.parent)
        .any(|parent| {
            ctx.db
                .nodes()
                .node_id()
                .find(&parent)
                .is_some_and(|node| node.branch_id == branch.branch_id)
        })
}

/// The forks made on this work in the fork window, by the caller and by anyone.
/// A fork is a branch with a fork node; the trunk is not one.
fn forks_today(ctx: &ReducerContext, work_id: u64) -> rules::ForksToday {
    let since = ctx.timestamp.to_micros_since_unix_epoch() - rules::FORK_WINDOW_MICROS;
    let recent =
        |b: &Branch| b.fork_node.is_some() && b.created_at.to_micros_since_unix_epoch() > since;
    let on_work = ctx
        .db
        .branches()
        .work_id()
        .filter(work_id)
        .filter(|b| recent(b))
        .count();
    let by_caller = ctx
        .db
        .branches()
        .owner()
        .filter(ctx.sender())
        .filter(|b| b.work_id == work_id && recent(b))
        .count();
    // A fork request is a fork asked for (M19.2), so it counts against the same caps
    // whatever its status: queueing forks is no way round them. Completing one makes
    // no branch here (M19.3), so nothing is counted twice.
    let pending: Vec<WorkRequest> = ctx
        .db
        .requests()
        .work_id()
        .filter(work_id)
        .filter(|r| {
            r.kind == RequestKind::Fork && r.requested_at.to_micros_since_unix_epoch() > since
        })
        .collect();
    let pending_by_caller = pending
        .iter()
        .filter(|r| r.requester == ctx.sender())
        .count();
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    rules::ForksToday {
        by_caller: count(by_caller).saturating_add(count(pending_by_caller)),
        on_work: count(on_work).saturating_add(count(pending.len())),
    }
}

/// How many requests the caller made in the rate limit's window, across every work.
fn requests_this_hour(ctx: &ReducerContext) -> u32 {
    let since = ctx.timestamp.to_micros_since_unix_epoch() - rules::REQUEST_WINDOW_MICROS;
    let recent = ctx
        .db
        .requests()
        .requester()
        .filter(ctx.sender())
        .filter(|r| r.requested_at.to_micros_since_unix_epoch() > since)
        .count();
    u32::try_from(recent).unwrap_or(u32::MAX)
}

/// May the caller read this branch of this work? The reducer's copy of what
/// `visible_branches` decides, from the same two rules.
fn caller_reads_branch(ctx: &ReducerContext, work: &Work, branch: &Branch) -> bool {
    let me = ctx.sender();
    let is_work_owner = work.owner == me;
    let is_worker = is_authorized_worker(ctx, work.work_id, me);
    rules::can_read_work(
        is_work_owner,
        is_worker,
        work.visibility == WorkVisibility::Public,
    ) && rules::can_read_branch(
        caller_signed_in(ctx),
        branch.owner == me,
        is_work_owner,
        is_worker,
        branch.visibility.reach(),
        branch.hidden,
    )
}

/// A ULID for a new node: this transaction's time, and 80 bits from the random
/// generator SpacetimeDB gives a reducer (`ReducerContext::random`).
fn new_node_id(ctx: &ReducerContext) -> String {
    let unix_ms = ctx.timestamp.to_micros_since_unix_epoch().max(0) / 1000;
    ulid::encode(unix_ms as u64, ctx.random::<u128>())
}

fn find_branch(ctx: &ReducerContext, branch_id: u64) -> Result<Branch, String> {
    ctx.db
        .branches()
        .branch_id()
        .find(branch_id)
        .ok_or_else(|| "That branch no longer exists.".to_string())
}

/// Is `identity` an authorized worker of this work, as of this transaction? Never
/// cached: a revocation must hold from the worker's very next call (decision 0005).
fn is_authorized_worker(ctx: &ReducerContext, work_id: u64, identity: Identity) -> bool {
    ctx.db
        .work_workers()
        .work_id()
        .filter(work_id)
        .any(|row| row.worker == identity)
}

/// Shared lookup, with one message whether the work never existed or was removed.
fn find_work(ctx: &ReducerContext, work_id: u64) -> Result<Work, String> {
    ctx.db
        .works()
        .work_id()
        .find(work_id)
        .ok_or_else(|| "That work no longer exists.".to_string())
}

// ---------------------------------------------------------------------------
// Chapter reducers
// ---------------------------------------------------------------------------

/// Add a chapter to a book. Only the book's owner may do so.
///
/// The new chapter lands at the end of the book. Position is assigned by the
/// server rather than accepted from the client: the client cannot see other
/// authors' concurrent inserts, so any position it proposes is a guess, and
/// `reorder_chapters` is the supported way to move one.
#[spacetimedb::reducer]
pub fn create_chapter(
    ctx: &ReducerContext,
    book_id: u64,
    title: String,
    description: String,
    is_optional: bool,
    is_pinned: bool,
) -> Result<(), String> {
    // Authorization first, and signing in is the first half of it (M15.3).
    rules::require_signed_in(caller_signed_in(ctx))?;
    let book = find_book(ctx, book_id)?;
    rules::can_write_chapter(book.owner == ctx.sender(), &title, &description)?;

    let positions: Vec<u32> = ctx
        .db
        .chapters()
        .book_id()
        .filter(book_id)
        .map(|c| c.position)
        .collect();

    ctx.db.chapters().insert(Chapter {
        chapter_id: 0, // assigned by #[auto_inc]
        book_id,
        title: title.trim().to_string(),
        description,
        position: rules::next_position(&positions),
        is_optional,
        is_pinned,
        locale: None,
        created_at: ctx.timestamp,
        updated_at: ctx.timestamp,
    });
    Ok(())
}

/// Edit a chapter's title, description and flags. Position is not editable here
/// — see `reorder_chapters`.
#[spacetimedb::reducer]
pub fn update_chapter(
    ctx: &ReducerContext,
    chapter_id: u64,
    title: String,
    description: String,
    is_optional: bool,
    is_pinned: bool,
) -> Result<(), String> {
    // Authorization first, and signing in is the first half of it (M15.3).
    rules::require_signed_in(caller_signed_in(ctx))?;
    let chapter = find_chapter(ctx, chapter_id)?;
    let book = find_book(ctx, chapter.book_id)?;
    rules::can_write_chapter(book.owner == ctx.sender(), &title, &description)?;

    ctx.db.chapters().chapter_id().update(Chapter {
        title: title.trim().to_string(),
        description,
        is_optional,
        is_pinned,
        updated_at: ctx.timestamp,
        ..chapter
    });
    Ok(())
}

/// Renumber a book's chapters. `ordered_chapter_ids` must be exactly the book's
/// chapters, each once, in the desired order — see `rules::validate_chapter_order`
/// for why the whole ordering is required rather than a single move.
///
/// Validation runs over the entire list before any row is written, so a rejected
/// ordering leaves the book untouched instead of half-renumbered.
#[spacetimedb::reducer]
pub fn reorder_chapters(
    ctx: &ReducerContext,
    book_id: u64,
    ordered_chapter_ids: Vec<u64>,
) -> Result<(), String> {
    // Authorization first, and signing in is the first half of it (M15.3).
    rules::require_signed_in(caller_signed_in(ctx))?;
    let book = find_book(ctx, book_id)?;
    rules::require_owner(book.owner == ctx.sender())?;

    let mut existing: Vec<Chapter> = ctx.db.chapters().book_id().filter(book_id).collect();
    let existing_ids: Vec<u64> = existing.iter().map(|c| c.chapter_id).collect();
    rules::validate_chapter_order(&existing_ids, &ordered_chapter_ids)?;

    for (position, chapter_id) in ordered_chapter_ids.iter().enumerate() {
        // Safe: validate_chapter_order proved every requested id is in `existing`.
        let index = existing
            .iter()
            .position(|c| c.chapter_id == *chapter_id)
            .expect("validated ordering referenced a missing chapter");
        let chapter = existing.swap_remove(index);
        ctx.db.chapters().chapter_id().update(Chapter {
            position: position as u32,
            updated_at: ctx.timestamp,
            ..chapter
        });
    }
    Ok(())
}

fn find_chapter(ctx: &ReducerContext, chapter_id: u64) -> Result<Chapter, String> {
    ctx.db
        .chapters()
        .chapter_id()
        .find(chapter_id)
        .ok_or_else(|| "That chapter no longer exists.".to_string())
}

/// Replace a chapter's prerequisites with `depends_on_chapter_ids`.
///
/// Wholesale replacement rather than add/remove: the author edits a multi-select
/// and submits the whole set, and a cycle is a property of the finished graph,
/// not of any one edge. Checking the complete proposed graph once is both
/// simpler and stricter than checking each edge as it arrives.
///
/// Cycles are rejected here, at write time, not at publish time — an author
/// should be told the moment they draw the loop, while they still remember what
/// they meant.
#[spacetimedb::reducer]
pub fn set_chapter_deps(
    ctx: &ReducerContext,
    chapter_id: u64,
    depends_on_chapter_ids: Vec<u64>,
) -> Result<(), String> {
    // Authorization first, and signing in is the first half of it (M15.3).
    rules::require_signed_in(caller_signed_in(ctx))?;
    let chapter = find_chapter(ctx, chapter_id)?;
    let book = find_book(ctx, chapter.book_id)?;
    rules::require_owner(book.owner == ctx.sender())?;

    let sibling_ids: Vec<u64> = ctx
        .db
        .chapters()
        .book_id()
        .filter(chapter.book_id)
        .map(|c| c.chapter_id)
        .collect();

    // Every edge in the book except this chapter's own, which are being
    // replaced. Scoping to the book keeps the cycle search proportional to the
    // book rather than to the whole platform.
    let other_edges: Vec<rules::DepEdge> = sibling_ids
        .iter()
        .filter(|id| **id != chapter_id)
        .flat_map(|id| {
            ctx.db
                .chapter_deps()
                .chapter_id()
                .filter(*id)
                .map(|d| (d.chapter_id, d.depends_on_chapter_id))
        })
        .collect();

    rules::validate_chapter_deps(
        chapter_id,
        &depends_on_chapter_ids,
        &sibling_ids,
        &other_edges,
    )?;

    // Validation passed, so the replacement below cannot leave a partial graph.
    let stale: Vec<u64> = ctx
        .db
        .chapter_deps()
        .chapter_id()
        .filter(chapter_id)
        .map(|d| d.dep_id)
        .collect();
    for dep_id in stale {
        ctx.db.chapter_deps().dep_id().delete(dep_id);
    }
    for depends_on_chapter_id in depends_on_chapter_ids {
        ctx.db.chapter_deps().insert(ChapterDep {
            dep_id: 0, // assigned by #[auto_inc]
            chapter_id,
            depends_on_chapter_id,
        });
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Block reducers
// ---------------------------------------------------------------------------

/// Add a block to a chapter. Body HTML is sanitized here, on write — the stored
/// string is what every reader renders, so nothing downstream has to remember to
/// clean it again.
///
/// Position is server-assigned (append), for the same reason as `create_chapter`.
#[spacetimedb::reducer]
pub fn create_block(
    ctx: &ReducerContext,
    chapter_id: u64,
    title: String,
    block_type: BlockType,
    body_html: String,
    url: Option<String>,
    is_optional: bool,
) -> Result<(), String> {
    // Authorization first, and signing in is the first half of it (M15.3).
    rules::require_signed_in(caller_signed_in(ctx))?;
    let chapter = find_chapter(ctx, chapter_id)?;
    let book = find_book(ctx, chapter.book_id)?;
    let is_resource_link = block_type == BlockType::ResourceLink;
    rules::can_write_block(
        book.owner == ctx.sender(),
        &title,
        &body_html,
        is_resource_link,
        url.as_deref(),
    )?;

    let positions: Vec<u32> = ctx
        .db
        .knowledge_blocks()
        .chapter_id()
        .filter(chapter_id)
        .map(|b| b.position)
        .collect();

    ctx.db.knowledge_blocks().insert(KnowledgeBlock {
        block_id: 0, // assigned by #[auto_inc]
        chapter_id,
        title: title.trim().to_string(),
        block_type,
        body_html: sanitize::sanitize_html(&body_html),
        url: rules::resolve_block_url(is_resource_link, url),
        position: rules::next_position(&positions),
        is_optional,
        locale: None,
        created_at: ctx.timestamp,
        updated_at: ctx.timestamp,
    });
    Ok(())
}

/// Edit a block. The body is re-sanitized rather than trusted, because the
/// client's copy came from a subscription and could have been altered in transit
/// or by a hostile client.
#[spacetimedb::reducer]
pub fn update_block(
    ctx: &ReducerContext,
    block_id: u64,
    title: String,
    block_type: BlockType,
    body_html: String,
    url: Option<String>,
    is_optional: bool,
) -> Result<(), String> {
    // Authorization first, and signing in is the first half of it (M15.3).
    rules::require_signed_in(caller_signed_in(ctx))?;
    let block = find_block(ctx, block_id)?;
    let chapter = find_chapter(ctx, block.chapter_id)?;
    let book = find_book(ctx, chapter.book_id)?;
    let is_resource_link = block_type == BlockType::ResourceLink;
    rules::can_write_block(
        book.owner == ctx.sender(),
        &title,
        &body_html,
        is_resource_link,
        url.as_deref(),
    )?;

    // Retyping a Quiz into something else leaves its questions with no block that
    // can render them, and its answer key with nothing that can grade against it.
    // Dropping the quiz is the honest reading of the author's edit; keeping it
    // would mean a later retype back to Quiz silently resurrects an old key.
    if block.block_type == BlockType::Quiz && block_type != BlockType::Quiz {
        clear_quiz(ctx, block_id);
    }

    ctx.db.knowledge_blocks().block_id().update(KnowledgeBlock {
        title: title.trim().to_string(),
        block_type,
        body_html: sanitize::sanitize_html(&body_html),
        url: rules::resolve_block_url(is_resource_link, url),
        is_optional,
        updated_at: ctx.timestamp,
        ..block
    });
    Ok(())
}

/// Remove a block and close the gap it leaves in the chapter's ordering.
///
/// Reader progress rows that reference the block are deleted with it. Leaving
/// them would let a deleted block keep counting toward chapter completion, which
/// the unlock engine (M3) would read as progress the reader never made.
#[spacetimedb::reducer]
pub fn delete_block(ctx: &ReducerContext, block_id: u64) -> Result<(), String> {
    // Authorization first, and signing in is the first half of it (M15.3).
    rules::require_signed_in(caller_signed_in(ctx))?;
    let block = find_block(ctx, block_id)?;
    let chapter = find_chapter(ctx, block.chapter_id)?;
    let book = find_book(ctx, chapter.book_id)?;
    rules::require_owner(book.owner == ctx.sender())?;

    let chapter_id = block.chapter_id;
    let removed_position = block.position;
    // Before the block goes, so its quiz rows cannot outlive it. An orphaned
    // answer key is invisible — nothing references it, so nothing reports it.
    clear_quiz(ctx, block_id);
    ctx.db.knowledge_blocks().block_id().delete(block_id);

    // Edges in both directions, or a deleted block leaves a prerequisite nothing
    // can ever satisfy. The unlock engine fails closed on a dangling edge — see
    // `unlock::chapter_state` — so leaving these behind would silently lock a
    // block forever, with nothing on screen to explain why.
    let dep_ids: Vec<u64> = ctx
        .db
        .block_deps()
        .block_id()
        .filter(block_id)
        .chain(ctx.db.block_deps().depends_on_block_id().filter(block_id))
        .map(|d| d.dep_id)
        .collect();
    for dep_id in dep_ids {
        ctx.db.block_deps().dep_id().delete(dep_id);
    }

    for progress in ctx.db.reader_progress().block_id().filter(block_id) {
        ctx.db
            .reader_progress()
            .progress_id()
            .delete(progress.progress_id);
    }
    // Attempts go the same way as progress: a score against a block nobody can
    // open is unreadable history that only grows.
    let attempt_ids: Vec<u64> = ctx
        .db
        .quiz_attempts()
        .block_id()
        .filter(block_id)
        .map(|a| a.attempt_id)
        .collect();
    for attempt_id in attempt_ids {
        let result_ids: Vec<u64> = ctx
            .db
            .quiz_attempt_results()
            .attempt_id()
            .filter(attempt_id)
            .map(|r| r.result_id)
            .collect();
        for result_id in result_ids {
            ctx.db.quiz_attempt_results().result_id().delete(result_id);
        }
        ctx.db.quiz_attempts().attempt_id().delete(attempt_id);
    }

    // Positions stay contiguous so `position` remains a usable sort key and the
    // next append does not reuse a number.
    let after: Vec<KnowledgeBlock> = ctx
        .db
        .knowledge_blocks()
        .chapter_id()
        .filter(chapter_id)
        .filter(|b| b.position > removed_position)
        .collect();
    for b in after {
        ctx.db.knowledge_blocks().block_id().update(KnowledgeBlock {
            position: b.position - 1,
            updated_at: ctx.timestamp,
            ..b
        });
    }
    Ok(())
}

/// Replace a block's prerequisites with `depends_on_block_ids`.
///
/// Wholesale replacement, owner-gated, cycle-checked at write time — the same
/// three decisions `set_chapter_deps` makes, for the same reasons. The eleventh
/// owner-gated reducer, and covered by `auth-reject` like the other ten.
///
/// Candidates are the book's blocks rather than the chapter's: the v0.2 scope
/// allows a block to depend on a block in another chapter, so a chapter-scoped
/// candidate set would refuse something the release promises. Cross-*book* edges
/// stay refused — a book has to be a self-contained graph.
#[spacetimedb::reducer]
pub fn set_block_deps(
    ctx: &ReducerContext,
    block_id: u64,
    depends_on_block_ids: Vec<u64>,
) -> Result<(), String> {
    // Authorization first, and signing in is the first half of it (M15.3).
    rules::require_signed_in(caller_signed_in(ctx))?;
    let block = find_block(ctx, block_id)?;
    let chapter = find_chapter(ctx, block.chapter_id)?;
    let book = find_book(ctx, chapter.book_id)?;
    rules::require_owner(book.owner == ctx.sender())?;

    let book_block_ids = block_ids_in_book(ctx, chapter.book_id);

    // Every block edge in the book except this block's own, which are being
    // replaced. Scoped to the book so the cycle search stays proportional to the
    // book rather than to the whole platform.
    let other_edges: Vec<rules::DepEdge> = book_block_ids
        .iter()
        .filter(|id| **id != block_id)
        .flat_map(|id| {
            ctx.db
                .block_deps()
                .block_id()
                .filter(*id)
                .map(|d| (d.block_id, d.depends_on_block_id))
        })
        .collect();

    rules::validate_block_deps(
        block_id,
        &depends_on_block_ids,
        &book_block_ids,
        &other_edges,
    )?;

    // Validation passed, so the replacement below cannot leave a partial graph.
    let stale: Vec<u64> = ctx
        .db
        .block_deps()
        .block_id()
        .filter(block_id)
        .map(|d| d.dep_id)
        .collect();
    for dep_id in stale {
        ctx.db.block_deps().dep_id().delete(dep_id);
    }
    for depends_on_block_id in depends_on_block_ids {
        ctx.db.block_deps().insert(BlockDep {
            dep_id: 0, // assigned by #[auto_inc]
            block_id,
            depends_on_block_id,
        });
    }
    Ok(())
}

/// Every block in a book, across all its chapters.
///
/// Block prerequisites may cross chapters but not books, so this is exactly the
/// candidate set `set_block_deps` validates against.
fn block_ids_in_book(ctx: &ReducerContext, book_id: u64) -> Vec<u64> {
    ctx.db
        .chapters()
        .book_id()
        .filter(book_id)
        .flat_map(|c| {
            ctx.db
                .knowledge_blocks()
                .chapter_id()
                .filter(c.chapter_id)
                .map(|b| b.block_id)
        })
        .collect()
}

fn find_block(ctx: &ReducerContext, block_id: u64) -> Result<KnowledgeBlock, String> {
    ctx.db
        .knowledge_blocks()
        .block_id()
        .find(block_id)
        .ok_or_else(|| "That block no longer exists.".to_string())
}

// ---------------------------------------------------------------------------
// Quiz authoring
// ---------------------------------------------------------------------------

/// One answer option as the author submits it.
///
/// `is_correct` travels *in* on this struct and never travels back out: it is
/// split off into `quiz_answer_key` on write, and no public table carries it.
#[derive(SpacetimeType, Clone, Debug)]
pub struct QuizOptionInput {
    pub text_html: String,
    pub is_correct: bool,
}

/// One question as the author submits it. Order is the order of the vector.
#[derive(SpacetimeType, Clone, Debug)]
pub struct QuizQuestionInput {
    pub prompt_html: String,
    pub options: Vec<QuizOptionInput>,
}

/// Replace a `Quiz` block's questions, options, answer key and pass threshold.
///
/// Wholesale replacement, like `set_chapter_deps` and for the same reason: the
/// author edits a whole form and submits it, and the properties worth enforcing
/// — "every question has a correct answer", "the threshold is a percentage" —
/// are properties of the finished quiz rather than of any one edit. Validating
/// the complete proposal once is both simpler and stricter than validating each
/// change as it arrives, and it means a rejected quiz leaves the previous one
/// exactly as it was.
///
/// `is_multi_answer` is computed here from the submitted key, never accepted from
/// the client — see `rules::correct_count`.
///
/// Prompt and option text are sanitized on write, exactly like a block body: the
/// stored string is what every reader renders, so nothing downstream has to
/// remember to clean it again.
#[spacetimedb::reducer]
pub fn set_quiz(
    ctx: &ReducerContext,
    block_id: u64,
    pass_threshold: u32,
    questions: Vec<QuizQuestionInput>,
) -> Result<(), String> {
    // Authorization first, and signing in is the first half of it (M15.3).
    rules::require_signed_in(caller_signed_in(ctx))?;
    let block = find_block(ctx, block_id)?;
    let chapter = find_chapter(ctx, block.chapter_id)?;
    let book = find_book(ctx, chapter.book_id)?;

    // A borrowed view of the submission, so the rules module never sees a
    // SpacetimeDB-derived type.
    let proposed: Vec<rules::ProposedQuestion<'_>> = questions
        .iter()
        .map(|q| rules::ProposedQuestion {
            prompt_html: &q.prompt_html,
            options: q
                .options
                .iter()
                .map(|o| rules::ProposedOption {
                    text_html: &o.text_html,
                    is_correct: o.is_correct,
                })
                .collect(),
        })
        .collect();

    rules::can_write_quiz(
        book.owner == ctx.sender(),
        block.block_type == BlockType::Quiz,
        pass_threshold,
        &proposed,
    )?;

    // Validation passed, so nothing below can fail part-way and leave a quiz
    // with half its old questions and half its new ones.
    clear_quiz(ctx, block_id);

    ctx.db.quiz_config().insert(QuizConfig {
        block_id,
        pass_threshold,
    });

    for (position, question) in questions.iter().enumerate() {
        let is_multi_answer = rules::correct_count(&proposed[position].options) > 1;
        let inserted = ctx.db.quiz_questions().insert(QuizQuestion {
            question_id: 0, // assigned by #[auto_inc]
            block_id,
            prompt_html: sanitize::sanitize_html(&question.prompt_html),
            position: position as u32,
            is_multi_answer,
        });

        for (option_position, option) in question.options.iter().enumerate() {
            let stored = ctx.db.quiz_options().insert(QuizOption {
                option_id: 0, // assigned by #[auto_inc]
                question_id: inserted.question_id,
                text_html: sanitize::sanitize_html(&option.text_html),
                position: option_position as u32,
            });
            if option.is_correct {
                ctx.db.quiz_answer_key().insert(QuizAnswerKey {
                    option_id: stored.option_id,
                    question_id: inserted.question_id,
                });
            }
        }
    }
    Ok(())
}

/// Remove every row belonging to a block's quiz, answer key included.
///
/// Written as one function because forgetting any one of the four tables leaves
/// orphans, and an orphaned `quiz_answer_key` row is the worst of them: it would
/// keep marking an option correct that no question can reach any more.
fn clear_quiz(ctx: &ReducerContext, block_id: u64) {
    let question_ids: Vec<u64> = ctx
        .db
        .quiz_questions()
        .block_id()
        .filter(block_id)
        .map(|q| q.question_id)
        .collect();

    for question_id in question_ids {
        let option_ids: Vec<u64> = ctx
            .db
            .quiz_options()
            .question_id()
            .filter(question_id)
            .map(|o| o.option_id)
            .collect();
        for option_id in option_ids {
            ctx.db.quiz_answer_key().option_id().delete(option_id);
            ctx.db.quiz_options().option_id().delete(option_id);
        }
        ctx.db.quiz_questions().question_id().delete(question_id);
    }
    ctx.db.quiz_config().block_id().delete(block_id);
}

// ---------------------------------------------------------------------------
// Reader progress
// ---------------------------------------------------------------------------

/// Mark a block complete for the calling reader.
///
/// Idempotent: a second call is a no-op that returns `Ok`. Completion is the
/// presence of a row, so there is nothing to toggle and a double-click, a retry
/// after a dropped connection, and two tabs racing all converge on the same
/// single row.
///
/// The chapter's unlock state is recomputed *before* the write and the call is
/// refused if the chapter is Blocked. Without that, a client could call this
/// reducer directly for every block in a locked book and unlock it one call at
/// a time — the map is UX, this is the boundary. Since M12 the block's own
/// prerequisites are checked beside the chapter's, not instead of them: two gates
/// that compose, neither able to override the other.
///
/// A `Quiz` block is refused outright: it completes only through `submit_quiz`,
/// with a passing score. This reducer predates `BlockType::Quiz` and would
/// otherwise be a one-call bypass of the entire release.
///
/// Nothing is recomputed *after* the write: chapter state is derived from
/// `reader_progress` rather than stored, so the subscription that carries the
/// new row is the same thing that moves the node on the map.
#[spacetimedb::reducer]
pub fn complete_block(ctx: &ReducerContext, block_id: u64) -> Result<(), String> {
    // Authorization first, and signing in is the first half of it (M15.3).
    rules::require_signed_in(caller_signed_in(ctx))?;
    let reader = ctx.sender();
    let block = find_block(ctx, block_id)?;
    let chapter = find_chapter(ctx, block.chapter_id)?;

    let graph = graph_for_book(ctx, chapter.book_id);
    let progress = progress_for_reader(ctx, reader);
    rules::can_complete_block(
        unlock::chapter_state(&graph, &progress, chapter.chapter_id),
        unlock::block_state(&graph, &progress, block_id),
        block.block_type == BlockType::Quiz,
    )?;

    if progress.has_completed(block_id) {
        return Ok(());
    }
    ctx.db.reader_progress().insert(ReaderProgress {
        progress_id: 0, // assigned by #[auto_inc]
        identity: reader,
        block_id,
        completed_at: ctx.timestamp,
    });
    Ok(())
}

/// One question's selections, as the reader submits them.
///
/// Questions the reader skipped may simply be absent; an absent question is
/// wrong, not an error. See `rules::grade_quiz`.
#[derive(SpacetimeType, Clone, Debug)]
pub struct QuizAnswerInput {
    pub question_id: u64,
    pub selected_option_ids: Vec<u64>,
}

/// Grade a submission and, if it passes, complete the block.
///
/// This is the reducer v0.2 exists for. Everything the client sends is a claim
/// about what it selected; everything about *correctness* is read here, from a
/// table the client cannot subscribe to, and the only thing that travels back is
/// a score. A client that lies about its selections gets an honest grade of the
/// lie.
///
/// Retakes are unlimited and every attempt is recorded. A failing attempt after a
/// passing one does not un-complete the block: completion is the presence of a
/// `reader_progress` row, and taking it away would mean a reader could lose a
/// chapter they had already earned by pressing a button. Best-of scoring is what
/// that amounts to, and it is the deferred retake policy's only v0.2 position.
///
/// A `Quiz` block with no quiz configured is refused rather than treated as an
/// empty pass. `create_block` will happily make one — the author sets the block
/// type before writing the questions — so this state is normal and transient, and
/// the safe reading of "no questions" is "not ready", never "you passed".
#[spacetimedb::reducer]
pub fn submit_quiz(
    ctx: &ReducerContext,
    block_id: u64,
    answers: Vec<QuizAnswerInput>,
) -> Result<(), String> {
    // Authorization first, and signing in is the first half of it (M15.3).
    rules::require_signed_in(caller_signed_in(ctx))?;
    let reader = ctx.sender();
    let block = find_block(ctx, block_id)?;
    if block.block_type != BlockType::Quiz {
        return Err("That block is not a quiz.".to_string());
    }
    let chapter = find_chapter(ctx, block.chapter_id)?;

    // The same gate `complete_block` uses, and for the same reason: a quiz inside
    // a Blocked chapter is a chapter the reader has not reached.
    let graph = graph_for_book(ctx, chapter.book_id);
    let progress = progress_for_reader(ctx, reader);
    rules::require_reachable_chapter(unlock::chapter_state(&graph, &progress, chapter.chapter_id))?;
    // The block's own prerequisites, beside the chapter's rather than instead of
    // them — a quiz sitting behind an unread block is no more submittable than a
    // quiz in a chapter the reader has not reached.
    rules::require_unlocked_block(unlock::block_state(&graph, &progress, block_id))?;

    let grade = grade_answers(ctx, block_id, answers)?;

    let attempt = ctx.db.quiz_attempts().insert(QuizAttempt {
        attempt_id: 0, // assigned by #[auto_inc]
        identity: reader,
        block_id,
        score_percent: grade.score_percent,
        passed: grade.passed,
        submitted_at: ctx.timestamp,
    });
    // One row per question, so the reader can be shown *which* ones were wrong
    // rather than only how many. `insert` returns the row with its assigned id,
    // which is the only way to tie these to the attempt above.
    for result in &grade.results {
        ctx.db.quiz_attempt_results().insert(QuizAttemptResult {
            result_id: 0, // assigned by #[auto_inc]
            attempt_id: attempt.attempt_id,
            question_id: result.question_id,
            is_correct: result.is_correct,
        });
    }

    if grade.passed && !progress.has_completed(block_id) {
        ctx.db.reader_progress().insert(ReaderProgress {
            progress_id: 0, // assigned by #[auto_inc]
            identity: reader,
            block_id,
            completed_at: ctx.timestamp,
        });
    }
    Ok(())
}

/// Grade `answers` against the private answer key for `block_id`. Reads, writes nothing.
///
/// Shared by `submit_quiz`, which records the grade, and `grade_quiz`, which only
/// returns it. A `Quiz` block with no quiz configured is refused rather than treated
/// as an empty pass: the safe reading of "no questions" is "not ready".
fn grade_answers(
    ctx: &ReducerContext,
    block_id: u64,
    answers: Vec<QuizAnswerInput>,
) -> Result<rules::Grade, String> {
    let config = ctx
        .db
        .quiz_config()
        .block_id()
        .find(block_id)
        .ok_or_else(|| "This quiz has not been written yet.".to_string())?;

    let mut key: Vec<rules::QuestionKey> = ctx
        .db
        .quiz_questions()
        .block_id()
        .filter(block_id)
        .map(|question| {
            let option_ids: Vec<u64> = ctx
                .db
                .quiz_options()
                .question_id()
                .filter(question.question_id)
                .map(|o| o.option_id)
                .collect();
            rules::QuestionKey {
                question_id: question.question_id,
                option_ids,
                correct_option_ids: ctx
                    .db
                    .quiz_answer_key()
                    .question_id()
                    .filter(question.question_id)
                    .map(|k| k.option_id)
                    .collect(),
            }
        })
        .collect();
    // Filter order is not a guarantee, and `results` is per-question feedback the
    // reader will read next to the questions as displayed.
    key.sort_by_key(|q| q.question_id);

    let submitted: Vec<rules::SubmittedAnswer> = answers
        .into_iter()
        .map(|a| rules::SubmittedAnswer {
            question_id: a.question_id,
            selected_option_ids: a.selected_option_ids,
        })
        .collect();

    rules::grade_quiz(config.pass_threshold, &key, &submitted)
}

/// One question's verdict, as `grade_quiz` returns it.
#[derive(SpacetimeType, Clone, Debug)]
pub struct QuestionVerdict {
    pub question_id: u64,
    pub is_correct: bool,
}

/// What `grade_quiz` returns: the same verdict `submit_quiz` records, and never the
/// selections or the key.
#[derive(SpacetimeType, Clone, Debug)]
pub struct QuizVerdict {
    pub score_percent: u32,
    pub passed: bool,
    pub results: Vec<QuestionVerdict>,
}

/// Grade a quiz for a reader who is not signed in, and save nothing (M15.3).
///
/// The answer key stays on the server, so grading has to happen here. But a caller
/// who is not signed in writes no row, so this is a procedure that *returns* the
/// verdict instead of a reducer that records it: no `quiz_attempts`, no
/// `quiz_attempt_results`, no `reader_progress`. The reader's browser keeps the result,
/// and it unlocks nothing anyone else sees.
///
/// It grades only quizzes in books the caller may read, by the views' rule, so a book
/// closed to anonymous readers is not a quiz they can probe. A block in such a book
/// is "not found", the same answer as a block that does not exist.
///
/// It does not check the chapter and block gates `submit_quiz` checks. Those are
/// computed from progress, and an anonymous reader's progress is in their own browser,
/// where the server cannot read it. Nothing is recorded, so passing a quiz the reader
/// has not reached gains them nothing the open book did not already show them.
#[spacetimedb::procedure]
pub fn grade_quiz(
    ctx: &mut spacetimedb::ProcedureContext,
    block_id: u64,
    answers: Vec<QuizAnswerInput>,
) -> Result<QuizVerdict, String> {
    let caller = ctx.sender();
    ctx.try_with_tx(|tx| {
        let not_found = || "That block no longer exists.".to_string();
        let block = find_block(tx, block_id)?;
        if block.block_type != BlockType::Quiz {
            return Err("That block is not a quiz.".to_string());
        }
        let chapter = find_chapter(tx, block.chapter_id).map_err(|_| not_found())?;
        let book = find_book(tx, chapter.book_id).map_err(|_| not_found())?;
        let readable = rules::can_read_book(
            tx.db.signed_in().identity().find(caller).is_some(),
            book.owner == caller,
            book.anonymous_access,
            book.status == BookStatus::Published,
        );
        if !readable {
            return Err(not_found());
        }

        let grade = grade_answers(tx, block_id, answers.clone())?;
        Ok(QuizVerdict {
            score_percent: grade.score_percent,
            passed: grade.passed,
            results: grade
                .results
                .iter()
                .map(|r| QuestionVerdict {
                    question_id: r.question_id,
                    is_correct: r.is_correct,
                })
                .collect(),
        })
    })
}

/// Assemble the unlock engine's view of one book.
///
/// Scoped to the book because prerequisites cannot cross books, so this is the
/// smallest snapshot that can answer any question about it.
fn graph_for_book(ctx: &ReducerContext, book_id: u64) -> unlock::Graph {
    let chapters = ctx
        .db
        .chapters()
        .book_id()
        .filter(book_id)
        .map(|c| unlock::ChapterNode {
            chapter_id: c.chapter_id,
            is_optional: c.is_optional,
            is_pinned: c.is_pinned,
            prerequisites: ctx
                .db
                .chapter_deps()
                .chapter_id()
                .filter(c.chapter_id)
                .map(|d| d.depends_on_chapter_id)
                .collect(),
            blocks: ctx
                .db
                .knowledge_blocks()
                .chapter_id()
                .filter(c.chapter_id)
                .map(|b| unlock::BlockNode {
                    block_id: b.block_id,
                    is_optional: b.is_optional,
                    prerequisites: ctx
                        .db
                        .block_deps()
                        .block_id()
                        .filter(b.block_id)
                        .map(|d| d.depends_on_block_id)
                        .collect(),
                })
                .collect(),
        })
        .collect();
    unlock::Graph::new(chapters)
}

/// One reader's completed blocks, across every book.
///
/// Not filtered to the book: block ids are unique platform-wide, so a wider set
/// cannot change an answer, and filtering would cost a second lookup per row.
fn progress_for_reader(ctx: &ReducerContext, reader: Identity) -> unlock::Progress {
    unlock::Progress::from_completed_blocks(
        ctx.db
            .reader_progress()
            .identity()
            .filter(reader)
            .map(|p| p.block_id),
    )
}

// ---------------------------------------------------------------------------
// Reading views (M15.3)
// ---------------------------------------------------------------------------
//
// The book tables are private, so these views are the only way a client reads
// them. Each returns the rows of the books `rules::can_read_book` lets the caller
// read, and nothing else. This is decision 0001's pattern: a private table behind a
// `ViewContext` view. A view reaches rows only through an index, so each one walks
// down from the readable books: book, chapter, block, then what hangs off a block.

fn readable_books(ctx: &ViewContext) -> Vec<Book> {
    let me = ctx.sender();
    let signed_in = ctx.db.signed_in().identity().find(me).is_some();
    let books = ctx.db.books();
    books
        .anonymous_access()
        .filter(true)
        .chain(books.anonymous_access().filter(false))
        .filter(|book| {
            rules::can_read_book(
                signed_in,
                book.owner == me,
                book.anonymous_access,
                book.status == BookStatus::Published,
            )
        })
        .collect()
}

fn readable_chapters(ctx: &ViewContext) -> Vec<Chapter> {
    readable_books(ctx)
        .iter()
        .flat_map(|book| ctx.db.chapters().book_id().filter(book.book_id))
        .collect()
}

fn readable_blocks(ctx: &ViewContext) -> Vec<KnowledgeBlock> {
    readable_chapters(ctx)
        .iter()
        .flat_map(|chapter| {
            ctx.db
                .knowledge_blocks()
                .chapter_id()
                .filter(chapter.chapter_id)
        })
        .collect()
}

fn readable_questions(ctx: &ViewContext) -> Vec<QuizQuestion> {
    readable_blocks(ctx)
        .iter()
        .flat_map(|block| ctx.db.quiz_questions().block_id().filter(block.block_id))
        .collect()
}

#[spacetimedb::view(accessor = visible_books, public)]
fn visible_books(ctx: &ViewContext) -> Vec<Book> {
    readable_books(ctx)
}

#[spacetimedb::view(accessor = visible_chapters, public)]
fn visible_chapters(ctx: &ViewContext) -> Vec<Chapter> {
    readable_chapters(ctx)
}

#[spacetimedb::view(accessor = visible_blocks, public)]
fn visible_blocks(ctx: &ViewContext) -> Vec<KnowledgeBlock> {
    readable_blocks(ctx)
}

#[spacetimedb::view(accessor = visible_chapter_deps, public)]
fn visible_chapter_deps(ctx: &ViewContext) -> Vec<ChapterDep> {
    readable_chapters(ctx)
        .iter()
        .flat_map(|chapter| {
            ctx.db
                .chapter_deps()
                .chapter_id()
                .filter(chapter.chapter_id)
        })
        .collect()
}

#[spacetimedb::view(accessor = visible_block_deps, public)]
fn visible_block_deps(ctx: &ViewContext) -> Vec<BlockDep> {
    readable_blocks(ctx)
        .iter()
        .flat_map(|block| ctx.db.block_deps().block_id().filter(block.block_id))
        .collect()
}

#[spacetimedb::view(accessor = visible_quiz_config, public)]
fn visible_quiz_config(ctx: &ViewContext) -> Vec<QuizConfig> {
    readable_blocks(ctx)
        .iter()
        .filter_map(|block| ctx.db.quiz_config().block_id().find(block.block_id))
        .collect()
}

#[spacetimedb::view(accessor = visible_quiz_questions, public)]
fn visible_quiz_questions(ctx: &ViewContext) -> Vec<QuizQuestion> {
    readable_questions(ctx)
}

#[spacetimedb::view(accessor = visible_quiz_options, public)]
fn visible_quiz_options(ctx: &ViewContext) -> Vec<QuizOption> {
    readable_questions(ctx)
        .iter()
        .flat_map(|question| {
            ctx.db
                .quiz_options()
                .question_id()
                .filter(question.question_id)
        })
        .collect()
}

/// The works this caller may read: every work it owns (M16.2), every work that
/// authorized it as a worker (M16.3), and every public work. Reached through
/// indexes only, as decision 0001 requires of a view.
#[spacetimedb::view(accessor = visible_works, public)]
fn visible_works(ctx: &ViewContext) -> Vec<Work> {
    readable_works(ctx)
}

/// The schemas and views of every work this caller may read (M16.5): a viewer
/// needs them to draw the work's documents.
#[spacetimedb::view(accessor = visible_work_schemas, public)]
fn visible_work_schemas(ctx: &ViewContext) -> Vec<WorkSchema> {
    readable_works(ctx)
        .iter()
        .flat_map(|work| ctx.db.work_schemas().work_id().filter(work.work_id))
        .collect()
}

/// The branches of every work this caller may read, as `rules::can_read_branch`
/// allows (M17.2). Reached through indexes only, as decision 0001 requires.
#[spacetimedb::view(accessor = visible_branches, public)]
fn visible_branches(ctx: &ViewContext) -> Vec<Branch> {
    readable_branches(ctx)
}

/// The nodes of every branch this caller may read (M17.3). A node is read as its
/// branch is: a private fork's nodes reach only those who may read the fork, while
/// the nodes it grew from are read as their own branch allows.
#[spacetimedb::view(accessor = visible_nodes, public)]
fn visible_nodes(ctx: &ViewContext) -> Vec<Node> {
    readable_branches(ctx)
        .iter()
        .flat_map(|branch| ctx.db.nodes().branch_id().filter(branch.branch_id))
        .collect()
}

/// Owner-only state (M18.3, decision 0001): the chunks of every work the caller owns,
/// and of every work that authorized the caller as a worker. Nobody else, whatever
/// the work's or the branch's visibility. Reached through indexes only.
#[spacetimedb::view(accessor = visible_owner_state, public)]
fn visible_owner_state(ctx: &ViewContext) -> Vec<OwnerStateChunk> {
    works_owned_or_worked(ctx)
        .into_iter()
        .flat_map(|work_id| ctx.db.owner_state().work_id().filter(work_id))
        .collect()
}

/// The requests this caller may read (M19.1): every request on a work it owns or
/// was authorized to work for, which is the queue, and every request it made
/// itself, wherever it waits. Nobody else's. Reached through indexes only.
#[spacetimedb::view(accessor = visible_requests, public)]
fn visible_requests(ctx: &ViewContext) -> Vec<WorkRequest> {
    let mut rows: Vec<WorkRequest> = works_owned_or_worked(ctx)
        .into_iter()
        .flat_map(|work_id| ctx.db.requests().work_id().filter(work_id))
        .chain(ctx.db.requests().requester().filter(ctx.sender()))
        .collect();
    // A request the caller made on a work it owns is reached both ways.
    rows.sort_unstable_by_key(|request| request.request_id);
    rows.dedup_by_key(|request| request.request_id);
    rows
}

/// Whether each work this caller may read has a worker online (M19.4). Reached
/// through indexes only.
#[spacetimedb::view(accessor = visible_work_presence, public)]
fn visible_work_presence(ctx: &ViewContext) -> Vec<WorkPresence> {
    readable_works(ctx)
        .iter()
        .filter_map(|work| ctx.db.work_presence().work_id().find(work.work_id))
        .collect()
}

/// The ids of the works this caller owns, and of those whose `work_workers` names
/// it, once each.
fn works_owned_or_worked(ctx: &ViewContext) -> Vec<u64> {
    let me = ctx.sender();
    let mut work_ids: Vec<u64> = ctx
        .db
        .works()
        .owner()
        .filter(me)
        .map(|work| work.work_id)
        .chain(
            ctx.db
                .work_workers()
                .worker()
                .filter(me)
                .map(|row| row.work_id),
        )
        .collect();
    work_ids.sort_unstable();
    work_ids.dedup();
    work_ids
}

/// The documents on every node this caller may read (M18.1): a document is read as
/// its node's branch is, so it reaches exactly those who read the node.
#[spacetimedb::view(accessor = visible_node_documents, public)]
fn visible_node_documents(ctx: &ViewContext) -> Vec<NodeDocument> {
    readable_branches(ctx)
        .iter()
        .flat_map(|branch| ctx.db.node_documents().branch_id().filter(branch.branch_id))
        .collect()
}

fn readable_branches(ctx: &ViewContext) -> Vec<Branch> {
    let me = ctx.sender();
    let signed_in = ctx.db.signed_in().identity().find(me).is_some();
    let worker_of: Vec<u64> = ctx
        .db
        .work_workers()
        .worker()
        .filter(me)
        .map(|row| row.work_id)
        .collect();
    readable_works(ctx)
        .iter()
        .flat_map(|work| {
            let is_work_owner = work.owner == me;
            let is_worker = worker_of.contains(&work.work_id);
            ctx.db
                .branches()
                .work_id()
                .filter(work.work_id)
                .filter(move |branch| {
                    rules::can_read_branch(
                        signed_in,
                        branch.owner == me,
                        is_work_owner,
                        is_worker,
                        branch.visibility.reach(),
                        branch.hidden,
                    )
                })
        })
        .collect()
}

fn readable_works(ctx: &ViewContext) -> Vec<Work> {
    let me = ctx.sender();
    let works = ctx.db.works();
    let worker_of: Vec<u64> = ctx
        .db
        .work_workers()
        .worker()
        .filter(me)
        .map(|row| row.work_id)
        .collect();
    let mut seen = std::collections::BTreeSet::new();
    works
        .owner()
        .filter(me)
        .chain(works.visibility().filter(WorkVisibility::Public))
        .chain(worker_of.iter().filter_map(|id| works.work_id().find(*id)))
        .filter(|work| seen.insert(work.work_id))
        .filter(|work| {
            rules::can_read_work(
                work.owner == me,
                worker_of.contains(&work.work_id),
                work.visibility == WorkVisibility::Public,
            )
        })
        .collect()
}

/// Worker authorizations this caller may read: those of the works it owns, and its
/// own as a worker. A stranger cannot learn which identities write for a work.
#[spacetimedb::view(accessor = visible_work_workers, public)]
fn visible_work_workers(ctx: &ViewContext) -> Vec<WorkWorker> {
    let me = ctx.sender();
    let mut seen = std::collections::BTreeSet::new();
    ctx.db
        .works()
        .owner()
        .filter(me)
        .flat_map(|work| ctx.db.work_workers().work_id().filter(work.work_id))
        .chain(ctx.db.work_workers().worker().filter(me))
        .filter(|row| seen.insert(row.work_worker_id))
        .collect()
}
