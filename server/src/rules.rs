//! Pure domain rules.
//!
//! Nothing in this module touches SpacetimeDB. Reducers gather the facts a rule
//! needs, call in here, and mutate only on `Ok`. That keeps every rejection path
//! testable with `cargo test` and no running database — which matters because the
//! rejection paths, not the happy paths, are the trust boundary.
//!
//! Error strings are written for a human reading a toast.

/// Usernames are lowercase `[a-z0-9_-]`, 3–32 characters, starting with a letter
/// or digit.
///
/// Lowercase-only is deliberate. `username` carries a `#[unique]` constraint on the
/// exact string, so permitting mixed case would let `Ada` and `ada` coexist as
/// distinct users — a well-known impersonation vector. Case-insensitive uniqueness
/// would need a second normalised column and an index to match on; restricting the
/// charset buys the same guarantee for free.
pub const USERNAME_MIN: usize = 3;
pub const USERNAME_MAX: usize = 32;

pub fn validate_username(username: &str) -> Result<(), String> {
    if username.is_empty() {
        return Err("Choose a username.".to_string());
    }
    // Counting chars, not bytes: a multi-byte input should be rejected by the
    // charset rule below with a useful message, not by a confusing length error.
    let len = username.chars().count();
    if len < USERNAME_MIN {
        return Err(format!(
            "Usernames must be at least {USERNAME_MIN} characters."
        ));
    }
    if len > USERNAME_MAX {
        return Err(format!(
            "Usernames can be at most {USERNAME_MAX} characters."
        ));
    }
    if !username
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
    {
        return Err(
            "Usernames can only use lowercase letters, numbers, underscores and hyphens."
                .to_string(),
        );
    }
    let first = username.chars().next().unwrap_or_default();
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return Err("Usernames must start with a letter or number.".to_string());
    }
    Ok(())
}

/// Decides whether an identity may claim `username`.
///
/// The two DB facts are passed in as plain bools so both rejection paths can be
/// tested directly:
/// - `caller_has_username` — this identity already claimed one. Usernames are
///   immutable, so a re-claim is refused rather than treated as a rename.
/// - `username_taken` — some other identity holds it.
pub fn can_claim_username(
    caller_has_username: bool,
    username_taken: bool,
    username: &str,
) -> Result<(), String> {
    validate_username(username)?;
    if caller_has_username {
        return Err("You already have a username, and usernames cannot be changed.".to_string());
    }
    if username_taken {
        return Err(format!("The username \"{username}\" is already taken."));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Signing in (M15.3)
// ---------------------------------------------------------------------------

/// The one refusal every writing reducer gives a caller who is not signed in.
pub const NOT_SIGNED_IN: &str = "Sign in to make changes.";

/// The first check in every writing reducer: a caller who is not signed in, by
/// `signin::is_signed_in`, writes nothing (docs/v0.3-scope.md, the second
/// 2026-11-19 amendment). That covers SpacetimeDB's anonymous tokens, a token from an
/// issuer nobody chose, SpacetimeAuth's anonymous login, and a worker's token (0005).
/// One message for all of them, like `require_owner`, so which check tripped is not
/// told to the caller.
pub fn require_signed_in(signed_in: bool) -> Result<(), String> {
    if signed_in {
        Ok(())
    } else {
        Err(NOT_SIGNED_IN.to_string())
    }
}

// ---------------------------------------------------------------------------
// Books
// ---------------------------------------------------------------------------

pub const TITLE_MAX: usize = 200;
pub const DESCRIPTION_MAX: usize = 4_000;

/// Titles are trimmed by the caller before reaching here; a title that is only
/// whitespace is empty as far as a reader is concerned.
pub fn validate_title(title: &str) -> Result<(), String> {
    if title.trim().is_empty() {
        return Err("Give it a title.".to_string());
    }
    if title.chars().count() > TITLE_MAX {
        return Err(format!("Titles can be at most {TITLE_MAX} characters."));
    }
    Ok(())
}

pub fn validate_description(description: &str) -> Result<(), String> {
    if description.chars().count() > DESCRIPTION_MAX {
        return Err(format!(
            "Descriptions can be at most {DESCRIPTION_MAX} characters."
        ));
    }
    Ok(())
}

/// The authorization half of every author-side reducer.
///
/// Owner is the only writing role in v0.1, so this is deliberately one bool. It
/// exists as a named function rather than an inline `if` so that "did we check
/// authorization?" is greppable, and so the refusal message stays identical
/// across reducers — a message that varies by call site tells an attacker which
/// check they tripped.
pub fn require_owner(is_owner: bool) -> Result<(), String> {
    if is_owner {
        Ok(())
    } else {
        Err("Only the owner of this book can change it.".to_string())
    }
}

/// Pure: may this caller read this book (M15.3)? The reading views apply it.
///
/// A signed-in reader reads every book, as in v0.2. A caller who is not signed in
/// reads only the published books whose owner turned on anonymous access, plus any
/// book it owns. That last clause is for an author whose books predate M15.3, when an
/// anonymous caller could still write: they can no longer change those books, but
/// hiding them from their owner would look like losing them.
pub fn can_read_book(
    signed_in: bool,
    is_owner: bool,
    anonymous_access: bool,
    published: bool,
) -> bool {
    signed_in || is_owner || (anonymous_access && published)
}

/// Owner check first, then inputs. Both halves in the order CLAUDE.md mandates.
pub fn can_write_book(is_owner: bool, title: &str, description: &str) -> Result<(), String> {
    require_owner(is_owner)?;
    validate_title(title)?;
    validate_description(description)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Chapters
// ---------------------------------------------------------------------------

/// Same shape as `can_write_book`: authorization first, then inputs. Chapter
/// ownership is the *book's* ownership — there is no per-chapter role in v0.1.
pub fn can_write_chapter(is_owner: bool, title: &str, description: &str) -> Result<(), String> {
    require_owner(is_owner)?;
    validate_title(title)?;
    validate_description(description)?;
    Ok(())
}

/// Validates a requested chapter ordering against the book's actual chapters.
///
/// `reorder_chapters` takes the full ordering rather than a (chapter, position)
/// pair because positions are only meaningful relative to their siblings: a
/// single-chapter move has to renumber everything after it anyway, and doing
/// that client-side then trusting the result would put ordering outside the
/// trust boundary. Requiring an exact permutation also makes the reducer
/// naturally reject a stale client that is working from a chapter list which has
/// since gained or lost a chapter.
///
/// `existing` is the book's chapter ids in any order; `requested` is the desired
/// order. Both are plain slices so this is testable without a database.
pub fn validate_chapter_order(existing: &[u64], requested: &[u64]) -> Result<(), String> {
    let mut seen: Vec<u64> = Vec::with_capacity(requested.len());
    for id in requested {
        if seen.contains(id) {
            return Err("That ordering lists the same chapter twice.".to_string());
        }
        if !existing.contains(id) {
            return Err("That ordering refers to a chapter from another book.".to_string());
        }
        seen.push(*id);
    }
    if requested.len() != existing.len() {
        return Err("That ordering is missing some of the book's chapters.".to_string());
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Blocks
// ---------------------------------------------------------------------------

pub const BODY_MAX: usize = 200_000;

/// Whether a block's `url` field is required, forbidden, or ignored.
///
/// Passed in as a bool rather than taking `BlockType` so this module stays free
/// of SpacetimeDB-derived types, per CLAUDE.md.
pub fn validate_block_url(is_resource_link: bool, url: Option<&str>) -> Result<(), String> {
    let url = url.map(str::trim).filter(|u| !u.is_empty());
    match (is_resource_link, url) {
        (true, None) => Err("A resource link needs a URL.".to_string()),
        (true, Some(u)) => {
            // Scheme check only. The sanitizer owns URLs inside body HTML; this
            // field is rendered as an href of its own and needs the same rule.
            if u.starts_with("http://") || u.starts_with("https://") {
                Ok(())
            } else {
                Err("Links must start with http:// or https://.".to_string())
            }
        }
        // A reading block with a stray URL is a client bug, not an attack: the
        // reducer drops the value rather than failing an author who cannot see
        // the field.
        (false, _) => Ok(()),
    }
}

/// Body length is checked *before* sanitizing, on the raw input: the limit exists
/// to bound work, and a megabyte of nested tags that sanitizes down to nothing
/// has already cost the parse.
pub fn validate_body(body_html: &str) -> Result<(), String> {
    if body_html.chars().count() > BODY_MAX {
        return Err(format!(
            "Block content can be at most {BODY_MAX} characters."
        ));
    }
    Ok(())
}

/// A `Reading` block has no URL of its own. A stray value is dropped rather than
/// rejected: it is a client bug, not an attack, and the author cannot see the
/// field to fix it — see `validate_block_url`.
pub fn resolve_block_url(is_resource_link: bool, url: Option<String>) -> Option<String> {
    if !is_resource_link {
        return None;
    }
    url.map(|u| u.trim().to_string()).filter(|u| !u.is_empty())
}

/// Authorization first, then inputs — same order as the book and chapter rules.
pub fn can_write_block(
    is_owner: bool,
    title: &str,
    body_html: &str,
    is_resource_link: bool,
    url: Option<&str>,
) -> Result<(), String> {
    require_owner(is_owner)?;
    validate_title(title)?;
    validate_body(body_html)?;
    validate_block_url(is_resource_link, url)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Quizzes
// ---------------------------------------------------------------------------

pub const PROMPT_MAX: usize = 4_000;
pub const OPTION_TEXT_MAX: usize = 1_000;
pub const QUESTIONS_MIN: usize = 1;
pub const QUESTIONS_MAX: usize = 100;
pub const OPTIONS_MIN: usize = 2;
pub const OPTIONS_MAX: usize = 12;
pub const THRESHOLD_MIN: u32 = 1;
pub const THRESHOLD_MAX: u32 = 100;

/// One proposed answer option, borrowed from whatever the reducer was handed.
///
/// Borrowed rather than owned so this module keeps no copy of the author's input
/// and, more importantly, needs no `SpacetimeType` — the reducer's wire structs
/// live in `lib.rs`, and nothing SpacetimeDB-derived crosses into here.
pub struct ProposedOption<'a> {
    pub text_html: &'a str,
    pub is_correct: bool,
}

/// One proposed question with its options, in author order.
pub struct ProposedQuestion<'a> {
    pub prompt_html: &'a str,
    pub options: Vec<ProposedOption<'a>>,
}

/// How many of a question's options are correct.
///
/// Public because it is also what decides `QuizQuestion::is_multi_answer`, and
/// that value must be derived from the key rather than accepted from the author
/// — an author who ticked one box but declared "multi" would ship a checkbox
/// group the reader cannot satisfy.
pub fn correct_count(options: &[ProposedOption<'_>]) -> usize {
    options.iter().filter(|o| o.is_correct).count()
}

/// Validates a whole proposed quiz.
///
/// The whole quiz at once, not question by question, because `set_quiz` replaces
/// it wholesale: a partially valid quiz is not a thing that should ever reach the
/// database, and checking everything before writing anything is what makes the
/// rejection leave the previous quiz untouched.
///
/// Messages name the question by its 1-based position. An author looking at a
/// form with eight questions needs to be told which one, and the ids do not exist
/// yet at validation time.
pub fn validate_quiz(
    pass_threshold: u32,
    questions: &[ProposedQuestion<'_>],
) -> Result<(), String> {
    if !(THRESHOLD_MIN..=THRESHOLD_MAX).contains(&pass_threshold) {
        return Err(format!(
            "The pass mark must be between {THRESHOLD_MIN}% and {THRESHOLD_MAX}%."
        ));
    }
    if questions.len() < QUESTIONS_MIN {
        return Err("A quiz needs at least one question.".to_string());
    }
    if questions.len() > QUESTIONS_MAX {
        return Err(format!(
            "A quiz can have at most {QUESTIONS_MAX} questions."
        ));
    }

    for (index, question) in questions.iter().enumerate() {
        let n = index + 1;
        if question.prompt_html.trim().is_empty() {
            return Err(format!("Question {n} has no text."));
        }
        if question.prompt_html.chars().count() > PROMPT_MAX {
            return Err(format!(
                "Question {n} is too long — questions can be at most {PROMPT_MAX} characters."
            ));
        }
        if question.options.len() < OPTIONS_MIN {
            return Err(format!(
                "Question {n} needs at least {OPTIONS_MIN} answer options."
            ));
        }
        if question.options.len() > OPTIONS_MAX {
            return Err(format!(
                "Question {n} can have at most {OPTIONS_MAX} answer options."
            ));
        }
        for (option_index, option) in question.options.iter().enumerate() {
            if option.text_html.trim().is_empty() {
                return Err(format!(
                    "Option {} of question {n} has no text.",
                    option_index + 1
                ));
            }
            if option.text_html.chars().count() > OPTION_TEXT_MAX {
                return Err(format!(
                    "An option of question {n} is too long — options can be at most {OPTION_TEXT_MAX} characters."
                ));
            }
        }
        if correct_count(&question.options) == 0 {
            return Err(format!("Question {n} has no correct answer marked."));
        }
    }
    Ok(())
}

/// Authorization first, then the block is the right kind, then inputs.
///
/// The block-type check is passed in as a bool for the same reason
/// `validate_block_url` takes one: `BlockType` is a SpacetimeDB-derived type and
/// does not belong in this module. It sits between the two halves deliberately —
/// "that block is not a quiz" is a fact about the target, not about the author's
/// input, and reporting it before the input errors saves an author fixing eight
/// questions attached to the wrong block.
pub fn can_write_quiz(
    is_owner: bool,
    is_quiz_block: bool,
    pass_threshold: u32,
    questions: &[ProposedQuestion<'_>],
) -> Result<(), String> {
    require_owner(is_owner)?;
    if !is_quiz_block {
        return Err("That block is not a quiz.".to_string());
    }
    validate_quiz(pass_threshold, questions)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Ordering
// ---------------------------------------------------------------------------

/// Where a newly created chapter or block lands: at the end.
///
/// Positions are assigned server-side because the client cannot see concurrent
/// inserts, so any position it proposes is a guess. Taking `max + 1` rather than
/// `len` means a gap left by an older bug never causes a collision — two rows
/// sharing a position would make the reader's ordering depend on scan order.
pub fn next_position(existing: &[u32]) -> u32 {
    existing.iter().copied().max().map_or(0, |max| max + 1)
}

// ---------------------------------------------------------------------------
// Chapter dependencies
// ---------------------------------------------------------------------------

/// Re-exported so the reducers and this module's callers keep one vocabulary for
/// an edge. The search itself lives in [`crate::unlock`] — it is the same
/// traversal the reader-facing engine runs, and two copies would be two chances
/// to disagree about what a cycle is.
pub use crate::unlock::{DepEdge, find_cycle};

/// Validates a proposed prerequisite set for one chapter.
///
/// `set_chapter_deps` replaces a chapter's dependencies wholesale, so
/// `other_edges` must be every edge in the book *except* the ones belonging to
/// `chapter_id` — the cycle check runs against the graph as it would be after
/// the write, not as it is now.
///
/// `sibling_ids` is every chapter in the same book. Cross-book prerequisites are
/// refused: a book has to be a self-contained graph, or publishing one book
/// could silently block chapters in another.
pub fn validate_chapter_deps(
    chapter_id: u64,
    requested: &[u64],
    sibling_ids: &[u64],
    other_edges: &[DepEdge],
) -> Result<(), String> {
    let mut seen: Vec<u64> = Vec::with_capacity(requested.len());
    for prereq in requested {
        if *prereq == chapter_id {
            return Err("A chapter cannot depend on itself.".to_string());
        }
        if !sibling_ids.contains(prereq) {
            return Err("A prerequisite must be another chapter in the same book.".to_string());
        }
        if seen.contains(prereq) {
            return Err("That chapter is listed as a prerequisite twice.".to_string());
        }
        seen.push(*prereq);
    }

    let mut edges: Vec<DepEdge> = other_edges.to_vec();
    edges.extend(requested.iter().map(|prereq| (chapter_id, *prereq)));
    if find_cycle(&edges).is_some() {
        return Err(
            "That would create a loop: these chapters would each be waiting on the other."
                .to_string(),
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Block dependencies
// ---------------------------------------------------------------------------

/// Validates a proposed prerequisite set for one block.
///
/// The block-level twin of [`validate_chapter_deps`], down to the order of the
/// checks, because the two are the same rule at two scales and an author who has
/// learned one should not have to learn the other.
///
/// The one difference is `book_block_ids`: a chapter's prerequisites must be
/// chapters of the same book, and a block's must be *blocks* of the same book —
/// which the v0.2 scope says explicitly may live in another chapter. So the
/// candidate set is gathered across the whole book, and anything outside it is
/// refused.
///
/// A block id that does not exist and one that belongs to somebody else's book
/// get the same message, deliberately. Distinguishing them would turn this
/// reducer into an oracle for which block ids exist on the platform, which is the
/// same reason `find_book` reports "no longer exists" to a non-owner.
///
/// `other_edges` must be every block edge in the book *except* the ones belonging
/// to `block_id`, since those are being replaced — the cycle search runs against
/// the graph as it would be after the write.
pub fn validate_block_deps(
    block_id: u64,
    requested: &[u64],
    book_block_ids: &[u64],
    other_edges: &[DepEdge],
) -> Result<(), String> {
    let mut seen: Vec<u64> = Vec::with_capacity(requested.len());
    for prereq in requested {
        if *prereq == block_id {
            return Err("A block cannot depend on itself.".to_string());
        }
        if !book_block_ids.contains(prereq) {
            return Err("A prerequisite must be another block in the same book.".to_string());
        }
        if seen.contains(prereq) {
            return Err("That block is listed as a prerequisite twice.".to_string());
        }
        seen.push(*prereq);
    }

    let mut edges: Vec<DepEdge> = other_edges.to_vec();
    edges.extend(requested.iter().map(|prereq| (block_id, *prereq)));
    if find_cycle(&edges).is_some() {
        return Err(
            "That would create a loop: these blocks would each be waiting on the other."
                .to_string(),
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

/// Whether a reader may touch a chapter's blocks at all, given its unlock state.
///
/// This is the reader-side trust boundary. Without it a client could complete
/// blocks in any order and walk itself through a locked book one reducer call at
/// a time — the map would show the chapter as Blocked while the progress rows
/// said otherwise, and the graph would stop meaning anything.
///
/// `Complete` is allowed through: a chapter finishes when its non-optional
/// blocks are done, so its optional blocks are still there to be read.
///
/// Shared by `complete_block` and `submit_quiz` rather than duplicated, because a
/// second copy is a second chance to forget it — and a quiz that could be
/// submitted inside a Blocked chapter would reopen exactly the door
/// `can_complete_block` was written to shut.
pub fn require_reachable_chapter(state: crate::unlock::ChapterState) -> Result<(), String> {
    match state {
        crate::unlock::ChapterState::Blocked => {
            Err("Finish this chapter's prerequisites first.".to_string())
        }
        _ => Ok(()),
    }
}

/// Whether a reader may touch a block at all, given its own prerequisites.
///
/// The block-scale twin of `require_reachable_chapter`, and called *beside* it
/// rather than instead of it: the two gates compose, and neither may override the
/// other. A chapter the reader has reached does not open a block whose
/// prerequisites are unmet, and a satisfied block prerequisite does not open a
/// block inside a chapter the reader has not reached.
///
/// `Complete` is allowed through so a re-submission or a repeat call stays
/// idempotent rather than erroring — the same reading `require_reachable_chapter`
/// takes of a Complete chapter.
///
/// The message names the block rather than the chapter, because the two are
/// different things for the reader to go and do, and "finish the prerequisites"
/// with no clue which ones is the kind of toast that gets screenshotted.
pub fn require_unlocked_block(state: crate::unlock::BlockState) -> Result<(), String> {
    match state {
        crate::unlock::BlockState::Locked => {
            Err("Finish what this block depends on first.".to_string())
        }
        _ => Ok(()),
    }
}

/// Whether a reader may mark a block complete by asserting they have read it.
///
/// `is_quiz` closes the hole M10.1 opened. A `Quiz` block completes *only* on a
/// passing attempt — [v0.2-scope.md](../../docs/v0.2-scope.md#in-scope) — and
/// `complete_block` is a reducer any client can call with any block id. Without
/// this check the release's entire thesis is bypassed by calling the v0.1 reducer
/// on the v0.2 block type, and the answer key being unreachable would stop
/// mattering because nobody would need it.
///
/// The three checks run coarsest first — chapter, then the block's own
/// prerequisites, then what kind of block it is. Each reply should reveal only
/// what the reader has already earned the right to know: the type of a block
/// inside a chapter they have not reached is not their business yet, and "answer
/// this quiz" is a misleading instruction for a block they cannot open anyway.
pub fn can_complete_block(
    chapter: crate::unlock::ChapterState,
    block: crate::unlock::BlockState,
    is_quiz: bool,
) -> Result<(), String> {
    require_reachable_chapter(chapter)?;
    require_unlocked_block(block)?;
    if is_quiz {
        return Err("Answer this quiz to complete it.".to_string());
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Grading
// ---------------------------------------------------------------------------

/// One question's answer key, as grading needs to see it.
///
/// `option_ids` is every option the question has, not just the correct ones: it
/// is what makes "that option is not part of this question" answerable, and a
/// grader that cannot tell an unknown id from a wrong one would silently accept
/// a submission naming options from somebody else's quiz.
pub struct QuestionKey {
    pub question_id: u64,
    pub option_ids: Vec<u64>,
    pub correct_option_ids: Vec<u64>,
}

/// One question's selections, as the reader submitted them.
pub struct SubmittedAnswer {
    pub question_id: u64,
    pub selected_option_ids: Vec<u64>,
}

/// Per-question outcome, in the order the key lists the questions.
#[derive(Debug, PartialEq, Eq)]
pub struct QuestionResult {
    pub question_id: u64,
    pub is_correct: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Grade {
    pub correct: u32,
    pub total: u32,
    /// Percentage of questions answered fully correctly, rounded **down**.
    pub score_percent: u32,
    pub passed: bool,
    pub results: Vec<QuestionResult>,
}

/// Grade a submission against an answer key.
///
/// Pure — no database, no reducer context — for the same reason the unlock engine
/// is: this is where "earned" is decided, and it has to be testable exhaustively.
///
/// Three decisions worth naming:
///
/// - **A question is correct only if the selected set matches the key exactly.**
///   No partial credit; the v0.2 scope defers it. A multi-answer question with
///   one of two correct options selected is wrong, not half right.
/// - **An unanswered question is wrong, but an unknown one is a rejection.** A
///   reader who skips a question has simply failed it. A submission naming a
///   question or an option that is not part of this quiz is a broken or hostile
///   client, and answering it with a score would be pretending to have graded
///   something.
/// - **`passed` is decided from the number the reader is shown.** `score_percent`
///   floors, and the comparison uses that same floored value rather than exact
///   arithmetic, so "66% ≥ 67%" and "you failed" can never appear together.
pub fn grade_quiz(
    pass_threshold: u32,
    key: &[QuestionKey],
    submitted: &[SubmittedAnswer],
) -> Result<Grade, String> {
    if key.is_empty() {
        // Unreachable through `set_quiz`, which demands at least one question.
        // Guarded anyway because the alternative is a division by zero.
        return Err("This quiz has no questions.".to_string());
    }

    let mut answered: Vec<u64> = Vec::with_capacity(submitted.len());
    for answer in submitted {
        let Some(question) = key.iter().find(|q| q.question_id == answer.question_id) else {
            return Err("That answer is for a question in a different quiz.".to_string());
        };
        if answered.contains(&answer.question_id) {
            return Err("That submission answers the same question twice.".to_string());
        }
        answered.push(answer.question_id);

        let mut seen: Vec<u64> = Vec::with_capacity(answer.selected_option_ids.len());
        for option_id in &answer.selected_option_ids {
            if !question.option_ids.contains(option_id) {
                return Err(
                    "That answer selects an option this question does not have.".to_string()
                );
            }
            if seen.contains(option_id) {
                return Err("That answer selects the same option twice.".to_string());
            }
            seen.push(*option_id);
        }
    }

    let results: Vec<QuestionResult> = key
        .iter()
        .map(|question| {
            let selected: &[u64] = submitted
                .iter()
                .find(|a| a.question_id == question.question_id)
                .map_or(&[], |a| a.selected_option_ids.as_slice());
            // Both sides are duplicate-free by now, so equal length plus
            // containment is set equality.
            let is_correct = selected.len() == question.correct_option_ids.len()
                && selected
                    .iter()
                    .all(|id| question.correct_option_ids.contains(id));
            QuestionResult {
                question_id: question.question_id,
                is_correct,
            }
        })
        .collect();

    let total = key.len() as u32;
    let correct = results.iter().filter(|r| r.is_correct).count() as u32;
    let score_percent = correct * 100 / total;
    Ok(Grade {
        correct,
        total,
        score_percent,
        passed: score_percent >= pass_threshold,
        results,
    })
}

// ---------------------------------------------------------------------------
// Works (M16)
// ---------------------------------------------------------------------------

/// A kind is a label, not a type the core knows: lowercase ASCII letters and
/// digits, with `.`, `_` or `-` inside, starting with a letter or digit, at most
/// this long. Short and plain so it can sit in a URL or a log line unescaped.
pub const KIND_MAX: usize = 64;

/// A work's `settings_json`. Settings are a handful of switches and caps, so this
/// is far below decision 0003's 256 KiB general rule for free text.
pub const SETTINGS_MAX: usize = 16 * 1024;

/// The one refusal a non-owner gets from a work reducer, whatever they sent.
pub const NOT_WORK_OWNER: &str = "Only the owner of this work can change it.";

pub fn require_work_owner(is_owner: bool) -> Result<(), String> {
    if is_owner {
        Ok(())
    } else {
        Err(NOT_WORK_OWNER.to_string())
    }
}

pub fn validate_kind(kind: &str) -> Result<(), String> {
    let well_formed = !kind.is_empty()
        && kind.len() <= KIND_MAX
        && kind.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
        })
        && kind
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    if well_formed {
        Ok(())
    } else {
        Err(format!(
            "A kind is up to {KIND_MAX} lowercase letters, digits, dots, dashes or underscores, \
             starting with a letter or digit, such as \"demo\"."
        ))
    }
}

/// Settings must be a JSON object holding a valid fork policy, if any. The core
/// reads only its `fork` key. Every other key is the work's own and is kept as
/// written.
pub fn validate_settings(settings_json: &str) -> Result<(), String> {
    fork_policy(settings_json).map(|_| ())
}

/// The largest cap a fork policy may set, per user or per work, per day.
pub const FORK_CAP_MAX: u32 = 10_000;

/// Who may fork a work, and how often (M16.4). Read from `settings_json`:
///
/// ```json
/// { "fork": { "mode": "open", "per_user_per_day": 3, "per_day": 100 } }
/// ```
///
/// `mode` is `"open"` or `"off"`. With no `fork` key at all, forking is off: the
/// safe reading of a work whose owner never said. Each cap is optional, and an
/// absent one means the owner set none. (A fork *request* is also held to the core's own
/// per-user rate limit, `REQUEST_RATE_MAX`; a fork made by hand is not.)
/// The caps are enforced by the reducers that fork (M17.4, M19.2), never the client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ForkPolicy {
    pub open: bool,
    pub per_user_per_day: Option<u32>,
    pub per_day: Option<u32>,
}

impl ForkPolicy {
    pub const OFF: ForkPolicy = ForkPolicy {
        open: false,
        per_user_per_day: None,
        per_day: None,
    };
}

/// Pure: parse and validate a work's settings, returning its fork policy.
pub fn fork_policy(settings_json: &str) -> Result<ForkPolicy, String> {
    use serde_json::Value;

    if settings_json.len() > SETTINGS_MAX {
        return Err(format!(
            "Settings can be at most {} KiB.",
            SETTINGS_MAX / 1024
        ));
    }
    let settings = match serde_json::from_str::<Value>(settings_json) {
        Ok(Value::Object(settings)) => settings,
        _ => return Err("Settings must be a JSON object, such as {}.".to_string()),
    };
    let Some(fork) = settings.get("fork") else {
        return Ok(ForkPolicy::OFF);
    };
    let Value::Object(fork) = fork else {
        return Err("The fork policy must be an object, such as {\"mode\": \"off\"}.".to_string());
    };
    // A misspelt cap would otherwise be ignored, and the owner would believe a limit
    // was in force that is not.
    if let Some(unknown) = fork
        .keys()
        .find(|key| !matches!(key.as_str(), "mode" | "per_user_per_day" | "per_day"))
    {
        return Err(format!(
            "The fork policy has no setting called \"{unknown}\". It takes mode, \
             per_user_per_day and per_day."
        ));
    }
    let open = match fork.get("mode").and_then(Value::as_str) {
        Some("open") => true,
        Some("off") => false,
        _ => return Err("The fork policy's mode must be \"open\" or \"off\".".to_string()),
    };
    let cap = |name: &str| -> Result<Option<u32>, String> {
        match fork.get(name) {
            None => Ok(None),
            Some(value) => value
                .as_u64()
                .filter(|n| (1..=u64::from(FORK_CAP_MAX)).contains(n))
                .map(|n| Some(n as u32))
                .ok_or_else(|| {
                    format!(
                        "The fork policy's {name} must be a whole number from 1 to {FORK_CAP_MAX}. \
                         To stop forking, set mode to \"off\"."
                    )
                }),
        }
    };
    let per_user_per_day = cap("per_user_per_day")?;
    let per_day = cap("per_day")?;
    if let (Some(user), Some(day)) = (per_user_per_day, per_day)
        && user > day
    {
        return Err(format!(
            "The fork policy lets one user fork {user} times a day, but the whole work only {day}."
        ));
    }
    Ok(ForkPolicy {
        open,
        per_user_per_day,
        per_day,
    })
}

/// Pure: inputs of `create_work`. The creator is the owner, so there is no owner
/// check to make.
pub fn can_create_work(kind: &str, title: &str, settings_json: &str) -> Result<(), String> {
    validate_kind(kind)?;
    validate_title(title)?;
    validate_settings(settings_json)?;
    Ok(())
}

/// Pure: `update_work`. Authorization first, then inputs.
pub fn can_update_work(is_owner: bool, title: &str, settings_json: &str) -> Result<(), String> {
    require_work_owner(is_owner)?;
    validate_title(title)?;
    validate_settings(settings_json)?;
    Ok(())
}

/// Pure: may this caller read this work? Its owner and its authorized workers may,
/// and anyone may read a public one, signed in or not (docs/v0.3-scope.md:
/// anonymous visitors browse public works).
pub fn can_read_work(is_owner: bool, is_authorized_worker: bool, is_public: bool) -> bool {
    is_owner || is_authorized_worker || is_public
}

/// How far a branch reaches past the people who always read it (M17.2, M17.5): the
/// core's copy of `BranchVisibility`, so these rules take no database types.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BranchReach {
    /// Its owner, the work's owner and the work's workers.
    Private,
    /// Also every signed-in caller who can read the work.
    Shared,
    /// Also anonymous callers who can read the work.
    Public,
}

/// Pure: may a caller who can read a work read one of its branches (M17.2)? The
/// view asks `can_read_work` first, so a branch is never more visible than its work.
///
/// The branch's owner, the work's owner and the work's workers always may. A worker
/// writes the branch's responses, and is the work owner's agent, so a branch hidden
/// from the work owner would not be hidden from anyone who matters; the work owner is
/// also the one who hides and purges branches (M17.5). Anyone else may read a branch
/// that is not hidden, if it is public, or if it is shared and they are signed in
/// (decided 2026-11-25, docs/blocked.md). Hiding wins over both.
pub fn can_read_branch(
    signed_in: bool,
    is_branch_owner: bool,
    is_work_owner: bool,
    is_work_worker: bool,
    reach: BranchReach,
    is_hidden: bool,
) -> bool {
    let reaches = match reach {
        BranchReach::Private => false,
        BranchReach::Shared => signed_in,
        BranchReach::Public => true,
    };
    is_branch_owner || is_work_owner || is_work_worker || (reaches && !is_hidden)
}

/// The refusal from `share_branch` for anyone but the branch's owner.
pub const NOT_BRANCH_OWNER: &str = "Only the owner of this branch can change who reads it.";

/// Pure: `share_branch` (M17.5). The branch's owner, signed in, sets who reads their
/// own branch. Not the work's owner, who hides a branch instead (`can_hide_branch`).
pub fn can_share_branch(signed_in: bool, is_branch_owner: bool) -> Result<(), String> {
    require_signed_in(signed_in)?;
    if !is_branch_owner {
        return Err(NOT_BRANCH_OWNER.to_string());
    }
    Ok(())
}

/// The refusal from `hide_branch` and `purge_branch` for anyone but the work's owner.
pub const NOT_BRANCH_MODERATOR: &str =
    "Only the owner of this work can hide or purge its branches.";

/// Pure: `hide_branch` (M17.5). The work's owner, signed in, hides or unhides any
/// branch of their work. A hidden branch is read only by those who always read it.
pub fn can_hide_branch(signed_in: bool, is_work_owner: bool) -> Result<(), String> {
    require_signed_in(signed_in)?;
    if !is_work_owner {
        return Err(NOT_BRANCH_MODERATOR.to_string());
    }
    Ok(())
}

/// The refusals from `purge_branch` once the caller is the work's owner.
pub const PURGE_NOT_HIDDEN: &str = "Hide this branch before purging it.";
pub const PURGE_TRUNK: &str = "A work's first branch cannot be purged.";
pub const PURGE_HAS_FORKS: &str =
    "Other branches grew from this one. Purge the branches that grew from it first.";

/// What `purge_branch` needs to know about the branch, gathered by the reducer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PurgeTarget {
    pub is_hidden: bool,
    pub is_trunk: bool,
    /// Another branch's fork node has its parent on this branch.
    pub has_dependent_forks: bool,
}

/// Pure: `purge_branch` (M17.5), the timeline's one deletion. The work's owner,
/// signed in, on a branch already hidden. Never the trunk, and never a branch another
/// fork grew from: that fork's first node names a parent on this branch, which would
/// then name nothing.
pub fn can_purge_branch(
    signed_in: bool,
    is_work_owner: bool,
    target: PurgeTarget,
) -> Result<(), String> {
    can_hide_branch(signed_in, is_work_owner)?;
    if target.is_trunk {
        return Err(PURGE_TRUNK.to_string());
    }
    if !target.is_hidden {
        return Err(PURGE_NOT_HIDDEN.to_string());
    }
    if target.has_dependent_forks {
        return Err(PURGE_HAS_FORKS.to_string());
    }
    Ok(())
}

/// The refusal from `append_node` for a signed-in caller who neither owns the branch
/// nor writes for its work.
pub const NOT_BRANCH_WRITER: &str =
    "Only the owner of this branch, or a worker its work authorized, can add to it.";

/// The refusal from `append_node` when the caller is not appending at the head: the
/// branch moved on since the caller last saw it, or it named a node further back.
pub const NOT_AT_HEAD: &str =
    "This branch has moved on since you last saw it. Add to its latest step instead.";

/// Decision 0003's general cap on a free-text argument, for a node's payload.
pub const PAYLOAD_MAX: usize = 256 * 1024;

/// Who a node is written as (M17.3), for the reducer to map onto `NodeRole`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppendAs {
    Human,
    Worker,
}

/// Pure: `append_node` (M17.3). Authorization first: the branch's owner, signed in,
/// or a worker the branch's work authorized. Then the payload's size, and last the
/// head: `parent` must be the branch's head exactly, so a node is only ever added at
/// the end of a line. A fork (M17.4) is how a line gets a second end.
///
/// The signed-in branch owner writes as a human, everyone else allowed as a worker.
/// The payload is not parsed: the core never reads it.
pub fn can_append_node(
    signed_in: bool,
    is_branch_owner: bool,
    is_authorized_worker: bool,
    head: Option<&str>,
    parent: Option<&str>,
    payload_json: &str,
) -> Result<AppendAs, String> {
    let role = if signed_in && is_branch_owner {
        AppendAs::Human
    } else if is_authorized_worker {
        AppendAs::Worker
    } else {
        require_signed_in(signed_in)?;
        return Err(NOT_BRANCH_WRITER.to_string());
    };
    if payload_json.len() > PAYLOAD_MAX {
        return Err(format!("A step can be at most {} KiB.", PAYLOAD_MAX / 1024));
    }
    if parent != head {
        return Err(NOT_AT_HEAD.to_string());
    }
    Ok(role)
}

/// The refusal from `fork` for a node the caller may not read, worded as for one
/// that does not exist, so a refusal never confirms a private node is there.
pub const NODE_GONE: &str = "That step no longer exists.";

/// The refusal from `fork` when the work's owner has not opened it to forks.
pub const FORKS_OFF: &str = "The owner of this work has not opened it to forks.";

/// The window a fork policy's daily caps count over: the last 24 hours, rolling, so
/// a cap never resets at a midnight the reader did not choose.
pub const FORK_WINDOW_MICROS: i64 = 24 * 60 * 60 * 1_000_000;

/// Forks already made in the window, counted by the reducer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ForksToday {
    pub by_caller: u32,
    pub on_work: u32,
}

/// Pure: `fork` (M17.4). Authorization first: a signed-in caller who may read the node
/// (`can_read_work` and `can_read_branch`, which the reducer asks). Then the work's
/// fork policy (M16.4), which binds everyone but the work's owner: forking must be
/// open, and neither daily cap reached. Then the new node's payload.
pub fn can_fork(
    signed_in: bool,
    can_read_node: bool,
    is_work_owner: bool,
    policy: &ForkPolicy,
    today: ForksToday,
    payload_json: &str,
) -> Result<(), String> {
    require_signed_in(signed_in)?;
    if !can_read_node {
        return Err(NODE_GONE.to_string());
    }
    check_fork_policy(is_work_owner, policy, today)?;
    if payload_json.len() > PAYLOAD_MAX {
        return Err(format!("A step can be at most {} KiB.", PAYLOAD_MAX / 1024));
    }
    Ok(())
}

/// Pure: a work's fork policy (M16.4), as `fork` and `request_fork` apply it. It binds
/// everyone but the work's owner: forking must be open, and neither daily cap reached.
fn check_fork_policy(
    is_work_owner: bool,
    policy: &ForkPolicy,
    today: ForksToday,
) -> Result<(), String> {
    if is_work_owner {
        return Ok(());
    }
    if !policy.open {
        return Err(FORKS_OFF.to_string());
    }
    if policy
        .per_user_per_day
        .is_some_and(|cap| today.by_caller >= cap)
    {
        return Err(format!(
            "You have forked this work as often today as its owner allows ({} a day). \
             Try again later.",
            policy.per_user_per_day.unwrap_or_default()
        ));
    }
    if policy.per_day.is_some_and(|cap| today.on_work >= cap) {
        return Err(
            "This work has had as many forks today as its owner allows. Try again later."
                .to_string(),
        );
    }
    Ok(())
}

/// The refusal from a worker reducer, for a signed-in caller who is neither the
/// work's owner nor one of its workers.
pub const NOT_WORK_WRITER: &str =
    "Only the owner of this work, or a worker it authorized, can do that.";

/// Pure: the authorization of every worker reducer (M16.3), which the owner may also
/// call. A worker's token is not signed in (decision 0005), and does not need to be:
/// it writes because the work authorized it, checked against `work_workers` on every
/// call. Anyone else goes through M15.3's rule first, so a caller who is neither
/// signed in nor a worker gets `NOT_SIGNED_IN`, as from every other writing reducer.
pub fn can_write_for_work(
    signed_in: bool,
    is_owner: bool,
    is_authorized_worker: bool,
) -> Result<(), String> {
    if is_authorized_worker {
        return Ok(());
    }
    require_signed_in(signed_in)?;
    if is_owner {
        Ok(())
    } else {
        Err(NOT_WORK_WRITER.to_string())
    }
}

// ---------------------------------------------------------------------------
// Schemas and view manifests (M16.5)
// ---------------------------------------------------------------------------

/// A schema id is a label like a kind (`demo.sheet.v1`), only longer.
pub const SCHEMA_ID_MAX: usize = 128;
/// Decision 0003: a schema's JSON Schema, and a view manifest, are 64 KiB each.
pub const JSON_SCHEMA_MAX: usize = 64 * 1024;
pub const MANIFEST_MAX: usize = 64 * 1024;
pub const MANIFEST_BLOCKS_MAX: usize = 100;
pub const MANIFEST_ITEMS_MAX: usize = 50;
pub const MANIFEST_LABEL_MAX: usize = 200;
pub const MANIFEST_TEXT_MAX: usize = 4_000;
pub const POINTER_MAX: usize = 1_024;

/// Where the app shell can place a view (M20.3).
pub const MANIFEST_SLOTS: &[&str] = &["main", "side", "composer"];

/// One generic display block a view may use (M20.1): the keys it may carry, the keys
/// it must carry, and the keys of which it carries exactly one.
pub struct ManifestBlock {
    pub name: &'static str,
    pub allowed: &'static [&'static str],
    pub required: &'static [&'static str],
    pub one_of: &'static [&'static str],
}

/// The blocks, mirrored by `docs/contracts/integration/view-manifest.schema.json`. A
/// test holds the two to the same names, keys and slots.
pub const MANIFEST_BLOCKS: &[ManifestBlock] = &[
    ManifestBlock {
        name: "heading",
        allowed: &["block", "text", "field"],
        required: &["block"],
        one_of: &["text", "field"],
    },
    ManifestBlock {
        name: "text",
        allowed: &["block", "label", "text", "field"],
        required: &["block"],
        one_of: &["text", "field"],
    },
    ManifestBlock {
        name: "fields",
        allowed: &["block", "label", "items"],
        required: &["block", "items"],
        one_of: &[],
    },
    ManifestBlock {
        name: "list",
        allowed: &["block", "label", "field"],
        required: &["block", "field"],
        one_of: &[],
    },
    ManifestBlock {
        name: "tags",
        allowed: &["block", "label", "field"],
        required: &["block", "field"],
        one_of: &[],
    },
    ManifestBlock {
        name: "track",
        allowed: &["block", "label", "field"],
        required: &["block", "field"],
        one_of: &[],
    },
    ManifestBlock {
        name: "countdown",
        allowed: &["block", "label", "field"],
        required: &["block", "field"],
        one_of: &[],
    },
    ManifestBlock {
        name: "graph",
        allowed: &["block", "label", "nodes", "edges"],
        required: &["block", "nodes", "edges"],
        one_of: &[],
    },
    // Put in v0.3 by the owner on 2026-12-24. The server checks only that the block
    // names a field; which pictures a viewer's client will load is the client's rule
    // (client/src/views/blocks/imageSource.ts), since the server never reads a document.
    ManifestBlock {
        name: "image",
        allowed: &["block", "label", "field"],
        required: &["block", "field"],
        one_of: &[],
    },
];

pub fn validate_schema_id(schema_id: &str) -> Result<(), String> {
    let well_formed = !schema_id.is_empty()
        && schema_id.len() <= SCHEMA_ID_MAX
        && schema_id.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
        })
        && schema_id
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    if well_formed {
        Ok(())
    } else {
        Err(format!(
            "A schema id is up to {SCHEMA_ID_MAX} lowercase letters, digits, dots, dashes or \
             underscores, starting with a letter or digit, such as \"demo.sheet.v1\"."
        ))
    }
}

/// The server checks that a schema is one, and its size, and nothing more. It never
/// checks a document against it: that is the integration's gate, and the client's
/// for display (docs/v0.3-scope.md).
pub fn validate_json_schema(json_schema: &str) -> Result<(), String> {
    if json_schema.len() > JSON_SCHEMA_MAX {
        return Err(format!(
            "A schema can be at most {} KiB.",
            JSON_SCHEMA_MAX / 1024
        ));
    }
    match serde_json::from_str::<serde_json::Value>(json_schema) {
        Ok(serde_json::Value::Object(_) | serde_json::Value::Bool(_)) => Ok(()),
        _ => Err("A schema must be a JSON Schema: a JSON object, or true or false.".to_string()),
    }
}

/// RFC 6901: empty (the whole document), or `/`-separated tokens in which `~` is
/// only ever `~0` or `~1`.
pub fn is_json_pointer(pointer: &str) -> bool {
    if pointer.is_empty() {
        return true;
    }
    if !pointer.starts_with('/') {
        return false;
    }
    let bytes = pointer.as_bytes();
    bytes
        .iter()
        .enumerate()
        .all(|(i, &b)| b != b'~' || matches!(bytes.get(i + 1), Some(b'0' | b'1')))
}

/// Pure: is this a view manifest every viewer's client can interpret? Checked on
/// write, because every viewer's client runs it (docs/v0.3-scope.md).
pub fn validate_view_manifest(manifest: &str) -> Result<(), String> {
    use serde_json::Value;

    if manifest.len() > MANIFEST_MAX {
        return Err(format!(
            "A view can be at most {} KiB.",
            MANIFEST_MAX / 1024
        ));
    }
    let Ok(Value::Object(top)) = serde_json::from_str::<Value>(manifest) else {
        return Err("A view must be a JSON object.".to_string());
    };
    if let Some(unknown) = top
        .keys()
        .find(|key| !matches!(key.as_str(), "version" | "slot" | "blocks"))
    {
        return Err(format!(
            "A view has no setting called \"{unknown}\". It takes version, slot and blocks."
        ));
    }
    if top.get("version") != Some(&Value::from(1)) {
        return Err("This app reads views of version 1. Set \"version\": 1.".to_string());
    }
    let slot = top.get("slot").and_then(Value::as_str);
    if !slot.is_some_and(|slot| MANIFEST_SLOTS.contains(&slot)) {
        return Err(format!(
            "A view's slot must be one of {}.",
            MANIFEST_SLOTS.join(", ")
        ));
    }
    let blocks = match top.get("blocks") {
        Some(Value::Array(blocks)) if !blocks.is_empty() && blocks.len() <= MANIFEST_BLOCKS_MAX => {
            blocks
        }
        _ => {
            return Err(format!(
                "A view's blocks must be a list of 1 to {MANIFEST_BLOCKS_MAX} blocks."
            ));
        }
    };
    for (index, block) in blocks.iter().enumerate() {
        validate_manifest_block(index + 1, block)?;
    }
    Ok(())
}

fn validate_manifest_block(n: usize, block: &serde_json::Value) -> Result<(), String> {
    use serde_json::Value;

    let Value::Object(block) = block else {
        return Err(format!("Block {n} of the view must be a JSON object."));
    };
    let name = block.get("block").and_then(Value::as_str).unwrap_or("");
    let Some(spec) = MANIFEST_BLOCKS.iter().find(|spec| spec.name == name) else {
        let known: Vec<&str> = MANIFEST_BLOCKS.iter().map(|spec| spec.name).collect();
        return Err(format!(
            "Block {n} of the view is \"{name}\", which is not a block this app can draw. \
             The blocks are {}.",
            known.join(", ")
        ));
    };
    let (allowed, required, one_of) = (spec.allowed, spec.required, spec.one_of);
    let at = format!("Block {n} of the view ({name})");
    if let Some(unknown) = block.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(format!(
            "{at} has no setting called \"{unknown}\". It takes {}.",
            allowed[1..].join(", ")
        ));
    }
    if let Some(missing) = required.iter().find(|key| !block.contains_key(**key)) {
        return Err(format!("{at} needs a \"{missing}\"."));
    }
    if !one_of.is_empty()
        && one_of
            .iter()
            .filter(|key| block.contains_key(**key))
            .count()
            != 1
    {
        return Err(format!(
            "{at} needs exactly one of {}.",
            one_of.join(" or ")
        ));
    }
    for (key, value) in block {
        match key.as_str() {
            "block" => {}
            "label" => check_manifest_string(&at, key, value, MANIFEST_LABEL_MAX)?,
            "text" => {
                let max = if name == "heading" {
                    MANIFEST_LABEL_MAX
                } else {
                    MANIFEST_TEXT_MAX
                };
                check_manifest_string(&at, key, value, max)?;
            }
            "field" | "nodes" | "edges" => check_manifest_pointer(&at, key, value)?,
            "items" => {
                let items = match value {
                    Value::Array(items)
                        if !items.is_empty() && items.len() <= MANIFEST_ITEMS_MAX =>
                    {
                        items
                    }
                    _ => {
                        return Err(format!(
                            "{at}'s items must be a list of 1 to {MANIFEST_ITEMS_MAX} items."
                        ));
                    }
                };
                for (i, item) in items.iter().enumerate() {
                    let item_at = format!("{at}, item {}", i + 1);
                    let Value::Object(item) = item else {
                        return Err(format!("{item_at} must be a JSON object."));
                    };
                    if item.len() != 2 || !item.contains_key("label") || !item.contains_key("field")
                    {
                        return Err(format!(
                            "{item_at} must have a label and a field, and nothing else."
                        ));
                    }
                    check_manifest_string(&item_at, "label", &item["label"], MANIFEST_LABEL_MAX)?;
                    check_manifest_pointer(&item_at, "field", &item["field"])?;
                }
            }
            _ => unreachable!("keys were checked against the block's allowed keys"),
        }
    }
    Ok(())
}

fn check_manifest_string(
    at: &str,
    key: &str,
    value: &serde_json::Value,
    max: usize,
) -> Result<(), String> {
    match value.as_str() {
        Some(text) if !text.trim().is_empty() && text.chars().count() <= max => Ok(()),
        _ => Err(format!(
            "{at}'s {key} must be text of 1 to {max} characters."
        )),
    }
}

fn check_manifest_pointer(at: &str, key: &str, value: &serde_json::Value) -> Result<(), String> {
    match value.as_str() {
        Some(pointer) if pointer.len() <= POINTER_MAX && is_json_pointer(pointer) => Ok(()),
        _ => Err(format!(
            "{at}'s {key} must be a JSON Pointer into the document, such as \"/name\"."
        )),
    }
}

/// Pure: `register_schema`. Authorization first (the owner, or an authorized worker,
/// by `can_write_for_work`), then the inputs.
pub fn can_register_schema(
    signed_in: bool,
    is_owner: bool,
    is_authorized_worker: bool,
    schema_id: &str,
    json_schema: &str,
    view_manifest: Option<&str>,
) -> Result<(), String> {
    can_write_for_work(signed_in, is_owner, is_authorized_worker)?;
    validate_schema_id(schema_id)?;
    validate_json_schema(json_schema)?;
    if let Some(manifest) = view_manifest {
        validate_view_manifest(manifest)?;
    }
    Ok(())
}

/// Pure: registering a schema id the work already has. Documents are immutable and
/// tagged with their schema id (M18.1), so a schema id names one schema for good:
/// the same schema again is fine, and a different one is refused. The view is only
/// how documents are drawn, so it may be replaced. JSON is compared as values, so
/// whitespace and key order do not count as a change.
pub fn can_reregister_schema(
    schema_id: &str,
    existing: &str,
    proposed: &str,
) -> Result<(), String> {
    let parse = |text: &str| serde_json::from_str::<serde_json::Value>(text).ok();
    if parse(existing).is_some() && parse(existing) == parse(proposed) {
        Ok(())
    } else {
        Err(format!(
            "\"{schema_id}\" is already registered on this work with a different schema. \
             Register the change under a new schema id, such as \"{schema_id}.v2\"."
        ))
    }
}

/// Decision 0003's cap on a document's `body_json` (M18.1).
pub const DOCUMENT_MAX: usize = 256 * 1024;

/// The refusal from `put_document` for a signed-in caller who neither owns the node's
/// branch nor writes for its work.
pub const NOT_DOCUMENT_WRITER: &str =
    "Only the owner of this branch, or a worker its work authorized, can write its documents.";

/// The refusal from `put_document` on a node that is not its branch's head. A document
/// changes the value every later step sees (M18.2), so one written further back would
/// rewrite history.
pub const DOCUMENT_NOT_AT_HEAD: &str =
    "This step is no longer the latest on its branch. Write documents at the latest step.";

/// Pure: `put_document` (M18.1). Authorization first, as for `can_append_node`: the
/// branch's owner, signed in, or a worker the work authorized. Then the body's size,
/// then that the node is its branch's head, then that the schema id is registered on
/// the work. The body is measured and never parsed.
pub fn can_put_document(
    signed_in: bool,
    is_branch_owner: bool,
    is_authorized_worker: bool,
    is_head: bool,
    schema_id: &str,
    schema_registered: bool,
    body_json: &str,
) -> Result<(), String> {
    if !(signed_in && is_branch_owner || is_authorized_worker) {
        require_signed_in(signed_in)?;
        return Err(NOT_DOCUMENT_WRITER.to_string());
    }
    if body_json.len() > DOCUMENT_MAX {
        return Err(format!(
            "A document can be at most {} KiB.",
            DOCUMENT_MAX / 1024
        ));
    }
    if !is_head {
        return Err(DOCUMENT_NOT_AT_HEAD.to_string());
    }
    if !schema_registered {
        return Err(format!(
            "\"{schema_id}\" is not a schema registered on this work. Register it first."
        ));
    }
    Ok(())
}

/// Pure: a second `put_document` for a node and schema id that already have one. A
/// document is never changed once written, so only the same bytes again are accepted,
/// which lets a worker retry a call whose answer it lost. Compared as bytes, because
/// the core never parses a body.
pub fn can_put_document_again(
    schema_id: &str,
    existing: &str,
    proposed: &str,
) -> Result<(), String> {
    if existing == proposed {
        Ok(())
    } else {
        Err(format!(
            "This step already has a \"{schema_id}\" document, and a document is never changed. \
             Write the new value at the next step."
        ))
    }
}

/// Decision 0003's cap on one chunk of owner-only state (M18.3). The worker splits a
/// larger journal or checkpoint across chunks.
pub const OWNER_CHUNK_MAX: usize = 256 * 1024;

/// The refusal from `put_owner_state` for a signed-in caller who is not one of the
/// work's workers. The work's owner included: owner-only state is the worker's backup
/// of the work, read by the owner and written by the worker alone.
pub const NOT_OWNER_STATE_WRITER: &str =
    "Only a worker this work authorized can write its owner-only state.";

/// Pure: `put_owner_state` (M18.3), for a chunk that is not yet stored. Authorization
/// first: an authorized worker, and nobody else. Then the chunk's size, then its place:
/// chunks are written in order, so `seq` must be the next one (`stored` is how many
/// chunks of this kind the node already has), and a reader joining them never meets a
/// gap.
pub fn can_put_owner_state(
    signed_in: bool,
    is_authorized_worker: bool,
    seq: u32,
    stored: u32,
    body: &str,
) -> Result<(), String> {
    if !is_authorized_worker {
        require_signed_in(signed_in)?;
        return Err(NOT_OWNER_STATE_WRITER.to_string());
    }
    if body.len() > OWNER_CHUNK_MAX {
        return Err(format!(
            "A chunk can be at most {} KiB. Split it across more chunks.",
            OWNER_CHUNK_MAX / 1024
        ));
    }
    if seq != stored {
        return Err(format!(
            "Chunks are written in order, and the next one for this step is {stored}."
        ));
    }
    Ok(())
}

/// Pure: a second `put_owner_state` for a chunk already stored. As with a document, a
/// chunk is never changed, and only the same bytes again are accepted, so a worker can
/// retry. Authorization is the same as for a new chunk, and comes first.
pub fn can_put_owner_state_again(
    signed_in: bool,
    is_authorized_worker: bool,
    existing: &str,
    proposed: &str,
) -> Result<(), String> {
    if !is_authorized_worker {
        require_signed_in(signed_in)?;
        return Err(NOT_OWNER_STATE_WRITER.to_string());
    }
    if existing == proposed {
        Ok(())
    } else {
        Err("This chunk is already stored, and a chunk is never changed.".to_string())
    }
}

// ---------------------------------------------------------------------------
// The request queue (M19.2)
// ---------------------------------------------------------------------------

/// Decision 0003's general cap on a free-text argument, for a request's words.
pub const REQUEST_TEXT_MAX: usize = 256 * 1024;

/// How many requests one caller may make within `REQUEST_WINDOW_MICROS`, across
/// every work. This is the core's own per-user rate limit. Unlike a fork policy's
/// caps, it binds the work's owner too: it protects the workers, which run on their
/// owners' machines, and not a policy any owner chose.
pub const REQUEST_RATE_MAX: u32 = 60;

/// The window `REQUEST_RATE_MAX` counts over: the last hour, rolling.
pub const REQUEST_WINDOW_MICROS: i64 = 60 * 60 * 1_000_000;

/// The refusal for a branch the caller may not read, worded as for one that does not
/// exist (as `find_branch` words it), so a refusal never confirms a private branch.
pub const BRANCH_GONE: &str = "That branch no longer exists.";

/// The refusal from `request_turn` for a reader who can read the branch but does not
/// own it. A branch is its owner's line (M17.3), so a turn of their own is a fork.
pub const NOT_TURN_TAKER: &str =
    "Only the owner of this branch can take its next turn. Fork it to take a turn of your own.";

/// The refusal from `request_turn` on a branch with no step yet: a turn answers the
/// latest step, and a work's first one is its worker's.
pub const BRANCH_EMPTY: &str = "This branch has no steps yet, so there is nothing to answer.";

/// The refusal from `request_turn` while the caller's last turn on the branch is
/// still queued or claimed. Its answer will move the head, so a second turn asked
/// now would answer a step that is about to be out of date.
pub const TURN_WAITING: &str =
    "Your last turn on this branch is still waiting. Ask again once it is answered.";

/// Pure: the per-user rate limit, given the caller's requests in the window.
fn check_request_rate(recent_requests: u32) -> Result<(), String> {
    if recent_requests >= REQUEST_RATE_MAX {
        return Err(format!(
            "You have made {REQUEST_RATE_MAX} requests in the last hour, the most anyone can. \
             Try again later."
        ));
    }
    Ok(())
}

/// Pure: a request's words are not empty, and within decision 0003's cap.
fn check_request_text(text: &str) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("Write something to send.".to_string());
    }
    if text.len() > REQUEST_TEXT_MAX {
        return Err(format!(
            "A request can be at most {} KiB.",
            REQUEST_TEXT_MAX / 1024
        ));
    }
    Ok(())
}

/// Pure: `request_turn` (M19.2). Authorization first: a signed-in caller who reads the
/// branch and owns it, as `append_node` asks of a human. Then the rate limit. Then
/// the branch's state: a step to answer, and no turn of the caller's already
/// waiting there. Then the words.
pub fn can_request_turn(
    signed_in: bool,
    can_read_branch: bool,
    is_branch_owner: bool,
    recent_requests: u32,
    has_head: bool,
    turn_waiting: bool,
    text: &str,
) -> Result<(), String> {
    require_signed_in(signed_in)?;
    if !can_read_branch {
        return Err(BRANCH_GONE.to_string());
    }
    if !is_branch_owner {
        return Err(NOT_TURN_TAKER.to_string());
    }
    check_request_rate(recent_requests)?;
    if !has_head {
        return Err(BRANCH_EMPTY.to_string());
    }
    if turn_waiting {
        return Err(TURN_WAITING.to_string());
    }
    check_request_text(text)
}

/// Pure: `request_fork` (M19.2). It is held to everything `fork` is, so a fork asked of
/// a worker is no easier than one made by hand. Authorization first: a signed-in
/// caller who may read the node. Then the work's fork policy, which binds everyone
/// but the work's owner, with the fork requests still waiting counted in `today`.
/// Then the rate limit, and the words.
pub fn can_request_fork(
    signed_in: bool,
    can_read_node: bool,
    is_work_owner: bool,
    policy: &ForkPolicy,
    today: ForksToday,
    recent_requests: u32,
    text: &str,
) -> Result<(), String> {
    require_signed_in(signed_in)?;
    if !can_read_node {
        return Err(NODE_GONE.to_string());
    }
    check_fork_policy(is_work_owner, policy, today)?;
    check_request_rate(recent_requests)?;
    check_request_text(text)
}

// ---------------------------------------------------------------------------
// Claiming requests (M19.3)
// ---------------------------------------------------------------------------

/// How long a claim lasts before it is released, in seconds, when the build sets
/// nothing: long enough for a worker on its owner's machine to answer, short enough
/// that a worker that died does not hold a request for long.
pub const CLAIM_TIMEOUT_SECS_DEFAULT: i64 = 10 * 60;

/// How long a claim lasts, fixed when the module is built. `BOC_CLAIM_TIMEOUT_SECS`
/// sets it, and the hosted build sets nothing. The gate's e2e stack sets a short one
/// (`client/playwright.config.ts`), so a test can watch a stale claim be released.
pub fn claim_timeout_micros() -> i64 {
    claim_timeout_secs(option_env!("BOC_CLAIM_TIMEOUT_SECS")) * 1_000_000
}

/// Pure: the timeout a build setting asks for. A setting that is not a positive
/// whole number of seconds reads as unset, rather than as a claim that never lasts.
fn claim_timeout_secs(setting: Option<&str>) -> i64 {
    setting
        .and_then(|secs| secs.trim().parse::<i64>().ok())
        .filter(|secs| *secs > 0)
        .unwrap_or(CLAIM_TIMEOUT_SECS_DEFAULT)
}

/// Where a request stands, as seen by the worker calling (the reducer maps
/// `RequestStatus` and `claimed_by` onto it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestState {
    Queued,
    Claimed { by_caller: bool },
    Done,
}

/// The refusal from the claiming reducers for anyone but an authorized worker of the
/// request's work, and for a request that does not exist, so a refusal never
/// confirms that someone else's request is there.
pub const NOT_QUEUE_WORKER: &str = "Only a worker this work authorized can take its requests.";

/// The refusal from the claiming reducers for a request already answered.
pub const REQUEST_DONE: &str = "This request has already been answered.";

/// The refusal for a request another worker holds the claim on.
pub const REQUEST_TAKEN: &str = "Another worker has already claimed this request.";

/// The refusal from `complete_request` and `release_request` for a request nobody
/// holds: never claimed, released, or claimed until the claim ran out.
pub const REQUEST_NOT_CLAIMED: &str =
    "Claim this request first. If you had claimed it, your claim ran out.";

/// Pure: only an authorized worker of the request's work. Anyone else goes through
/// M15.3's rule first, as from every worker reducer.
fn require_queue_worker(signed_in: bool, is_worker: bool) -> Result<(), String> {
    if !is_worker {
        require_signed_in(signed_in)?;
        return Err(NOT_QUEUE_WORKER.to_string());
    }
    Ok(())
}

/// Pure: `claim_request` (M19.3). Authorization first, then the request's state: a
/// queued request can be claimed, and one claim stands at a time. The claim the
/// caller already holds is claimed again as a no-op, so a worker can retry.
pub fn can_claim_request(
    signed_in: bool,
    is_worker: bool,
    state: RequestState,
) -> Result<(), String> {
    require_queue_worker(signed_in, is_worker)?;
    match state {
        RequestState::Queued | RequestState::Claimed { by_caller: true } => Ok(()),
        RequestState::Claimed { by_caller: false } => Err(REQUEST_TAKEN.to_string()),
        RequestState::Done => Err(REQUEST_DONE.to_string()),
    }
}

/// Pure: `complete_request` and `release_request` (M19.3), which only the worker
/// holding the claim may call.
pub fn can_finish_request(
    signed_in: bool,
    is_worker: bool,
    state: RequestState,
) -> Result<(), String> {
    require_queue_worker(signed_in, is_worker)?;
    match state {
        RequestState::Claimed { by_caller: true } => Ok(()),
        RequestState::Claimed { by_caller: false } => Err(REQUEST_TAKEN.to_string()),
        RequestState::Queued => Err(REQUEST_NOT_CLAIMED.to_string()),
        RequestState::Done => Err(REQUEST_DONE.to_string()),
    }
}

/// Pure: does a claim's expiry still apply? Only to the claim it was set for. A
/// request completed, released, or claimed again since has a different `claimed_at`
/// (or none), and its old expiry passes over it.
pub fn claim_has_expired(claimed_at_now: Option<i64>, expiry_set_for: i64) -> bool {
    claimed_at_now == Some(expiry_set_for)
}

/// The refusal from `release_stale_claim` for any caller but the database's own
/// timer, after M15.3's rule, so it reads like every other reducer to a reader.
pub const NOT_THE_TIMER: &str = "Only the database's own timer releases a stale claim. A worker releases its own with release_request.";

// ---------------------------------------------------------------------------
// Worker presence (M19.4)
// ---------------------------------------------------------------------------

/// How often a worker is expected to call `heartbeat`, for the integration contract.
/// A worker calls over HTTP and holds no connection (decision 0005), so being online
/// can only be shown by calling, and a worker that stops is offline when it lapses.
pub const HEARTBEAT_EVERY_SECS: i64 = 30;

/// How long a worker reads as online after its last heartbeat: three missed beats.
pub const ONLINE_FOR_MICROS: i64 = 3 * HEARTBEAT_EVERY_SECS * 1_000_000;

/// The refusal from `heartbeat` for a caller no work has authorized.
pub const NOT_A_WORKER: &str = "Only a worker that a work authorized can report itself online.";

/// Pure: `heartbeat` (M19.4). The caller is a worker of at least one work, which is
/// every work it reports itself online for. Anyone else goes through M15.3's rule
/// first, as from every worker reducer.
pub fn can_heartbeat(signed_in: bool, works_authorizing: usize) -> Result<(), String> {
    if works_authorizing == 0 {
        require_signed_in(signed_in)?;
        return Err(NOT_A_WORKER.to_string());
    }
    Ok(())
}

/// Pure: until when a heartbeat made at `now` shows its works' worker online.
pub fn online_until(now_micros: i64) -> i64 {
    now_micros.saturating_add(ONLINE_FOR_MICROS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_authorized_worker_writes_owner_only_state() {
        let ok: Result<(), String> = Ok(());
        // (signed_in, authorized worker) -> verdict
        let cases = [
            ((false, true), ok.clone(), "an authorized worker"),
            ((true, true), ok, "an authorized worker that is signed in"),
            (
                (true, false),
                Err(NOT_OWNER_STATE_WRITER.to_string()),
                "a signed-in caller who is not a worker, the work's owner included",
            ),
            (
                (false, false),
                Err(NOT_SIGNED_IN.to_string()),
                "anyone else, signed out",
            ),
        ];
        for ((signed_in, worker), want, who) in cases {
            assert_eq!(
                can_put_owner_state(signed_in, worker, 0, 0, "x"),
                want,
                "{who}"
            );
            assert_eq!(
                can_put_owner_state_again(signed_in, worker, "x", "x"),
                want,
                "{who}, again"
            );
        }
    }

    #[test]
    fn owner_only_chunks_are_checked_in_order_authorization_size_place() {
        let big = "x".repeat(OWNER_CHUNK_MAX + 1);
        let at_cap = "x".repeat(OWNER_CHUNK_MAX);
        assert_eq!(
            can_put_owner_state(true, false, 5, 0, &big),
            Err(NOT_OWNER_STATE_WRITER.to_string()),
            "a stranger learns nothing about the size or the place"
        );
        assert!(
            can_put_owner_state(false, true, 5, 0, &big)
                .unwrap_err()
                .contains("256 KiB")
        );
        assert_eq!(can_put_owner_state(false, true, 0, 0, &at_cap), Ok(()));
        // (seq, stored) -> accepted
        for ((seq, stored), want, what) in [
            ((0, 0), true, "the first chunk"),
            ((3, 3), true, "the next chunk"),
            ((1, 0), false, "a gap before the first"),
            ((5, 3), false, "a gap later"),
        ] {
            let got = can_put_owner_state(false, true, seq, stored, "x");
            if want {
                assert_eq!(got, Ok(()), "{what}");
            } else {
                assert!(
                    got.unwrap_err()
                        .contains(&format!("next one for this step is {stored}")),
                    "{what}"
                );
            }
        }
    }

    #[test]
    fn a_stored_chunk_is_never_changed() {
        assert_eq!(can_put_owner_state_again(false, true, "a", "a"), Ok(()));
        assert!(
            can_put_owner_state_again(false, true, "a", "b")
                .unwrap_err()
                .contains("never changed")
        );
    }

    #[test]
    fn who_may_write_a_document() {
        let signed_out = Err(NOT_SIGNED_IN.to_string());
        // (signed_in, branch owner, authorized worker) -> verdict
        let cases = [
            ((true, true, false), Ok(()), "the branch owner"),
            ((false, false, true), Ok(()), "an authorized worker"),
            ((true, false, true), Ok(()), "a worker that is signed in"),
            (
                (true, false, false),
                Err(NOT_DOCUMENT_WRITER.to_string()),
                "a signed-in stranger",
            ),
            (
                (false, true, false),
                signed_out.clone(),
                "the branch owner, signed out",
            ),
            ((false, false, false), signed_out, "anyone else, signed out"),
        ];
        for ((signed_in, owner, worker), want, who) in cases {
            assert_eq!(
                can_put_document(signed_in, owner, worker, true, "demo.v1", true, "{}"),
                want,
                "{who}"
            );
        }
    }

    #[test]
    fn a_document_is_checked_in_order_authorization_size_head_schema() {
        let big = "x".repeat(DOCUMENT_MAX + 1);
        let at_cap = "x".repeat(DOCUMENT_MAX);
        // A stranger learns nothing about the size, the head or the schema.
        assert_eq!(
            can_put_document(true, false, false, false, "nope", false, &big),
            Err(NOT_DOCUMENT_WRITER.to_string())
        );
        // Size before head.
        assert!(
            can_put_document(true, true, false, false, "nope", false, &big)
                .unwrap_err()
                .contains("256 KiB")
        );
        // Head before schema.
        assert_eq!(
            can_put_document(true, true, false, false, "nope", false, "{}"),
            Err(DOCUMENT_NOT_AT_HEAD.to_string())
        );
        assert!(
            can_put_document(true, true, false, true, "nope", false, "{}")
                .unwrap_err()
                .contains("\"nope\" is not a schema registered")
        );
        // At the cap exactly is accepted, and the body is never parsed.
        assert_eq!(
            can_put_document(true, true, false, true, "demo.v1", true, &at_cap),
            Ok(())
        );
        assert_eq!(
            can_put_document(true, true, false, true, "demo.v1", true, "not json"),
            Ok(())
        );
    }

    #[test]
    fn a_written_document_is_never_changed() {
        assert_eq!(
            can_put_document_again("s", r#"{"a":1}"#, r#"{"a":1}"#),
            Ok(())
        );
        for (proposed, what) in [
            (r#"{"a":2}"#, "a different value"),
            (r#"{ "a": 1 }"#, "the same value, spelled differently"),
            ("", "nothing"),
        ] {
            assert!(
                can_put_document_again("s", r#"{"a":1}"#, proposed)
                    .unwrap_err()
                    .contains("never changed"),
                "{what}"
            );
        }
    }

    const GOOD_VIEW: &str = r#"{
        "version": 1,
        "slot": "side",
        "blocks": [
            {"block": "heading", "text": "Sheet"},
            {"block": "text", "label": "About", "field": "/about"},
            {"block": "fields", "items": [{"label": "Speed", "field": "/stats/speed"}]},
            {"block": "list", "field": "/items"},
            {"block": "tags", "label": "Tags", "field": "/tags"},
            {"block": "track", "label": "Boxes", "field": "/boxes"},
            {"block": "countdown", "field": "/clock"},
            {"block": "graph", "nodes": "/map/nodes", "edges": "/map/edges"},
            {"block": "image", "label": "Portrait", "field": "/portrait"},
            {"block": "text", "text": "Fixed words, and a pointer to the whole document:"},
            {"block": "text", "field": ""},
            {"block": "list", "field": "/a~1b/c~0d/0"}
        ]
    }"#;

    #[test]
    fn a_view_using_every_block_is_accepted() {
        assert_eq!(validate_view_manifest(GOOD_VIEW), Ok(()));
        for slot in MANIFEST_SLOTS {
            let view = format!(
                r#"{{"version":1,"slot":"{slot}","blocks":[{{"block":"tags","field":"/t"}}]}}"#
            );
            assert_eq!(validate_view_manifest(&view), Ok(()), "{slot}");
        }
    }

    #[test]
    fn a_malformed_view_is_refused() {
        let one = |block: &str| format!(r#"{{"version":1,"slot":"main","blocks":[{block}]}}"#);
        // (manifest, a word the message must contain, why)
        let cases: Vec<(String, &str, &str)> = vec![
            ("[]".into(), "JSON object", "not an object"),
            ("{".into(), "JSON object", "not JSON"),
            (
                one(r#"{"block":"chart","field":"/x"}"#),
                "\"chart\"",
                "an unknown block",
            ),
            (one(r#"{"field":"/x"}"#), "not a block", "no block name"),
            (
                one(r#"{"block":"list","field":"x"}"#),
                "JSON Pointer",
                "a field that is not a pointer",
            ),
            (
                one(r#"{"block":"list","field":"/a~2"}"#),
                "JSON Pointer",
                "a bad escape",
            ),
            (
                one(r#"{"block":"list","field":"/a~"}"#),
                "JSON Pointer",
                "a dangling escape",
            ),
            (
                one(r#"{"block":"list","field":3}"#),
                "JSON Pointer",
                "a field that is a number",
            ),
            (
                one(r#"{"block":"graph","nodes":"/n","edges":"e"}"#),
                "edges",
                "a bad edges pointer",
            ),
            (
                one(r#"{"block":"image"}"#),
                "needs a \"field\"",
                "an image with no field",
            ),
            (
                one(r#"{"block":"image","field":"/p","src":"https://example.com/a.png"}"#),
                "src",
                "an image whose picture is in the view, not the document",
            ),
            (
                one(r#"{"block":"image","field":"portrait"}"#),
                "JSON Pointer",
                "an image field that is not a pointer",
            ),
            (
                one(r#"{"block":"fields","items":[{"label":"A","field":"a"}]}"#),
                "item 1",
                "a bad pointer inside items",
            ),
            (one(r#"{"block":"fields","items":[]}"#), "items", "no items"),
            (
                one(r#"{"block":"fields","items":[{"label":"A","field":"/a","x":1}]}"#),
                "nothing else",
                "an extra key on an item",
            ),
            (
                one(r#"{"block":"list"}"#),
                "needs a \"field\"",
                "a missing field",
            ),
            (
                one(r#"{"block":"heading"}"#),
                "exactly one",
                "a heading with neither",
            ),
            (
                one(r#"{"block":"heading","text":"A","field":"/a"}"#),
                "exactly one",
                "a heading with both",
            ),
            (
                one(r#"{"block":"list","field":"/a","colour":"red"}"#),
                "colour",
                "an unknown key",
            ),
            (
                one(r#"{"block":"list","field":"/a","label":""}"#),
                "label",
                "an empty label",
            ),
            (
                one(&format!(
                    r#"{{"block":"heading","text":"{}"}}"#,
                    "h".repeat(MANIFEST_LABEL_MAX + 1)
                )),
                "1 to 200",
                "a heading that is too long",
            ),
            (
                r#"{"version":1,"slot":"footer","blocks":[]}"#.into(),
                "slot",
                "an unknown slot",
            ),
            (r#"{"version":1,"blocks":[]}"#.into(), "slot", "no slot"),
            (
                r#"{"version":2,"slot":"main","blocks":[]}"#.into(),
                "version 1",
                "a later version",
            ),
            (
                r#"{"slot":"main","blocks":[]}"#.into(),
                "version 1",
                "no version",
            ),
            (
                r#"{"version":1,"slot":"main","blocks":[]}"#.into(),
                "1 to 100",
                "no blocks",
            ),
            (
                r#"{"version":1,"slot":"main","blocks":[],"theme":"x"}"#.into(),
                "theme",
                "an unknown top-level key",
            ),
            (
                format!(
                    r#"{{"version":1,"slot":"main","blocks":[{}]}}"#,
                    vec![r#"{"block":"tags","field":"/t"}"#; MANIFEST_BLOCKS_MAX + 1].join(",")
                ),
                "1 to 100",
                "too many blocks",
            ),
            (
                format!(
                    r#"{{"version":1,"slot":"main","blocks":[],"x":"{}"}}"#,
                    "a".repeat(MANIFEST_MAX)
                ),
                "KiB",
                "an oversized manifest",
            ),
        ];
        for (manifest, word, why) in cases {
            let err = validate_view_manifest(&manifest).unwrap_err();
            assert!(err.contains(word), "{why}: {err:?} should mention {word:?}");
        }
    }

    #[test]
    fn the_contract_file_describes_the_same_view_as_the_validator() {
        // docs/contracts/integration/ is what integrations build against (M21). If it and
        // the validator drift, a manifest written to the contract is refused, or worse,
        // one the contract forbids is accepted and every viewer's client has to cope.
        use serde_json::Value;
        let schema: Value = serde_json::from_str(include_str!(
            "../../docs/contracts/integration/view-manifest.schema.json"
        ))
        .expect("the contract's schema is JSON");
        let strings = |v: &Value| -> Vec<String> {
            let mut out: Vec<String> = v
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|s| s.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            out.sort();
            out
        };
        let sorted = |v: &[&str]| -> Vec<String> {
            let mut out: Vec<String> = v.iter().map(|s| s.to_string()).collect();
            out.sort();
            out
        };

        assert_eq!(
            strings(&schema["properties"]["slot"]["enum"]),
            sorted(MANIFEST_SLOTS)
        );
        assert_eq!(
            schema["properties"]["blocks"]["maxItems"],
            MANIFEST_BLOCKS_MAX
        );

        let defs = &schema["$defs"];
        let refs: Vec<&str> = defs["block"]["oneOf"]
            .as_array()
            .expect("block is a oneOf")
            .iter()
            .filter_map(|r| r["$ref"].as_str()?.strip_prefix("#/$defs/"))
            .collect();
        assert_eq!(
            refs.len(),
            MANIFEST_BLOCKS.len(),
            "one definition per block"
        );
        for def_name in refs {
            let def = &defs[def_name];
            let name = def["properties"]["block"]["const"]
                .as_str()
                .expect("a block const");
            let spec = MANIFEST_BLOCKS
                .iter()
                .find(|spec| spec.name == name)
                .unwrap_or_else(|| panic!("the contract has a block the validator lacks: {name}"));
            let (allowed, required, one_of) = (spec.allowed, spec.required, spec.one_of);
            let mut keys: Vec<String> = def["properties"]
                .as_object()
                .expect("properties")
                .keys()
                .cloned()
                .collect();
            keys.sort();
            assert_eq!(keys, sorted(allowed), "{name}: keys");
            assert_eq!(
                strings(&def["required"]),
                sorted(required),
                "{name}: required"
            );
            assert_eq!(def["additionalProperties"], false, "{name}: closed");
            let alternatives: Vec<String> = def["oneOf"]
                .as_array()
                .map(|a| a.iter().flat_map(|alt| strings(&alt["required"])).collect())
                .unwrap_or_default();
            let mut alternatives = alternatives;
            alternatives.sort();
            assert_eq!(alternatives, sorted(one_of), "{name}: exactly one of");
        }
    }

    #[test]
    fn json_pointers_follow_rfc_6901() {
        for ok in [
            "",
            "/",
            "/a",
            "/a/b",
            "/a~0b",
            "/a~1b",
            "/0",
            "/ spaces ok ",
        ] {
            assert!(is_json_pointer(ok), "{ok:?}");
        }
        for bad in ["a", "a/b", "#/a", "/a~", "/a~2", "/~x"] {
            assert!(!is_json_pointer(bad), "{bad:?}");
        }
    }

    #[test]
    fn schema_ids_and_schemas_are_checked_but_never_applied() {
        assert_eq!(validate_schema_id("demo.sheet.v1"), Ok(()));
        for bad in ["", "Demo", ".x", "a b", &"s".repeat(SCHEMA_ID_MAX + 1)] {
            assert!(
                validate_schema_id(bad).unwrap_err().contains("schema id"),
                "{bad:?}"
            );
        }
        for ok in ["{}", "true", "false", r#"{"type":"object"}"#] {
            assert_eq!(validate_json_schema(ok), Ok(()), "{ok}");
        }
        for bad in ["", "[]", "1", "\"x\"", "{"] {
            assert!(
                validate_json_schema(bad)
                    .unwrap_err()
                    .contains("JSON Schema"),
                "{bad:?}"
            );
        }
        let big = format!(r#"{{"x":"{}"}}"#, "a".repeat(JSON_SCHEMA_MAX));
        assert!(validate_json_schema(&big).unwrap_err().contains("KiB"));
    }

    #[test]
    fn registering_a_schema_checks_who_before_what() {
        let ok = can_register_schema(true, true, false, "demo.v1", "{}", Some(GOOD_VIEW));
        assert_eq!(ok, Ok(()), "the owner");
        let ok = can_register_schema(false, false, true, "demo.v1", "{}", None);
        assert_eq!(ok, Ok(()), "a worker, with no view");
        // A stranger with garbage hears only that they are a stranger.
        assert_eq!(
            can_register_schema(true, false, false, "BAD", "[", Some("[")),
            Err(NOT_WORK_WRITER.to_string())
        );
        assert_eq!(
            can_register_schema(false, false, false, "BAD", "[", Some("[")),
            Err(NOT_SIGNED_IN.to_string())
        );
        assert!(
            can_register_schema(true, true, false, "demo.v1", "{}", Some(r#"{"version":1}"#))
                .unwrap_err()
                .contains("slot")
        );
    }

    #[test]
    fn a_schema_id_names_one_schema_for_good() {
        assert_eq!(can_reregister_schema("d.v1", "{}", "{}"), Ok(()));
        assert_eq!(
            can_reregister_schema("d.v1", r#"{"a":1,"b":2}"#, r#"{ "b": 2, "a": 1 }"#),
            Ok(()),
            "the same schema, written differently"
        );
        let err = can_reregister_schema("d.v1", r#"{"a":1}"#, r#"{"a":2}"#).unwrap_err();
        assert!(err.contains("d.v1.v2"), "{err}");
    }

    #[test]
    fn kinds_are_plain_lowercase_labels() {
        for ok in [
            "demo",
            "a",
            "demo.v2",
            "my-kind",
            "my_kind",
            "0day",
            &"k".repeat(KIND_MAX),
        ] {
            assert_eq!(validate_kind(ok), Ok(()), "{ok:?} should be a kind");
        }
        for bad in [
            "",
            "Demo",
            "-demo",
            ".demo",
            "_demo",
            "de mo",
            "démo",
            "demo/x",
            &"k".repeat(KIND_MAX + 1),
        ] {
            let err = validate_kind(bad).unwrap_err();
            assert!(
                err.contains("lowercase"),
                "{bad:?}: unhelpful message: {err}"
            );
        }
    }

    #[test]
    fn settings_are_a_json_object_under_the_cap() {
        assert_eq!(validate_settings("{}"), Ok(()));
        assert_eq!(
            validate_settings(r#"{"anything": [1, 2], "nested": {"a": null}}"#),
            Ok(())
        );
        for bad in ["", "null", "[]", "42", "\"{}\"", "{", "{} {}"] {
            let err = validate_settings(bad).unwrap_err();
            assert!(
                err.contains("JSON object"),
                "{bad:?}: unhelpful message: {err}"
            );
        }
        let at_cap = format!(r#"{{"x":"{}"}}"#, "a".repeat(SETTINGS_MAX - 8));
        assert_eq!(at_cap.len(), SETTINGS_MAX);
        assert_eq!(validate_settings(&at_cap), Ok(()));
        let over = format!(r#"{{"x":"{}"}}"#, "a".repeat(SETTINGS_MAX - 7));
        assert!(validate_settings(&over).unwrap_err().contains("KiB"));
    }

    #[test]
    fn a_fork_policy_is_read_from_settings() {
        let off = ForkPolicy::OFF;
        let open = ForkPolicy {
            open: true,
            per_user_per_day: None,
            per_day: None,
        };
        let cases: &[(&str, ForkPolicy, &str)] = &[
            ("{}", off, "no policy means forking is off"),
            (
                r#"{"theme": "dark"}"#,
                off,
                "the work's own keys are not the core's",
            ),
            (r#"{"fork": {"mode": "off"}}"#, off, "off"),
            (r#"{"fork": {"mode": "open"}}"#, open, "open with no caps"),
            (
                r#"{"fork": {"mode": "open", "per_user_per_day": 3, "per_day": 100}}"#,
                ForkPolicy {
                    open: true,
                    per_user_per_day: Some(3),
                    per_day: Some(100),
                },
                "open with both caps",
            ),
            (
                r#"{"fork": {"mode": "open", "per_day": 1}}"#,
                ForkPolicy {
                    open: true,
                    per_user_per_day: None,
                    per_day: Some(1),
                },
                "one cap",
            ),
            (
                r#"{"fork": {"mode": "off", "per_user_per_day": 2, "per_day": 2}}"#,
                ForkPolicy {
                    open: false,
                    per_user_per_day: Some(2),
                    per_day: Some(2),
                },
                "caps kept while off, for when it reopens",
            ),
            (
                r#"{"fork": {"mode": "open", "per_user_per_day": 10000, "per_day": 10000}}"#,
                ForkPolicy {
                    open: true,
                    per_user_per_day: Some(FORK_CAP_MAX),
                    per_day: Some(FORK_CAP_MAX),
                },
                "the largest caps",
            ),
        ];
        for (settings, want, why) in cases {
            assert_eq!(fork_policy(settings), Ok(*want), "{why}: {settings}");
        }
    }

    #[test]
    fn a_malformed_fork_policy_is_refused() {
        // (settings, a word the message must contain)
        let cases = [
            (r#"{"fork": true}"#, "must be an object"),
            (r#"{"fork": "open"}"#, "must be an object"),
            (r#"{"fork": {}}"#, "mode"),
            (r#"{"fork": {"mode": "Open"}}"#, "mode"),
            (r#"{"fork": {"mode": true}}"#, "mode"),
            (r#"{"fork": {"mode": "open", "per_user": 3}}"#, "per_user"),
            (r#"{"fork": {"mode": "open", "per_day": 0}}"#, "1 to"),
            (r#"{"fork": {"mode": "open", "per_day": -1}}"#, "1 to"),
            (
                r#"{"fork": {"mode": "open", "per_day": 2.5}}"#,
                "whole number",
            ),
            (
                r#"{"fork": {"mode": "open", "per_day": "5"}}"#,
                "whole number",
            ),
            (
                r#"{"fork": {"mode": "open", "per_day": null}}"#,
                "whole number",
            ),
            (r#"{"fork": {"mode": "open", "per_day": 10001}}"#, "1 to"),
            (
                r#"{"fork": {"mode": "open", "per_user_per_day": 5, "per_day": 4}}"#,
                "whole work only 4",
            ),
        ];
        for (settings, word) in cases {
            let err = fork_policy(settings).unwrap_err();
            assert!(
                err.contains(word),
                "{settings}: {err:?} should mention {word:?}"
            );
            assert_eq!(validate_settings(settings), Err(err), "{settings}");
        }
    }

    #[test]
    fn creating_a_work_checks_kind_then_title_then_settings() {
        assert_eq!(can_create_work("demo", "A work", "{}"), Ok(()));
        assert!(can_create_work("Bad", "", "").unwrap_err().contains("kind"));
        assert!(
            can_create_work("demo", "  ", "")
                .unwrap_err()
                .contains("title")
        );
        assert!(
            can_create_work("demo", "A work", "")
                .unwrap_err()
                .contains("JSON object")
        );
    }

    #[test]
    fn only_the_owner_updates_a_work() {
        assert_eq!(can_update_work(true, "Renamed", "{}"), Ok(()));
        assert_eq!(
            can_update_work(false, "Renamed", "{}"),
            Err(NOT_WORK_OWNER.to_string())
        );
    }

    #[test]
    fn a_non_owner_learns_nothing_from_a_bad_update() {
        // Ownership is checked before the inputs, so garbage from a stranger gets the
        // same answer as a valid call from one.
        assert_eq!(
            can_update_work(false, "", "not json"),
            Err(NOT_WORK_OWNER.to_string())
        );
        assert!(
            can_update_work(true, "", "{}")
                .unwrap_err()
                .contains("title")
        );
        assert!(
            can_update_work(true, "Renamed", "[]")
                .unwrap_err()
                .contains("JSON object")
        );
    }

    #[test]
    fn a_work_is_read_by_its_owner_its_workers_and_by_anyone_once_public() {
        // (is_owner, is_authorized_worker, is_public) -> may read
        let cases = [
            ((true, false, false), true),
            ((false, true, false), true),
            ((false, false, true), true),
            ((true, true, true), true),
            ((false, false, false), false),
        ];
        for ((owner, worker, public), want) in cases {
            assert_eq!(
                can_read_work(owner, worker, public),
                want,
                "{owner} {worker} {public}"
            );
        }
    }

    #[test]
    fn a_branch_is_read_by_those_who_always_read_it_and_by_whom_its_reach_allows() {
        use BranchReach::{Private, Public, Shared};
        // (signed in, branch owner, work owner, work worker, reach, hidden) -> may read
        let cases = [
            (
                (true, true, false, false, Private, false),
                true,
                "its owner, private",
            ),
            (
                (true, true, false, false, Private, true),
                true,
                "its owner, hidden",
            ),
            (
                (true, false, true, false, Private, false),
                true,
                "the work owner, private",
            ),
            (
                (true, false, true, false, Public, true),
                true,
                "the work owner, hidden",
            ),
            (
                (false, false, false, true, Private, false),
                true,
                "a worker, private",
            ),
            (
                (false, false, false, true, Shared, true),
                true,
                "a worker, hidden",
            ),
            (
                (false, false, false, false, Public, false),
                true,
                "anyone, public",
            ),
            (
                (true, false, false, false, Public, false),
                true,
                "signed in, public",
            ),
            (
                (false, false, false, false, Public, true),
                false,
                "anyone, public but hidden",
            ),
            (
                (true, false, false, false, Shared, false),
                true,
                "signed in, shared",
            ),
            (
                (false, false, false, false, Shared, false),
                false,
                "signed out, shared",
            ),
            (
                (true, false, false, false, Shared, true),
                false,
                "signed in, shared but hidden",
            ),
            (
                (true, false, false, false, Private, false),
                false,
                "signed in, private",
            ),
            (
                (false, false, false, false, Private, false),
                false,
                "anyone, private",
            ),
            (
                (true, false, false, false, Private, true),
                false,
                "signed in, private and hidden",
            ),
        ];
        for ((signed_in, branch_owner, work_owner, worker, reach, hidden), want, who) in cases {
            assert_eq!(
                can_read_branch(signed_in, branch_owner, work_owner, worker, reach, hidden),
                want,
                "{who}"
            );
        }
    }

    #[test]
    fn only_the_signed_in_branch_owner_shares_a_branch() {
        assert_eq!(can_share_branch(true, true), Ok(()));
        assert_eq!(
            can_share_branch(true, false),
            Err(NOT_BRANCH_OWNER.to_string())
        );
        assert_eq!(
            can_share_branch(false, true),
            Err(NOT_SIGNED_IN.to_string())
        );
        assert_eq!(
            can_share_branch(false, false),
            Err(NOT_SIGNED_IN.to_string())
        );
    }

    #[test]
    fn only_the_signed_in_work_owner_hides_a_branch() {
        assert_eq!(can_hide_branch(true, true), Ok(()));
        assert_eq!(
            can_hide_branch(true, false),
            Err(NOT_BRANCH_MODERATOR.to_string())
        );
        assert_eq!(can_hide_branch(false, true), Err(NOT_SIGNED_IN.to_string()));
    }

    #[test]
    fn the_work_owner_purges_only_a_hidden_fork_nothing_grew_from() {
        let ok = PurgeTarget {
            is_hidden: true,
            is_trunk: false,
            has_dependent_forks: false,
        };
        assert_eq!(can_purge_branch(true, true, ok), Ok(()));
        let cases = [
            ((false, true, ok), NOT_SIGNED_IN, "signed out"),
            (
                (true, false, ok),
                NOT_BRANCH_MODERATOR,
                "not the work owner",
            ),
            (
                (
                    true,
                    true,
                    PurgeTarget {
                        is_hidden: false,
                        ..ok
                    },
                ),
                PURGE_NOT_HIDDEN,
                "not hidden",
            ),
            (
                (
                    true,
                    true,
                    PurgeTarget {
                        is_trunk: true,
                        ..ok
                    },
                ),
                PURGE_TRUNK,
                "the trunk",
            ),
            (
                (
                    true,
                    true,
                    PurgeTarget {
                        has_dependent_forks: true,
                        ..ok
                    },
                ),
                PURGE_HAS_FORKS,
                "a fork grew from it",
            ),
            // Authorization is told before anything about the branch.
            (
                (
                    true,
                    false,
                    PurgeTarget {
                        is_hidden: false,
                        is_trunk: true,
                        has_dependent_forks: true,
                    },
                ),
                NOT_BRANCH_MODERATOR,
                "a stranger, on the trunk",
            ),
        ];
        for ((signed_in, owner, target), want, why) in cases {
            assert_eq!(
                can_purge_branch(signed_in, owner, target),
                Err(want.to_string()),
                "{why}"
            );
        }
    }

    #[test]
    fn who_may_append_to_a_branch_and_as_what() {
        // (signed_in, branch owner, worker) -> result
        let human = Ok(AppendAs::Human);
        let worker = Ok(AppendAs::Worker);
        let signed_out = Err(NOT_SIGNED_IN.to_string());
        let stranger = Err(NOT_BRANCH_WRITER.to_string());
        let cases = [
            (
                (true, true, false),
                human.clone(),
                "the signed-in branch owner",
            ),
            (
                (false, false, true),
                worker.clone(),
                "a worker, never signed in",
            ),
            (
                (true, true, true),
                human,
                "an owner who also authorized itself",
            ),
            (
                (true, false, false),
                stranger,
                "a signed-in stranger, the work owner included",
            ),
            (
                (false, true, false),
                signed_out.clone(),
                "the branch owner, signed out",
            ),
            ((false, false, false), signed_out, "anyone else, signed out"),
            (
                (true, false, true),
                worker,
                "a worker that happens to be signed in",
            ),
        ];
        for ((signed_in, owner, is_worker), want, who) in cases {
            assert_eq!(
                can_append_node(signed_in, owner, is_worker, Some("H"), Some("H"), "{}"),
                want,
                "{who}"
            );
        }
    }

    #[test]
    fn a_node_is_appended_only_at_the_head() {
        // (head, parent) -> accepted
        let cases = [
            ((None, None), true, "the first node of an empty trunk"),
            ((Some("B"), Some("B")), true, "at the head"),
            ((Some("B"), Some("A")), false, "behind the head"),
            ((Some("B"), None), false, "a second root"),
            ((None, Some("A")), false, "a parent on an empty branch"),
            ((Some("B"), Some("b")), false, "ids compare exactly"),
        ];
        for ((head, parent), want, what) in cases {
            let got = can_append_node(true, true, false, head, parent, "{}");
            if want {
                assert_eq!(got, Ok(AppendAs::Human), "{what}");
            } else {
                assert_eq!(got, Err(NOT_AT_HEAD.to_string()), "{what}");
            }
        }
    }

    #[test]
    fn an_append_is_checked_in_order_authorization_size_head() {
        let big = "x".repeat(PAYLOAD_MAX + 1);
        let at_cap = "x".repeat(PAYLOAD_MAX);
        // A stranger learns nothing about the head or the size.
        assert_eq!(
            can_append_node(true, false, false, Some("B"), Some("A"), &big),
            Err(NOT_BRANCH_WRITER.to_string())
        );
        // Size before head.
        assert!(
            can_append_node(true, true, false, Some("B"), Some("A"), &big)
                .unwrap_err()
                .contains("256 KiB")
        );
        assert_eq!(
            can_append_node(true, true, false, Some("B"), Some("B"), &at_cap),
            Ok(AppendAs::Human)
        );
    }

    #[test]
    fn who_may_fork_and_how_often() {
        let open = ForkPolicy {
            open: true,
            per_user_per_day: Some(2),
            per_day: Some(5),
        };
        let uncapped = ForkPolicy {
            open: true,
            per_user_per_day: None,
            per_day: None,
        };
        let today = |by_caller, on_work| ForksToday { by_caller, on_work };
        let ok: Result<(), String> = Ok(());
        let off = Err(FORKS_OFF.to_string());
        let gone = Err(NODE_GONE.to_string());
        let signed_out = Err(NOT_SIGNED_IN.to_string());
        // (signed_in, can_read_node, is_work_owner, policy, today) -> result
        let cases = [
            (
                (true, true, false, open, today(0, 0)),
                ok.clone(),
                "a reader, open, none yet",
            ),
            (
                (true, true, false, open, today(1, 4)),
                ok.clone(),
                "one under both caps",
            ),
            (
                (true, true, false, ForkPolicy::OFF, today(0, 0)),
                off.clone(),
                "forking off",
            ),
            (
                (true, true, true, ForkPolicy::OFF, today(0, 0)),
                ok.clone(),
                "the owner, forking off",
            ),
            (
                (true, true, true, open, today(99, 99)),
                ok.clone(),
                "the owner, over both caps",
            ),
            (
                (true, true, false, uncapped, today(9_999, 9_999)),
                ok.clone(),
                "no caps set",
            ),
            (
                (true, false, false, open, today(0, 0)),
                gone.clone(),
                "a node it cannot read",
            ),
            (
                (true, false, true, open, today(0, 0)),
                gone,
                "not even the owner, unread",
            ),
            (
                (false, true, false, open, today(0, 0)),
                signed_out.clone(),
                "signed out",
            ),
            (
                (false, true, true, open, today(0, 0)),
                signed_out,
                "the owner, signed out",
            ),
        ];
        for ((signed_in, readable, owner, policy, today), want, what) in cases {
            assert_eq!(
                can_fork(signed_in, readable, owner, &policy, today, "{}"),
                want,
                "{what}"
            );
        }
    }

    #[test]
    fn a_fork_is_refused_at_either_daily_cap() {
        let policy = ForkPolicy {
            open: true,
            per_user_per_day: Some(2),
            per_day: Some(5),
        };
        let fork = |by_caller, on_work| {
            can_fork(
                true,
                true,
                false,
                &policy,
                ForksToday { by_caller, on_work },
                "{}",
            )
        };
        assert!(fork(2, 0).unwrap_err().contains("(2 a day)"));
        assert!(fork(0, 5).unwrap_err().contains("as many forks today"));
        assert_eq!(fork(1, 4), Ok(()));
    }

    #[test]
    fn a_fork_is_checked_in_order_authorization_policy_size() {
        let big = "x".repeat(PAYLOAD_MAX + 1);
        let today = ForksToday {
            by_caller: 0,
            on_work: 0,
        };
        let open = ForkPolicy {
            open: true,
            per_user_per_day: None,
            per_day: None,
        };
        assert_eq!(
            can_fork(false, false, false, &ForkPolicy::OFF, today, &big),
            Err(NOT_SIGNED_IN.to_string())
        );
        assert_eq!(
            can_fork(true, false, false, &ForkPolicy::OFF, today, &big),
            Err(NODE_GONE.to_string())
        );
        assert_eq!(
            can_fork(true, true, false, &ForkPolicy::OFF, today, &big),
            Err(FORKS_OFF.to_string())
        );
        assert!(
            can_fork(true, true, false, &open, today, &big)
                .unwrap_err()
                .contains("256 KiB")
        );
    }

    #[test]
    fn who_may_write_for_a_work() {
        // (signed_in, is_owner, is_authorized_worker) -> result
        let signed_out = Err(NOT_SIGNED_IN.to_string());
        let stranger = Err(NOT_WORK_WRITER.to_string());
        let cases = [
            ((true, true, false), Ok(()), "the signed-in owner"),
            (
                (false, false, true),
                Ok(()),
                "a worker, whose token is never signed in",
            ),
            (
                (true, false, true),
                Ok(()),
                "a worker that is also a signed-in person",
            ),
            (
                (true, false, false),
                stranger.clone(),
                "a signed-in stranger",
            ),
            (
                (false, false, false),
                signed_out.clone(),
                "an anonymous stranger",
            ),
            // The owner's identity with a token that is not signed in: M15.3 holds.
            ((false, true, false), signed_out, "the owner, not signed in"),
        ];
        for ((signed_in, owner, worker), want, who) in cases {
            assert_eq!(can_write_for_work(signed_in, owner, worker), want, "{who}");
        }
    }

    #[test]
    fn a_revoked_worker_is_refused_on_its_very_next_call() {
        // Revocation deletes the row, so the next call's lookup finds nothing. There is
        // no cache and no grace period: the rule sees only what the table says now.
        assert_eq!(can_write_for_work(false, false, true), Ok(()), "before");
        assert_eq!(
            can_write_for_work(false, false, false),
            Err(NOT_SIGNED_IN.to_string()),
            "after"
        );
    }

    #[test]
    fn a_signed_in_reader_reads_every_book() {
        assert!(can_read_book(true, false, false, false));
        assert!(can_read_book(true, false, false, true));
    }

    #[test]
    fn an_anonymous_reader_reads_only_published_books_open_to_anonymous_readers() {
        assert!(can_read_book(false, false, true, true));
        assert!(
            !can_read_book(false, false, false, true),
            "no anonymous access"
        );
        assert!(!can_read_book(false, false, true, false), "still a draft");
        assert!(!can_read_book(false, false, false, false));
    }

    #[test]
    fn an_anonymous_owner_still_reads_their_own_books() {
        assert!(can_read_book(false, true, false, false));
    }
    use crate::unlock::{BlockState, ChapterState};

    #[test]
    fn a_signed_in_caller_passes_the_sign_in_check() {
        assert!(require_signed_in(true).is_ok());
    }

    #[test]
    fn a_caller_who_is_not_signed_in_is_refused_with_one_message() {
        assert_eq!(require_signed_in(false).unwrap_err(), NOT_SIGNED_IN);
    }

    #[test]
    fn accepts_a_plain_username() {
        assert!(validate_username("ada").is_ok());
        assert!(validate_username("ada_lovelace-1815").is_ok());
        assert!(validate_username("7of9").is_ok());
    }

    #[test]
    fn rejects_empty() {
        assert!(validate_username("").is_err());
    }

    #[test]
    fn rejects_too_short_and_too_long() {
        assert!(validate_username("ab").is_err());
        assert!(validate_username(&"a".repeat(USERNAME_MAX + 1)).is_err());
        // Boundaries themselves are valid.
        assert!(validate_username("abc").is_ok());
        assert!(validate_username(&"a".repeat(USERNAME_MAX)).is_ok());
    }

    #[test]
    fn rejects_uppercase() {
        // The whole point of the lowercase rule: these must not become two users.
        assert!(validate_username("Ada").is_err());
        assert!(validate_username("ADA").is_err());
    }

    #[test]
    fn rejects_spaces_and_punctuation() {
        assert!(validate_username("ada lovelace").is_err());
        assert!(validate_username("ada.lovelace").is_err());
        assert!(validate_username("ada@example").is_err());
        assert!(validate_username("../etc").is_err());
    }

    #[test]
    fn rejects_non_ascii() {
        assert!(validate_username("adá").is_err());
        // Cyrillic 'а' looks identical to Latin 'a' — a homograph must not slip through.
        assert!(validate_username("аda").is_err());
    }

    #[test]
    fn rejects_leading_separator() {
        assert!(validate_username("_ada").is_err());
        assert!(validate_username("-ada").is_err());
    }

    #[test]
    fn claim_succeeds_when_free_and_caller_is_new() {
        assert!(can_claim_username(false, false, "ada").is_ok());
    }

    #[test]
    fn claim_rejected_when_caller_already_claimed() {
        // Immutability: re-claiming is refused even if the new name is free.
        let err = can_claim_username(true, false, "ada").unwrap_err();
        assert!(
            err.contains("cannot be changed"),
            "unhelpful message: {err}"
        );
    }

    #[test]
    fn claim_rejected_when_username_taken() {
        let err = can_claim_username(false, true, "ada").unwrap_err();
        assert!(err.contains("already taken"), "unhelpful message: {err}");
    }

    #[test]
    fn claim_validates_format_before_availability() {
        // An invalid username must not report "taken" — that would leak whether a
        // name exists and would be a confusing message besides.
        let err = can_claim_username(false, true, "Ada!").unwrap_err();
        assert!(err.contains("lowercase"), "unhelpful message: {err}");
    }

    // --- books ---------------------------------------------------------------

    #[test]
    fn accepts_a_reasonable_book() {
        assert!(can_write_book(true, "Chaos Theory", "An introduction.").is_ok());
        // An empty description is fine; an empty title is not.
        assert!(can_write_book(true, "Chaos Theory", "").is_ok());
    }

    #[test]
    fn rejects_empty_or_whitespace_title() {
        assert!(validate_title("").is_err());
        assert!(validate_title("   ").is_err());
        assert!(validate_title("\t\n").is_err());
    }

    #[test]
    fn rejects_overlong_title_and_description() {
        assert!(validate_title(&"a".repeat(TITLE_MAX + 1)).is_err());
        assert!(validate_title(&"a".repeat(TITLE_MAX)).is_ok());
        assert!(validate_description(&"a".repeat(DESCRIPTION_MAX + 1)).is_err());
        assert!(validate_description(&"a".repeat(DESCRIPTION_MAX)).is_ok());
    }

    #[test]
    fn non_owner_is_rejected() {
        let err = require_owner(false).unwrap_err();
        assert!(err.contains("owner"), "unhelpful message: {err}");
        assert!(require_owner(true).is_ok());
    }

    #[test]
    fn authorization_is_checked_before_input_validation() {
        // A non-owner sending garbage must be told they lack permission, not that
        // their title is empty: the reply must not confirm the book is editable.
        let err = can_write_book(false, "", "").unwrap_err();
        assert!(
            err.contains("owner"),
            "leaked validation to a non-owner: {err}"
        );
    }

    // --- chapters ------------------------------------------------------------

    #[test]
    fn accepts_a_reasonable_chapter() {
        assert!(can_write_chapter(true, "Attractors", "Strange ones.").is_ok());
        assert!(can_write_chapter(true, "Attractors", "").is_ok());
    }

    #[test]
    fn chapter_non_owner_is_rejected_before_validation() {
        let err = can_write_chapter(false, "", "").unwrap_err();
        assert!(
            err.contains("owner"),
            "leaked validation to a non-owner: {err}"
        );
    }

    #[test]
    fn chapter_title_is_validated() {
        assert!(can_write_chapter(true, "   ", "").is_err());
        assert!(can_write_chapter(true, &"a".repeat(TITLE_MAX + 1), "").is_err());
    }

    #[test]
    fn accepts_a_full_permutation() {
        assert!(validate_chapter_order(&[1, 2, 3], &[3, 1, 2]).is_ok());
        // Identity is a permutation too, and an empty book reorders to nothing.
        assert!(validate_chapter_order(&[1, 2, 3], &[1, 2, 3]).is_ok());
        assert!(validate_chapter_order(&[], &[]).is_ok());
    }

    #[test]
    fn rejects_a_partial_ordering() {
        let err = validate_chapter_order(&[1, 2, 3], &[1, 2]).unwrap_err();
        assert!(err.contains("missing"), "unhelpful message: {err}");
    }

    #[test]
    fn rejects_duplicates() {
        let err = validate_chapter_order(&[1, 2, 3], &[1, 1, 2]).unwrap_err();
        assert!(err.contains("twice"), "unhelpful message: {err}");
    }

    #[test]
    fn rejects_a_chapter_from_another_book() {
        // The load-bearing case: smuggling a foreign chapter id into the list must
        // not renumber a book the caller does not own.
        let err = validate_chapter_order(&[1, 2, 3], &[1, 2, 99]).unwrap_err();
        assert!(err.contains("another book"), "unhelpful message: {err}");
    }

    #[test]
    fn rejects_extra_ids_even_when_all_are_valid() {
        // Same length check from the other side: duplicates are caught first, so a
        // longer list can only mean a foreign id.
        assert!(validate_chapter_order(&[1, 2], &[1, 2, 3]).is_err());
    }

    // --- blocks --------------------------------------------------------------

    #[test]
    fn accepts_a_reading_block() {
        assert!(can_write_block(true, "Intro", "<p>hello</p>", false, None).is_ok());
    }

    #[test]
    fn accepts_a_resource_link_with_an_http_url() {
        assert!(can_write_block(true, "Docs", "", true, Some("https://example.com")).is_ok());
        assert!(can_write_block(true, "Docs", "", true, Some("http://example.com")).is_ok());
    }

    #[test]
    fn block_non_owner_is_rejected_before_validation() {
        let err = can_write_block(false, "", "", true, None).unwrap_err();
        assert!(
            err.contains("owner"),
            "leaked validation to a non-owner: {err}"
        );
    }

    #[test]
    fn resource_link_requires_a_url() {
        assert!(validate_block_url(true, None).is_err());
        assert!(validate_block_url(true, Some("")).is_err());
        assert!(validate_block_url(true, Some("   ")).is_err());
    }

    #[test]
    fn resource_link_rejects_dangerous_schemes() {
        for hostile in [
            "javascript:alert(1)",
            "data:text/html,<script>x</script>",
            "file:///etc/passwd",
            "ftp://example.com",
            "//example.com",
        ] {
            assert!(
                validate_block_url(true, Some(hostile)).is_err(),
                "accepted a dangerous URL: {hostile}"
            );
        }
    }

    #[test]
    fn reading_block_tolerates_a_stray_url() {
        assert!(validate_block_url(false, Some("anything")).is_ok());
        assert!(validate_block_url(false, None).is_ok());
    }

    #[test]
    fn rejects_an_overlong_body() {
        assert!(validate_body(&"a".repeat(BODY_MAX)).is_ok());
        assert!(validate_body(&"a".repeat(BODY_MAX + 1)).is_err());
    }

    #[test]
    fn reading_block_never_stores_a_url() {
        // The field is not author-visible on a Reading block, so a value that
        // arrives anyway is dropped rather than persisted.
        assert_eq!(resolve_block_url(false, Some("https://e.com".into())), None);
        assert_eq!(resolve_block_url(false, None), None);
    }

    #[test]
    fn resource_link_url_is_trimmed_and_blank_becomes_none() {
        assert_eq!(
            resolve_block_url(true, Some("  https://e.com  ".into())),
            Some("https://e.com".to_string())
        );
        assert_eq!(resolve_block_url(true, Some("   ".into())), None);
    }

    // --- ordering ------------------------------------------------------------

    #[test]
    fn first_item_lands_at_zero() {
        assert_eq!(next_position(&[]), 0);
    }

    #[test]
    fn new_items_append() {
        assert_eq!(next_position(&[0, 1, 2]), 3);
        // Order of the input must not matter — it comes from an unordered scan.
        assert_eq!(next_position(&[2, 0, 1]), 3);
    }

    #[test]
    fn a_gap_does_not_cause_a_collision() {
        // max + 1, not len: with a gap, `len` would reuse a live position and two
        // rows sharing one would make ordering depend on scan order.
        assert_eq!(next_position(&[0, 5]), 6);
    }

    // --- dependency graph ----------------------------------------------------

    // The cycle search itself is tested in `crate::unlock`; what belongs here is
    // that `validate_chapter_deps` runs it against the *post-write* graph.

    #[test]
    fn accepts_reasonable_prerequisites() {
        assert!(validate_chapter_deps(3, &[1, 2], &[1, 2, 3], &[]).is_ok());
        // Clearing a chapter's prerequisites is always allowed.
        assert!(validate_chapter_deps(3, &[], &[1, 2, 3], &[(2, 1)]).is_ok());
    }

    #[test]
    fn rejects_self_reference() {
        let err = validate_chapter_deps(3, &[3], &[1, 2, 3], &[]).unwrap_err();
        assert!(err.contains("itself"), "unhelpful message: {err}");
    }

    #[test]
    fn rejects_a_missing_or_foreign_chapter() {
        let err = validate_chapter_deps(3, &[99], &[1, 2, 3], &[]).unwrap_err();
        assert!(err.contains("same book"), "unhelpful message: {err}");
    }

    #[test]
    fn rejects_duplicate_prerequisites() {
        let err = validate_chapter_deps(3, &[1, 1], &[1, 2, 3], &[]).unwrap_err();
        assert!(err.contains("twice"), "unhelpful message: {err}");
    }

    #[test]
    fn rejects_a_cycle_the_write_would_close() {
        // 1 already depends on 2; making 2 depend on 1 closes the loop.
        let err = validate_chapter_deps(2, &[1], &[1, 2], &[(1, 2)]).unwrap_err();
        assert!(err.contains("loop"), "unhelpful message: {err}");
    }

    #[test]
    fn rejects_a_longer_cycle_the_write_would_close() {
        let err = validate_chapter_deps(3, &[1], &[1, 2, 3], &[(1, 2), (2, 3)]).unwrap_err();
        assert!(err.contains("loop"), "unhelpful message: {err}");
    }

    #[test]
    fn replacing_deps_ignores_the_chapters_own_old_edges() {
        // Chapter 2's current edge (2 -> 1) is being replaced, so it must not be
        // in `other_edges` and must not make (1 -> 2) look like a cycle.
        assert!(validate_chapter_deps(2, &[], &[1, 2], &[]).is_ok());
        assert!(validate_chapter_deps(1, &[2], &[1, 2], &[]).is_ok());
    }

    // --- block dependencies --------------------------------------------------
    //
    // The same seven properties as the chapter rules above, at block scale. They
    // are spelled out again rather than shared through a helper: the two rules
    // are separate trust boundaries, and a test that exercises whichever one it
    // is handed would keep passing if `set_block_deps` started calling
    // `validate_chapter_deps` by mistake.

    #[test]
    fn accepts_reasonable_block_prerequisites() {
        assert!(validate_block_deps(3, &[1, 2], &[1, 2, 3], &[]).is_ok());
        // Clearing a block's prerequisites is always allowed.
        assert!(validate_block_deps(3, &[], &[1, 2, 3], &[(2, 1)]).is_ok());
    }

    #[test]
    fn rejects_a_self_dependent_block() {
        let err = validate_block_deps(3, &[3], &[1, 2, 3], &[]).unwrap_err();
        assert!(err.contains("itself"), "unhelpful message: {err}");
    }

    #[test]
    fn rejects_a_missing_or_cross_book_block() {
        // Both faults share one message on purpose — see `validate_block_deps`.
        // `book_block_ids` is the whole book's blocks, so "not in it" covers a
        // deleted block and a block in someone else's book alike.
        let err = validate_block_deps(3, &[99], &[1, 2, 3], &[]).unwrap_err();
        assert!(err.contains("same book"), "unhelpful message: {err}");
    }

    #[test]
    fn rejects_duplicate_block_prerequisites() {
        let err = validate_block_deps(3, &[1, 1], &[1, 2, 3], &[]).unwrap_err();
        assert!(err.contains("twice"), "unhelpful message: {err}");
    }

    #[test]
    fn rejects_a_block_cycle_the_write_would_close() {
        // 1 already depends on 2; making 2 depend on 1 closes the loop.
        let err = validate_block_deps(2, &[1], &[1, 2], &[(1, 2)]).unwrap_err();
        assert!(err.contains("loop"), "unhelpful message: {err}");
    }

    #[test]
    fn rejects_a_longer_block_cycle_the_write_would_close() {
        let err = validate_block_deps(3, &[1], &[1, 2, 3], &[(1, 2), (2, 3)]).unwrap_err();
        assert!(err.contains("loop"), "unhelpful message: {err}");
    }

    #[test]
    fn a_diamond_of_blocks_is_not_a_cycle() {
        // 4 waits on 2 and 3, both of which wait on 1. A block reachable by two
        // paths is the shape a careless traversal calls a loop, and rejecting it
        // would forbid the most ordinary structure an author draws.
        assert!(validate_block_deps(4, &[2, 3], &[1, 2, 3, 4], &[(2, 1), (3, 1)]).is_ok());
    }

    #[test]
    fn replacing_block_deps_ignores_the_blocks_own_old_edges() {
        // Block 2's current edge (2 -> 1) is being replaced, so it must not be in
        // `other_edges` and must not make (1 -> 2) look like a cycle.
        assert!(validate_block_deps(2, &[], &[1, 2], &[]).is_ok());
        assert!(validate_block_deps(1, &[2], &[1, 2], &[]).is_ok());
    }

    // --- reading -------------------------------------------------------------

    #[test]
    fn a_reader_may_complete_blocks_in_a_reachable_chapter() {
        assert!(can_complete_block(ChapterState::Available, BlockState::Available, false).is_ok());
        assert!(can_complete_block(ChapterState::InProgress, BlockState::Available, false).is_ok());
        // A finished chapter can still have optional blocks left to read.
        assert!(can_complete_block(ChapterState::Complete, BlockState::Available, false).is_ok());
        // And a block already done stays idempotent rather than erroring.
        assert!(can_complete_block(ChapterState::InProgress, BlockState::Complete, false).is_ok());
    }

    #[test]
    fn a_reader_may_not_complete_blocks_in_a_blocked_chapter() {
        // The load-bearing case: a hostile client calling the reducer directly
        // must not be able to walk itself through a locked book.
        let err =
            can_complete_block(ChapterState::Blocked, BlockState::Available, false).unwrap_err();
        assert!(err.contains("prerequisites"), "unhelpful message: {err}");
        // And the same for a quiz block, by the other route.
        assert!(require_reachable_chapter(ChapterState::Blocked).is_err());
        assert!(require_reachable_chapter(ChapterState::Available).is_ok());
    }

    #[test]
    fn a_reader_may_not_complete_a_block_whose_own_prerequisites_are_unmet() {
        // The block-scale twin, and the half an open chapter must not override:
        // every reachable chapter state still refuses a Locked block.
        for chapter in [
            ChapterState::Available,
            ChapterState::InProgress,
            ChapterState::Complete,
        ] {
            let err = can_complete_block(chapter, BlockState::Locked, false).unwrap_err();
            assert!(err.contains("depends on"), "unhelpful message: {err}");
        }
        assert!(require_unlocked_block(BlockState::Locked).is_err());
        assert!(require_unlocked_block(BlockState::Available).is_ok());
        assert!(require_unlocked_block(BlockState::Complete).is_ok());
    }

    #[test]
    fn the_two_gates_do_not_override_each_other() {
        // Neither direction may open the other's door. A satisfied block
        // prerequisite does not survive a Blocked chapter, and a reachable
        // chapter does not survive a Locked block — and the message says which,
        // so the reader is told what to go and do.
        let by_chapter =
            can_complete_block(ChapterState::Blocked, BlockState::Available, false).unwrap_err();
        assert!(by_chapter.contains("chapter"), "unhelpful: {by_chapter}");

        let by_block =
            can_complete_block(ChapterState::Available, BlockState::Locked, false).unwrap_err();
        assert!(by_block.contains("block"), "unhelpful: {by_block}");

        // Both shut at once still reports the coarser one.
        let both =
            can_complete_block(ChapterState::Blocked, BlockState::Locked, false).unwrap_err();
        assert_eq!(both, by_chapter);
    }

    #[test]
    fn a_quiz_block_cannot_be_completed_by_assertion() {
        // The hole M10.1 opened: `complete_block` predates `BlockType::Quiz` and
        // would happily complete one, which is the exact bypass v0.2 exists to
        // prevent. Every reachable state must refuse it, not just some.
        for state in [
            ChapterState::Available,
            ChapterState::InProgress,
            ChapterState::Complete,
        ] {
            let err = can_complete_block(state, BlockState::Available, true).unwrap_err();
            assert!(err.contains("quiz"), "unhelpful message: {err}");
        }
    }

    #[test]
    fn an_unreachable_chapter_is_reported_before_the_block_type() {
        // A reader who has not earned the chapter should be told that, rather
        // than what kind of block is waiting inside it.
        let err =
            can_complete_block(ChapterState::Blocked, BlockState::Available, true).unwrap_err();
        assert!(err.contains("prerequisites"), "unhelpful message: {err}");
    }

    #[test]
    fn a_locked_block_is_reported_before_the_block_type() {
        // "Answer this quiz to complete it" is a misleading instruction for a
        // block the reader cannot open yet.
        let err =
            can_complete_block(ChapterState::Available, BlockState::Locked, true).unwrap_err();
        assert!(err.contains("depends on"), "unhelpful message: {err}");
    }

    // --- grading -------------------------------------------------------------

    fn one_question_key() -> Vec<QuestionKey> {
        vec![QuestionKey {
            question_id: 1,
            option_ids: vec![10, 11],
            correct_option_ids: vec![10],
        }]
    }

    #[test]
    fn a_correct_answer_passes() {
        let grade = grade_quiz(
            100,
            &one_question_key(),
            &[SubmittedAnswer {
                question_id: 1,
                selected_option_ids: vec![10],
            }],
        )
        .unwrap();
        assert_eq!(grade.correct, 1);
        assert_eq!(grade.score_percent, 100);
        assert!(grade.passed);
    }

    #[test]
    fn a_wrong_answer_fails() {
        let grade = grade_quiz(
            50,
            &one_question_key(),
            &[SubmittedAnswer {
                question_id: 1,
                selected_option_ids: vec![11],
            }],
        )
        .unwrap();
        assert_eq!(grade.score_percent, 0);
        assert!(!grade.passed);
        assert!(!grade.results[0].is_correct);
    }

    #[test]
    fn an_option_from_another_question_is_refused_rather_than_marked_wrong() {
        // Scoring it would be pretending to have graded something.
        let err = grade_quiz(
            50,
            &one_question_key(),
            &[SubmittedAnswer {
                question_id: 1,
                selected_option_ids: vec![99],
            }],
        )
        .unwrap_err();
        assert!(err.contains("does not have"), "unhelpful message: {err}");
    }

    // --- the grading matrix (M10.4) -----------------------------------------
    //
    // One table, read twice: once for the score and verdict, once for the
    // per-question breakdown. Same shape as `unlock`'s graph table, and for the
    // same reason — the interesting failures here are combinations, and a
    // hand-written test per combination is where a combination goes missing.

    /// A three-question quiz: two single-answer, one multi-answer.
    ///
    /// Ids are spaced so a mix-up reads as a wrong id rather than as an
    /// off-by-one that happens to land on a real option.
    fn matrix_key() -> Vec<QuestionKey> {
        vec![
            QuestionKey {
                question_id: 1,
                option_ids: vec![10, 11],
                correct_option_ids: vec![10],
            },
            QuestionKey {
                question_id: 2,
                option_ids: vec![20, 21],
                correct_option_ids: vec![21],
            },
            QuestionKey {
                question_id: 3,
                option_ids: vec![30, 31, 32],
                correct_option_ids: vec![30, 31],
            },
        ]
    }

    fn answer(question_id: u64, selected: &[u64]) -> SubmittedAnswer {
        SubmittedAnswer {
            question_id,
            selected_option_ids: selected.to_vec(),
        }
    }

    struct GradeCase {
        shape: &'static str,
        threshold: u32,
        submitted: Vec<SubmittedAnswer>,
        /// Expected floored percentage and pass verdict.
        expect: (u32, bool),
        /// Expected per-question correctness, in question order.
        breakdown: [bool; 3],
    }

    fn grade_cases() -> Vec<GradeCase> {
        vec![
            GradeCase {
                shape: "all correct",
                threshold: 100,
                submitted: vec![
                    answer(1, &[10]),
                    answer(2, &[21]),
                    // Both correct options, in the order the key does not list
                    // them: a set comparison, not a sequence comparison.
                    answer(3, &[31, 30]),
                ],
                expect: (100, true),
                breakdown: [true, true, true],
            },
            GradeCase {
                shape: "all wrong",
                threshold: 1,
                submitted: vec![answer(1, &[11]), answer(2, &[20]), answer(3, &[32])],
                expect: (0, false),
                breakdown: [false, false, false],
            },
            GradeCase {
                shape: "exactly at threshold",
                // Two of three is 66%, floored. A threshold of 66 must pass.
                threshold: 66,
                submitted: vec![answer(1, &[10]), answer(2, &[21]), answer(3, &[32])],
                expect: (66, true),
                breakdown: [true, true, false],
            },
            GradeCase {
                shape: "one mark below threshold",
                // The same submission against 67. This is the pair that would
                // disagree if `passed` were computed from exact arithmetic
                // (200/3 >= 67 is false) or from a rounded score (67 >= 67 is
                // true) — the reader must never be shown a number that
                // contradicts the verdict.
                threshold: 67,
                submitted: vec![answer(1, &[10]), answer(2, &[21]), answer(3, &[32])],
                expect: (66, false),
                breakdown: [true, true, false],
            },
            GradeCase {
                shape: "multi-answer with a subset selected",
                // One of two correct options. No partial credit in v0.2, so this
                // is wrong, not half right.
                threshold: 50,
                submitted: vec![answer(1, &[10]), answer(2, &[21]), answer(3, &[30])],
                expect: (66, true),
                breakdown: [true, true, false],
            },
            GradeCase {
                shape: "multi-answer with a superset selected",
                // Both correct options plus the wrong one. Also wrong: a reader
                // who ticks everything must not pass a multi-answer question.
                threshold: 50,
                submitted: vec![answer(1, &[10]), answer(2, &[21]), answer(3, &[30, 31, 32])],
                expect: (66, true),
                breakdown: [true, true, false],
            },
            GradeCase {
                shape: "questions left unanswered",
                // Absent is wrong, not an error: skipping a question is a thing
                // readers do, and it fails the question rather than the request.
                threshold: 33,
                submitted: vec![answer(1, &[10])],
                expect: (33, true),
                breakdown: [true, false, false],
            },
            GradeCase {
                shape: "an empty selection for every question",
                threshold: 1,
                submitted: vec![answer(1, &[]), answer(2, &[]), answer(3, &[])],
                expect: (0, false),
                breakdown: [false, false, false],
            },
            GradeCase {
                shape: "nothing submitted at all",
                threshold: 1,
                submitted: vec![],
                expect: (0, false),
                breakdown: [false, false, false],
            },
        ]
    }

    #[test]
    fn every_submission_shape_scores_as_expected() {
        let mut failures: Vec<String> = Vec::new();
        for case in grade_cases() {
            match grade_quiz(case.threshold, &matrix_key(), &case.submitted) {
                Err(err) => failures.push(format!("{}: refused with \"{err}\"", case.shape)),
                Ok(grade) => {
                    let actual = (grade.score_percent, grade.passed);
                    if actual != case.expect {
                        failures.push(format!(
                            "{}: scored {actual:?}, expected {:?}",
                            case.shape, case.expect
                        ));
                    }
                }
            }
        }
        assert!(failures.is_empty(), "\n{}", failures.join("\n"));
    }

    #[test]
    fn every_submission_shape_reports_the_right_questions_wrong() {
        // The same table read for the other property. A grader that got the
        // score right by luck — counting a question wrong and another right in
        // compensation — would pass the test above and fail this one, and the
        // breakdown is what M11.1 shows the reader.
        let mut failures: Vec<String> = Vec::new();
        for case in grade_cases() {
            let Ok(grade) = grade_quiz(case.threshold, &matrix_key(), &case.submitted) else {
                continue; // already reported by the test above
            };
            let actual: Vec<bool> = grade.results.iter().map(|r| r.is_correct).collect();
            if actual != case.breakdown.to_vec() {
                failures.push(format!(
                    "{}: breakdown {actual:?}, expected {:?}",
                    case.shape, case.breakdown
                ));
            }
            let ids: Vec<u64> = grade.results.iter().map(|r| r.question_id).collect();
            if ids != vec![1, 2, 3] {
                failures.push(format!("{}: results out of order: {ids:?}", case.shape));
            }
            if grade.total != 3 {
                failures.push(format!("{}: total was {}", case.shape, grade.total));
            }
        }
        assert!(failures.is_empty(), "\n{}", failures.join("\n"));
    }

    /// Malformed submissions, and the fragment of the message that must name the
    /// actual problem. These are refusals rather than scores: a submission that
    /// does not describe this quiz has not been answered wrongly, it has not
    /// been answered.
    fn refusal_cases() -> Vec<(&'static str, Vec<SubmittedAnswer>, &'static str)> {
        vec![
            (
                "an option id from a different question",
                vec![answer(1, &[20])],
                "does not have",
            ),
            (
                "an option id that exists nowhere",
                vec![answer(1, &[999])],
                "does not have",
            ),
            (
                "a question id from a different quiz",
                vec![answer(99, &[10])],
                "different quiz",
            ),
            (
                "the same question answered twice",
                vec![answer(1, &[10]), answer(1, &[11])],
                "same question twice",
            ),
            (
                "the same option selected twice",
                vec![answer(3, &[30, 30])],
                "same option twice",
            ),
        ]
    }

    #[test]
    fn malformed_submissions_are_refused_by_name() {
        let mut failures: Vec<String> = Vec::new();
        for (shape, submitted, expected) in refusal_cases() {
            match grade_quiz(50, &matrix_key(), &submitted) {
                Ok(grade) => failures.push(format!("{shape}: graded as {grade:?}")),
                Err(err) if !err.contains(expected) => {
                    failures.push(format!("{shape}: unhelpful message \"{err}\""));
                }
                Err(_) => {}
            }
        }
        assert!(failures.is_empty(), "\n{}", failures.join("\n"));
    }

    #[test]
    fn a_quiz_with_no_questions_is_refused_rather_than_dividing_by_zero() {
        // Unreachable through `set_quiz`, which demands a question. Reachable by
        // a future caller that forgets to check, and the failure mode without
        // this guard is a panicking reducer rather than a rejection.
        let err = grade_quiz(50, &[], &[]).unwrap_err();
        assert!(err.contains("no questions"), "unhelpful message: {err}");
    }

    #[test]
    fn grading_is_independent_of_the_thresholds_extremes() {
        // A threshold of 1 passes on any single right answer out of three (33%);
        // a threshold of 100 needs all of them. Both are values `validate_quiz`
        // accepts, so both must behave.
        let one_right = vec![answer(1, &[10])];
        assert!(grade_quiz(1, &matrix_key(), &one_right).unwrap().passed);
        assert!(!grade_quiz(100, &matrix_key(), &one_right).unwrap().passed);
        let all_right = vec![answer(1, &[10]), answer(2, &[21]), answer(3, &[30, 31])];
        assert!(grade_quiz(100, &matrix_key(), &all_right).unwrap().passed);
    }

    #[test]
    fn deps_are_validated_before_the_cycle_check() {
        // A self-reference must be named as such, not reported as a generic loop.
        let err = validate_chapter_deps(1, &[1], &[1], &[]).unwrap_err();
        assert!(err.contains("itself"), "unhelpful message: {err}");
    }

    // --- quizzes -------------------------------------------------------------

    /// Build a question from `(text, is_correct)` pairs. Keeps the cases below
    /// about the rule under test rather than about struct construction.
    fn question<'a>(prompt: &'a str, options: &[(&'a str, bool)]) -> ProposedQuestion<'a> {
        ProposedQuestion {
            prompt_html: prompt,
            options: options
                .iter()
                .map(|(text_html, is_correct)| ProposedOption {
                    text_html,
                    is_correct: *is_correct,
                })
                .collect(),
        }
    }

    /// The smallest quiz that is valid: one question, two options, one correct.
    fn minimal_quiz<'a>() -> Vec<ProposedQuestion<'a>> {
        vec![question(
            "Is this a question?",
            &[("Yes", true), ("No", false)],
        )]
    }

    #[test]
    fn accepts_the_smallest_valid_quiz() {
        assert!(validate_quiz(50, &minimal_quiz()).is_ok());
    }

    #[test]
    fn accepts_a_multi_answer_question() {
        let questions = vec![question(
            "Which of these are chaotic?",
            &[("A", true), ("B", true), ("C", false)],
        )];
        assert!(validate_quiz(100, &questions).is_ok());
        assert_eq!(correct_count(&questions[0].options), 2);
    }

    #[test]
    fn accepts_the_threshold_bounds() {
        assert!(validate_quiz(THRESHOLD_MIN, &minimal_quiz()).is_ok());
        assert!(validate_quiz(THRESHOLD_MAX, &minimal_quiz()).is_ok());
    }

    #[test]
    fn rejects_a_threshold_below_the_floor() {
        // Zero would mean a quiz nobody can fail, which is the whole point of
        // v0.2 written backwards.
        let err = validate_quiz(0, &minimal_quiz()).unwrap_err();
        assert!(err.contains("pass mark"), "unhelpful message: {err}");
    }

    #[test]
    fn rejects_a_threshold_above_a_hundred_percent() {
        let err = validate_quiz(101, &minimal_quiz()).unwrap_err();
        assert!(err.contains("pass mark"), "unhelpful message: {err}");
    }

    #[test]
    fn rejects_a_quiz_with_no_questions() {
        let err = validate_quiz(50, &[]).unwrap_err();
        assert!(err.contains("at least one question"), "unhelpful: {err}");
    }

    #[test]
    fn rejects_a_quiz_with_too_many_questions() {
        let questions: Vec<ProposedQuestion<'_>> = (0..=QUESTIONS_MAX)
            .map(|_| question("Q", &[("Yes", true), ("No", false)]))
            .collect();
        let err = validate_quiz(50, &questions).unwrap_err();
        assert!(err.contains("at most"), "unhelpful message: {err}");
    }

    #[test]
    fn rejects_a_question_with_one_option() {
        // A single option is not a question, it is a formality — and it would
        // make the quiz unfailable.
        let questions = vec![question("Only one way out?", &[("Yes", true)])];
        let err = validate_quiz(50, &questions).unwrap_err();
        assert!(err.contains("Question 1"), "unnamed question: {err}");
        assert!(err.contains("answer options"), "unhelpful message: {err}");
    }

    #[test]
    fn rejects_a_question_with_no_correct_answer() {
        let questions = vec![question("Unanswerable?", &[("No", false), ("Nope", false)])];
        let err = validate_quiz(50, &questions).unwrap_err();
        assert!(err.contains("no correct answer"), "unhelpful: {err}");
    }

    #[test]
    fn names_the_offending_question_by_its_position() {
        // An author staring at a long form has to be told which question, and
        // the ids do not exist yet.
        let questions = vec![
            question("Fine", &[("Yes", true), ("No", false)]),
            question("Also fine", &[("Yes", true), ("No", false)]),
            question("Broken", &[("Yes", false), ("No", false)]),
        ];
        let err = validate_quiz(50, &questions).unwrap_err();
        assert!(err.contains("Question 3"), "wrong question named: {err}");
    }

    #[test]
    fn rejects_an_empty_question_prompt() {
        let questions = vec![question("   ", &[("Yes", true), ("No", false)])];
        let err = validate_quiz(50, &questions).unwrap_err();
        assert!(err.contains("no text"), "unhelpful message: {err}");
    }

    #[test]
    fn rejects_an_empty_option() {
        let questions = vec![question("Real question?", &[("Yes", true), ("  ", false)])];
        let err = validate_quiz(50, &questions).unwrap_err();
        assert!(err.contains("Option 2"), "unnamed option: {err}");
    }

    #[test]
    fn rejects_an_overlong_prompt() {
        let long = "x".repeat(PROMPT_MAX + 1);
        let questions = vec![question(&long, &[("Yes", true), ("No", false)])];
        let err = validate_quiz(50, &questions).unwrap_err();
        assert!(err.contains("too long"), "unhelpful message: {err}");
    }

    #[test]
    fn rejects_an_overlong_option() {
        let long = "x".repeat(OPTION_TEXT_MAX + 1);
        let questions = vec![question(
            "Real question?",
            &[(long.as_str(), true), ("No", false)],
        )];
        let err = validate_quiz(50, &questions).unwrap_err();
        assert!(err.contains("too long"), "unhelpful message: {err}");
    }

    #[test]
    fn a_non_owner_cannot_write_a_quiz() {
        let err = can_write_quiz(false, true, 50, &minimal_quiz()).unwrap_err();
        assert_eq!(err, require_owner(false).unwrap_err());
    }

    #[test]
    fn a_quiz_cannot_be_attached_to_a_reading_block() {
        let err = can_write_quiz(true, false, 50, &minimal_quiz()).unwrap_err();
        assert!(err.contains("not a quiz"), "unhelpful message: {err}");
    }

    #[test]
    fn authorization_is_checked_before_anything_else() {
        // A non-owner submitting garbage must be told they are a non-owner and
        // nothing more — an input error here would confirm the block exists and
        // is a quiz.
        let err = can_write_quiz(false, false, 0, &[]).unwrap_err();
        assert_eq!(err, require_owner(false).unwrap_err());
    }

    #[test]
    fn the_block_type_is_checked_before_the_authors_input() {
        let err = can_write_quiz(true, false, 0, &[]).unwrap_err();
        assert!(err.contains("not a quiz"), "unhelpful message: {err}");
    }

    #[test]
    fn who_may_request_a_turn() {
        // [signed in, reads the branch, owns it], and the answer.
        let cases = [
            ((true, true, true), Ok(()), "the branch's owner"),
            (
                (true, true, false),
                Err(NOT_TURN_TAKER.to_string()),
                "a reader of someone else's branch",
            ),
            (
                (true, false, false),
                Err(BRANCH_GONE.to_string()),
                "a stranger to a private branch, told only that it is gone",
            ),
            (
                (false, true, true),
                Err(NOT_SIGNED_IN.to_string()),
                "the branch's owner, signed out",
            ),
            (
                (false, false, false),
                Err(NOT_SIGNED_IN.to_string()),
                "anyone else, signed out",
            ),
        ];
        for ((signed_in, reads, owns), want, who) in cases {
            assert_eq!(
                can_request_turn(signed_in, reads, owns, 0, true, false, "Go on."),
                want,
                "{who}"
            );
        }
    }

    #[test]
    fn a_turn_is_checked_in_order_authorization_rate_branch_words() {
        let big = "x".repeat(REQUEST_TEXT_MAX + 1);
        let at_rate = REQUEST_RATE_MAX;
        // Each case breaks everything after its own check too, so it proves the order.
        let cases: [(bool, bool, u32, bool, bool, &str, &str); 6] = [
            (false, false, at_rate, false, true, "", NOT_SIGNED_IN),
            (true, false, at_rate, false, true, "", NOT_TURN_TAKER),
            (
                true,
                true,
                at_rate,
                false,
                true,
                "",
                "requests in the last hour",
            ),
            (true, true, 0, false, true, "", BRANCH_EMPTY),
            (true, true, 0, true, true, "", TURN_WAITING),
            (true, true, 0, true, false, &big, "at most 256 KiB"),
        ];
        for (signed_in, owns, recent, has_head, waiting, text, want) in cases {
            let err = can_request_turn(signed_in, true, owns, recent, has_head, waiting, text)
                .unwrap_err();
            assert!(err.contains(want), "expected {want:?}, got {err:?}");
        }
    }

    #[test]
    fn a_requests_words_are_not_empty_and_within_the_cap() {
        let turn = |text: &str| can_request_turn(true, true, true, 0, true, false, text);
        assert_eq!(
            turn(&"x".repeat(REQUEST_TEXT_MAX)),
            Ok(()),
            "exactly the cap"
        );
        assert!(
            turn(&"x".repeat(REQUEST_TEXT_MAX + 1)).is_err(),
            "one byte over"
        );
        for blank in ["", "   ", "\n\t"] {
            assert_eq!(
                turn(blank),
                Err("Write something to send.".to_string()),
                "{blank:?}"
            );
        }
    }

    #[test]
    fn the_rate_limit_binds_everyone_and_counts_the_window() {
        let turn = |recent| can_request_turn(true, true, true, recent, true, false, "Go on.");
        assert_eq!(turn(REQUEST_RATE_MAX - 1), Ok(()), "one under");
        assert!(turn(REQUEST_RATE_MAX).is_err(), "at the limit");
        // The work's owner too, unlike a fork policy's caps.
        let open = ForkPolicy {
            open: true,
            per_user_per_day: None,
            per_day: None,
        };
        let none = ForksToday {
            by_caller: 0,
            on_work: 0,
        };
        let fork = |recent| can_request_fork(true, true, true, &open, none, recent, "Instead.");
        assert_eq!(fork(REQUEST_RATE_MAX - 1), Ok(()));
        assert!(
            fork(REQUEST_RATE_MAX)
                .unwrap_err()
                .contains("requests in the last hour")
        );
    }

    #[test]
    fn a_fork_request_is_held_to_the_fork_policy() {
        let capped = ForkPolicy {
            open: true,
            per_user_per_day: Some(1),
            per_day: Some(2),
        };
        let today = |by_caller, on_work| ForksToday { by_caller, on_work };
        let ask = |owner: bool, policy: &ForkPolicy, today| {
            can_request_fork(true, true, owner, policy, today, 0, "Instead.")
        };
        assert_eq!(ask(false, &capped, today(0, 0)), Ok(()), "under both caps");
        assert!(
            ask(false, &capped, today(1, 1))
                .unwrap_err()
                .contains("(1 a day)")
        );
        assert!(
            ask(false, &capped, today(0, 2))
                .unwrap_err()
                .contains("as many forks today")
        );
        assert_eq!(
            ask(false, &ForkPolicy::OFF, today(0, 0)),
            Err(FORKS_OFF.to_string())
        );
        // The owner is bound by none of it.
        assert_eq!(ask(true, &ForkPolicy::OFF, today(9, 9)), Ok(()));
        assert_eq!(ask(true, &capped, today(9, 9)), Ok(()));
    }

    #[test]
    fn a_fork_request_is_checked_in_order_authorization_policy_rate_words() {
        let none = ForksToday {
            by_caller: 0,
            on_work: 0,
        };
        let at_rate = REQUEST_RATE_MAX;
        let off = ForkPolicy::OFF;
        let open = ForkPolicy {
            open: true,
            ..ForkPolicy::OFF
        };
        let fork = |signed_in, reads, policy: &ForkPolicy, recent, text| {
            can_request_fork(signed_in, reads, false, policy, none, recent, text).unwrap_err()
        };
        assert_eq!(fork(false, false, &off, at_rate, ""), NOT_SIGNED_IN);
        assert_eq!(fork(true, false, &off, at_rate, ""), NODE_GONE);
        assert_eq!(fork(true, true, &off, at_rate, ""), FORKS_OFF);
        assert!(fork(true, true, &open, at_rate, "").contains("in the last hour"));
        assert_eq!(fork(true, true, &open, 0, ""), "Write something to send.");
    }

    #[test]
    fn only_an_authorized_worker_claims_and_one_claim_stands() {
        use RequestState::*;
        let mine = Claimed { by_caller: true };
        let theirs = Claimed { by_caller: false };
        let cases = [
            (Queued, Ok(()), "a queued request"),
            (mine, Ok(()), "its own claim again, as a retry"),
            (
                theirs,
                Err(REQUEST_TAKEN.to_string()),
                "another worker's claim",
            ),
            (Done, Err(REQUEST_DONE.to_string()), "an answered request"),
        ];
        for (state, want, what) in cases {
            assert_eq!(can_claim_request(false, true, state), want, "{what}");
        }
        // Authorization comes before the state, whatever it is.
        for state in [Queued, mine, theirs, Done] {
            assert_eq!(
                can_claim_request(true, false, state),
                Err(NOT_QUEUE_WORKER.to_string()),
                "a signed-in non-worker, the work's owner included"
            );
            assert_eq!(
                can_claim_request(false, false, state),
                Err(NOT_SIGNED_IN.to_string()),
                "anyone else"
            );
        }
    }

    #[test]
    fn only_the_claiming_worker_completes_or_releases() {
        use RequestState::*;
        let cases = [
            (Claimed { by_caller: true }, Ok(())),
            (Claimed { by_caller: false }, Err(REQUEST_TAKEN.to_string())),
            (Queued, Err(REQUEST_NOT_CLAIMED.to_string())),
            (Done, Err(REQUEST_DONE.to_string())),
        ];
        for (state, want) in cases {
            assert_eq!(can_finish_request(false, true, state), want, "{state:?}");
            assert_eq!(
                can_finish_request(true, false, state),
                Err(NOT_QUEUE_WORKER.to_string())
            );
            assert_eq!(
                can_finish_request(false, false, state),
                Err(NOT_SIGNED_IN.to_string())
            );
        }
    }

    #[test]
    fn an_expiry_releases_only_the_claim_it_was_set_for() {
        assert!(
            claim_has_expired(Some(100), 100),
            "the same claim, still held"
        );
        assert!(!claim_has_expired(Some(200), 100), "claimed again since");
        assert!(!claim_has_expired(None, 100), "completed or released since");
    }

    #[test]
    fn the_claim_timeout_is_a_positive_whole_number_of_seconds_or_the_default() {
        assert_eq!(claim_timeout_secs(None), CLAIM_TIMEOUT_SECS_DEFAULT);
        assert_eq!(claim_timeout_secs(Some("20")), 20);
        assert_eq!(claim_timeout_secs(Some(" 20 ")), 20);
        for bad in ["", "0", "-5", "ten", "1.5"] {
            assert_eq!(
                claim_timeout_secs(Some(bad)),
                CLAIM_TIMEOUT_SECS_DEFAULT,
                "{bad:?}"
            );
        }
    }

    #[test]
    fn only_a_worker_of_some_work_reports_itself_online() {
        assert_eq!(
            can_heartbeat(false, 1),
            Ok(()),
            "a worker's token is not signed in"
        );
        assert_eq!(can_heartbeat(false, 3), Ok(()), "a worker of several works");
        assert_eq!(
            can_heartbeat(true, 0),
            Err(NOT_A_WORKER.to_string()),
            "a signed-in reader, a work's owner included"
        );
        assert_eq!(can_heartbeat(false, 0), Err(NOT_SIGNED_IN.to_string()));
    }

    #[test]
    fn a_heartbeat_shows_its_worker_online_for_three_missed_beats() {
        assert_eq!(online_until(1_000), 1_000 + 90 * 1_000_000);
        assert_eq!(online_until(i64::MAX), i64::MAX, "no overflow");
    }
}
