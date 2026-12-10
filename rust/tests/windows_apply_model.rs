//! Finite model of the Windows apply and restore paths. Registry writes and
//! refresh are opaque steps that can fail. Out-of-process writers are excluded.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Validate,
    CopyAssets,
    Snapshot,
    SaveBackup,
    ReadBackup,
    WriteRegistry,
    Refresh,
    RecordApplied,
    RestoreRegistry,
    RefreshRestored,
}

const APPLY_PRE: &[Step] = &[
    Step::Validate,
    Step::CopyAssets,
    Step::Snapshot,
    Step::SaveBackup,
];
const RESTORE_PRE: &[Step] = &[Step::ReadBackup, Step::Snapshot];
const MUTATE: &[Step] = &[Step::WriteRegistry, Step::Refresh, Step::RecordApplied];
const ROLLBACK: &[Step] = &[Step::RestoreRegistry, Step::RefreshRestored];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Original,
    Applied,
    Uncertain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    Unchanged,
    Committed,
    RolledBack,
    RollbackFailed,
}

fn execute(preflight: &[Step], failures: &[Step]) -> Outcome {
    if preflight.iter().any(|step| failures.contains(step)) {
        return Outcome::Unchanged;
    }
    if MUTATE.iter().all(|step| !failures.contains(step)) {
        return Outcome::Committed;
    }
    if ROLLBACK.iter().any(|step| failures.contains(step)) {
        return Outcome::RollbackFailed;
    }
    Outcome::RolledBack
}

fn transition(previous: State, result: Outcome) -> State {
    match result {
        Outcome::Unchanged | Outcome::RolledBack => previous,
        Outcome::Committed => State::Applied,
        Outcome::RollbackFailed => State::Uncertain,
    }
}

#[test]
fn all_1920_initial_state_and_failure_combinations_preserve_knowledge() {
    let mut cases = 0;
    for preflight in [APPLY_PRE, RESTORE_PRE] {
        let steps = [preflight, MUTATE, ROLLBACK].concat();
        for mask in 0..(1 << steps.len()) {
            let failures: Vec<_> = steps
                .iter()
                .copied()
                .enumerate()
                .filter_map(|(index, step)| ((mask & (1 << index)) != 0).then_some(step))
                .collect();
            let outcome = execute(preflight, &failures);
            for previous in [State::Original, State::Applied, State::Uncertain] {
                let next = transition(previous, outcome);
                let preflight_passed = mask & ((1 << preflight.len()) - 1) == 0;
                let mutation_failed = (mask >> preflight.len()) & 0b111 != 0;
                let rollback_failed = (mask >> (preflight.len() + MUTATE.len())) != 0;
                let expected = match (preflight_passed, mutation_failed, rollback_failed) {
                    (false, _, _) | (true, true, false) => previous,
                    (true, false, _) => State::Applied,
                    (true, true, true) => State::Uncertain,
                };
                assert_eq!(next, expected, "{previous:?} {failures:?}");
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 1920);
}

#[test]
fn counterexample_legacy_rollback_clears_the_uncertainty_flag() {
    let previously_unknown = transition(
        State::Original,
        execute(APPLY_PRE, &[Step::Refresh, Step::RefreshRestored]),
    );
    let result = execute(APPLY_PRE, &[Step::Refresh]);
    assert_eq!(result, Outcome::RolledBack);
    let legacy_flag = match result {
        Outcome::RolledBack | Outcome::Committed => false,
        Outcome::Unchanged => previously_unknown == State::Uncertain,
        Outcome::RollbackFailed => true,
    };
    assert!(!legacy_flag);
    assert_eq!(transition(previously_unknown, result), State::Uncertain);
}
