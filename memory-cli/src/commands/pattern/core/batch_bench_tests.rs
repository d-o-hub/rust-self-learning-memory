//! Tests for the chunked benchmark phases (issue #1437).

use super::{PhaseTiming, chunk_sizes};
use std::time::Duration;

#[test]
fn five_operations_in_twos_run_as_two_two_one() {
    assert_eq!(chunk_sizes(5, 2), vec![2, 2, 1]);
}

#[test]
fn an_exact_multiple_never_emits_an_empty_chunk() {
    assert_eq!(chunk_sizes(6, 3), vec![3, 3]);
    assert_eq!(chunk_sizes(1, 1), vec![1]);
    assert_eq!(chunk_sizes(3, 9), vec![3]);
    assert!(chunk_sizes(0, 4).is_empty());
}

#[test]
fn a_zero_batch_size_has_no_chunks() {
    assert!(chunk_sizes(5, 0).is_empty());
}

#[test]
fn throughput_comes_from_the_measured_interval() {
    let timing = PhaseTiming {
        phase: "store",
        chunk_sizes: vec![2, 2, 1],
        elapsed: Duration::from_secs(2),
    };

    assert!((timing.throughput(4) - 2.0).abs() < 1e-9);
    assert_eq!(timing.throughput(0), 0.0);

    let idle = PhaseTiming {
        phase: "get",
        chunk_sizes: Vec::new(),
        elapsed: Duration::ZERO,
    };
    assert_eq!(idle.throughput(0), 0.0);
    assert_eq!(
        idle.throughput(5),
        0.0,
        "an unmeasured phase reports no rate"
    );
}
