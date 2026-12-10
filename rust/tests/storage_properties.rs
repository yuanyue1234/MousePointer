use mousepointer::{
    inf::CURSOR_SCHEME_ORDER,
    scheme_store::{self, SchemeError},
};
use proptest::prelude::*;
use std::{sync::Barrier, thread, time::Duration};

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]

    #[test]
    fn concurrent_saves_of_one_revision_publish_exactly_one_name(writers in 2usize..=8) {
        let library = tempfile::tempdir().unwrap();
        let root = library.path();
        let timeout = Duration::from_secs(5);
        let start = scheme_store::create_scheme(root, "stable", "original", CURSOR_SCHEME_ORDER, timeout)
            .unwrap();
        let gate = Barrier::new(writers);
        let results = thread::scope(|scope| {
            let attempts: Vec<_> = (0..writers).map(|index| {
                let gate = &gate;
                scope.spawn(move || {
                    gate.wait();
                    scheme_store::rename_scheme_display(
                        root, "stable", &format!("candidate-{index}"), CURSOR_SCHEME_ORDER,
                        Some(start.revision), timeout,
                    )
                })
            }).collect();
            attempts.into_iter().map(|attempt| attempt.join().unwrap()).collect::<Vec<_>>()
        });
        let winners: Vec<_> = results.iter().filter_map(|result| result.as_ref().ok()).collect();
        prop_assert_eq!(winners.len(), 1);
        for error in results.iter().filter_map(|result| result.as_ref().err()) {
            let conflict = matches!(error, SchemeError::Conflict(_));
            prop_assert!(conflict, "{error}");
        }
        let final_snapshot = scheme_store::load_scheme(root, "stable", CURSOR_SCHEME_ORDER).unwrap();
        prop_assert_eq!(final_snapshot.revision, start.revision + 1);
        prop_assert_eq!(final_snapshot.name.as_str(), winners[0].name.as_str());
    }
}
