//! The one Inbox item entity's kinds (AD-28) and the step states of the
//! run journal (AD-8), so the store and the engine share one spelling.

/// What an Inbox item asks of the owner (AD-28). Only the engine creates
/// items; only `Actor::Human` resolves them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InboxKind {
    Review,
    Approval,
    Draft,
    Question,
    BudgetAsk,
    Failure,
    Proposal,
}

impl InboxKind {
    /// AD-28's seven kinds, in its order.
    pub const ALL: [InboxKind; 7] = [
        InboxKind::Review,
        InboxKind::Approval,
        InboxKind::Draft,
        InboxKind::Question,
        InboxKind::BudgetAsk,
        InboxKind::Failure,
        InboxKind::Proposal,
    ];

    /// The kind as the journal spells it.
    pub fn as_str(self) -> &'static str {
        match self {
            InboxKind::Review => "review",
            InboxKind::Approval => "approval",
            InboxKind::Draft => "draft",
            InboxKind::Question => "question",
            InboxKind::BudgetAsk => "budget_ask",
            InboxKind::Failure => "failure",
            InboxKind::Proposal => "proposal",
        }
    }

    /// The kind spelled `s`, if it is one of the seven.
    pub fn parse(s: &str) -> Option<InboxKind> {
        InboxKind::ALL.into_iter().find(|k| k.as_str() == s)
    }

    /// The kind's name in an item's words: `Review`, `Budget ask`, …
    pub fn title(self) -> &'static str {
        match self {
            InboxKind::Review => "Review",
            InboxKind::Approval => "Approval",
            InboxKind::Draft => "Draft",
            InboxKind::Question => "Question",
            InboxKind::BudgetAsk => "Budget ask",
            InboxKind::Failure => "Failure",
            InboxKind::Proposal => "Proposal",
        }
    }
}

/// What a person decided on an Inbox item (AD-28; story 3.4). Which
/// decisions an item takes depends on its kind ([`Decision::allowed_for`]);
/// story 4.3 adds a Budget ask's two; stories 4.8 and 4.10 add the
/// decisions of the kinds that take none yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Decision {
    Approve,
    Return,
    Reject,
    Answer,
    Dismiss,
    /// A Budget ask left stopped (story 4.3): the step keeps waiting.
    LeaveStopped,
    /// A Budget ask raised once (story 4.3): an amount and a confirmation.
    RaiseOnce,
    /// An Approval approved once (story 4.8, AD-15): the held call runs its
    /// stored arguments once; only in the app, with the confirm token.
    ApproveOnce,
    /// An Approval denied (story 4.8): the held call never runs; the model
    /// gets a tool error.
    Deny,
    /// A Proposal applied (story 4.10): never a plain resolve and never a
    /// tainted-origin Proposal; part 1 has no command that applies one
    /// (the apply arrives in part 2).
    Apply,
    /// Story 4.33a (AD-10, AD-15): a person re-proposed the Proposal (only
    /// through its own Human-only command): a new Proposal of the same
    /// patches, never of a lower class, replaces it.
    Repropose,
}

impl Decision {
    pub const ALL: [Decision; 11] = [
        Decision::Approve,
        Decision::Return,
        Decision::Reject,
        Decision::Answer,
        Decision::Dismiss,
        Decision::LeaveStopped,
        Decision::RaiseOnce,
        Decision::ApproveOnce,
        Decision::Deny,
        Decision::Apply,
        Decision::Repropose,
    ];

    /// The decision as the journal spells it.
    pub fn as_str(self) -> &'static str {
        match self {
            Decision::Approve => "approve",
            Decision::Return => "return",
            Decision::Reject => "reject",
            Decision::Answer => "answer",
            Decision::Dismiss => "dismiss",
            Decision::LeaveStopped => "leave_stopped",
            Decision::RaiseOnce => "raise_once",
            Decision::ApproveOnce => "approve_once",
            Decision::Deny => "deny",
            Decision::Apply => "apply",
            Decision::Repropose => "repropose",
        }
    }

    /// The decision spelled exactly `s`, if it is one.
    pub fn parse(s: &str) -> Option<Decision> {
        Decision::ALL.into_iter().find(|d| d.as_str() == s)
    }

    /// The decisions an item of `kind` takes in this version: a Review is
    /// approved, returned (with a note) or rejected; a Question is answered;
    /// a Failure is dismissed; since story 3.6b a Draft is dismissed (owner
    /// Q8: only a person, through the Human-only resolve); since story 4.3
    /// a Budget ask is left stopped or raised once; since story 4.8 an
    /// Approval is approved once or denied (no always-allow); since story
    /// 4.10 a Proposal is applied (only through its own Human-only command)
    /// or dismissed, and since story 4.33a re-proposed (its own Human-only
    /// command too).
    pub fn allowed_for(kind: InboxKind) -> &'static [Decision] {
        match kind {
            InboxKind::Review => &[Decision::Approve, Decision::Return, Decision::Reject],
            InboxKind::Question => &[Decision::Answer],
            InboxKind::Failure | InboxKind::Draft => &[Decision::Dismiss],
            InboxKind::BudgetAsk => &[Decision::LeaveStopped, Decision::RaiseOnce],
            InboxKind::Approval => &[Decision::ApproveOnce, Decision::Deny],
            InboxKind::Proposal => &[Decision::Apply, Decision::Dismiss, Decision::Repropose],
        }
    }

    /// Whether the decision carries the person's text (a return's note, a
    /// Question's answer).
    pub fn takes_note(self) -> bool {
        matches!(self, Decision::Return | Decision::Answer)
    }
}

/// What a Question offers the owner to choose (story 3.10, plan decision 1): a
/// typed choice, never parsed out of text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum QuestionChoice {
    /// End the step and the run, so the owner splits the step's input; the
    /// engine splits nothing (owner Q3 (a)).
    SplitInput,
    /// Continue the attempt on the next link of the model chain.
    UseFallback,
    /// Story 3.14 (AD-40): a fan-in runs with the branches that finished,
    /// the others listed missing.
    ContinueWithFinished,
    /// Story 3.14 (AD-40, AD-8 as amended): new attempts of only the
    /// branches that did not succeed, and the fan-in waits again.
    RetryBranches,
    /// Story 3.14 (AD-40): the fan-in and the run fail.
    FailRun,
}

impl QuestionChoice {
    pub const ALL: [QuestionChoice; 5] = [
        QuestionChoice::SplitInput,
        QuestionChoice::UseFallback,
        QuestionChoice::ContinueWithFinished,
        QuestionChoice::RetryBranches,
        QuestionChoice::FailRun,
    ];

    /// The three choices a fan-in Question offers, in order (story 3.14, D9).
    pub const FAN_IN: [QuestionChoice; 3] = [
        QuestionChoice::ContinueWithFinished,
        QuestionChoice::RetryBranches,
        QuestionChoice::FailRun,
    ];

    /// Whether the choice is one a fan-in Question offers.
    pub fn is_fan_in(self) -> bool {
        QuestionChoice::FAN_IN.contains(&self)
    }

    /// The choice as the journal spells it.
    pub fn as_str(self) -> &'static str {
        match self {
            QuestionChoice::SplitInput => "split_input",
            QuestionChoice::UseFallback => "use_fallback",
            QuestionChoice::ContinueWithFinished => "continue_with_finished",
            QuestionChoice::RetryBranches => "retry_branches",
            QuestionChoice::FailRun => "fail_run",
        }
    }

    /// The choice spelled exactly `s`, if it is one.
    pub fn parse(s: &str) -> Option<QuestionChoice> {
        QuestionChoice::ALL.into_iter().find(|c| c.as_str() == s)
    }

    /// The choice as the owner reads it.
    pub fn label(self) -> &'static str {
        match self {
            QuestionChoice::SplitInput => "Split input",
            QuestionChoice::UseFallback => "Use fallback",
            QuestionChoice::ContinueWithFinished => "Continue with the finished branches",
            QuestionChoice::RetryBranches => "Retry the failed branches",
            QuestionChoice::FailRun => "Fail the run",
        }
    }
}

/// A step attempt's state (AD-8). Story 3.14 adds `waiting_branches` (a
/// fan-in waiting for its join, AD-40); story 3.16 adds `waiting_review`
/// (a producer whose reviewed hand-off waits for its verdict, AD-42).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StepStatus {
    Queued,
    Running,
    WaitingHuman,
    WaitingBranches,
    WaitingReview,
    LoopedBack,
    Succeeded,
    Failed,
    Cancelled,
}

impl StepStatus {
    pub const ALL: [StepStatus; 9] = [
        StepStatus::Queued,
        StepStatus::Running,
        StepStatus::WaitingHuman,
        StepStatus::WaitingBranches,
        StepStatus::WaitingReview,
        StepStatus::LoopedBack,
        StepStatus::Succeeded,
        StepStatus::Failed,
        StepStatus::Cancelled,
    ];

    /// The state as the journal spells it.
    pub fn as_str(self) -> &'static str {
        match self {
            StepStatus::Queued => "queued",
            StepStatus::Running => "running",
            StepStatus::WaitingHuman => "waiting_human",
            StepStatus::WaitingBranches => "waiting_branches",
            StepStatus::WaitingReview => "waiting_review",
            StepStatus::LoopedBack => "looped_back",
            StepStatus::Succeeded => "succeeded",
            StepStatus::Failed => "failed",
            StepStatus::Cancelled => "cancelled",
        }
    }

    /// The state spelled `s`, if it is one.
    pub fn parse(s: &str) -> Option<StepStatus> {
        StepStatus::ALL.into_iter().find(|k| k.as_str() == s)
    }

    /// A final state: nothing moves the attempt on (a loop-back's re-run is
    /// a new attempt).
    pub fn is_final(self) -> bool {
        matches!(
            self,
            StepStatus::LoopedBack
                | StepStatus::Succeeded
                | StepStatus::Failed
                | StepStatus::Cancelled
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spellings_round_trip() {
        for k in InboxKind::ALL {
            assert_eq!(InboxKind::parse(k.as_str()), Some(k));
        }
        for s in StepStatus::ALL {
            assert_eq!(StepStatus::parse(s.as_str()), Some(s));
        }
        assert_eq!(InboxKind::parse("Review"), None);
        assert_eq!(StepStatus::parse("skipped"), None);
        for d in Decision::ALL {
            assert_eq!(Decision::parse(d.as_str()), Some(d));
        }
        assert_eq!(Decision::parse("Approve"), None);
    }
}
