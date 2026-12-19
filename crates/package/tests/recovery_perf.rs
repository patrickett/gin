use std::hint::black_box;
use std::time::Instant;

use package::check_recovering;
use typecheck::{Limits, check_module_files_diagnostic};

fn sample(mut check: impl FnMut()) -> f64 {
    let start = Instant::now();
    for _ in 0..10 {
        check();
    }
    start.elapsed().as_secs_f64() * 100.0
}

#[test]
#[ignore = "performance; run in release mode with --ignored --nocapture"]
fn successful_recovery_checks_reuse_the_loaded_ast() {
    for functions in [100, 250] {
        let source: String = (0..functions)
            .map(|index| format!("f{index}() in 0 to 9: {}\n", index % 10))
            .collect();
        let files = vec![parser::parse_strict(&source).unwrap()];
        let limits = Limits {
            work_max: 10_000_000,
            ..Limits::default()
        };
        let direct = || {
            black_box(
                check_module_files_diagnostic("app", &files, &[], &[], limits.clone()).unwrap(),
            );
        };
        let recovering = || {
            let result = check_recovering("app", &files, &[], &[], limits.clone(), 0, &[]);
            assert!(result.failures.is_empty());
            assert!(result.checked.is_some());
            black_box(result);
        };
        direct();
        recovering();
        let mut direct_ms = Vec::new();
        let mut recovering_ms = Vec::new();
        for index in 0..21 {
            if index % 2 == 0 {
                direct_ms.push(sample(direct));
                recovering_ms.push(sample(recovering));
            } else {
                recovering_ms.push(sample(recovering));
                direct_ms.push(sample(direct));
            }
        }
        direct_ms.sort_by(f64::total_cmp);
        recovering_ms.sort_by(f64::total_cmp);
        let ratio = recovering_ms[10] / direct_ms[10];
        println!(
            "functions={functions} direct_ms(min/median/max)={:.4}/{:.4}/{:.4} \
             recovery_ms(min/median/max)={:.4}/{:.4}/{:.4} ratio={ratio:.3}",
            direct_ms[0],
            direct_ms[10],
            direct_ms[20],
            recovering_ms[0],
            recovering_ms[10],
            recovering_ms[20],
        );
        assert!(ratio < 1.25, "unnecessary recovery overhead: {ratio:.3}x");
    }
}
