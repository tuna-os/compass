//! Scripted timelines on paused time.

use std::sync::Arc;
use std::time::Duration;

use compass::warm_up::{IDLE_FALLBACK, SETTLE, WarmUp};
use tokio::time::Instant;

/// Deferred work is due at the earlier of `SETTLE` after the first summon and
/// `IDLE_FALLBACK` after start, however many summons there are and whether
/// they come before or after anything is waiting.
#[tokio::test(start_paused = true)]
async fn warm_up_is_due_after_the_first_summon_or_the_idle_fallback() {
    // Seconds after start at which the launcher is summoned.
    let timelines: [&[u64]; 6] = [&[], &[0], &[5], &[5, 6, 29], &[29], &[45]];
    for summons in timelines {
        let gate = Arc::new(WarmUp::default());
        let start = Instant::now();
        let waiter = tokio::spawn({
            let gate = Arc::clone(&gate);
            async move {
                gate.due().await;
                Instant::now()
            }
        });
        for &at in summons {
            tokio::time::sleep_until(start + Duration::from_secs(at)).await;
            gate.summoned();
        }
        let due = waiter.await.expect("the waiter") - start;
        let expected = summons.first().map_or(IDLE_FALLBACK, |&first| {
            IDLE_FALLBACK.min(Duration::from_secs(first) + SETTLE)
        });
        assert!(
            due >= expected && due <= expected + Duration::from_millis(5),
            "summons at {summons:?}: due after {due:?}, expected {expected:?}"
        );
    }

    // A summon that nothing was waiting for yet is not lost.
    let gate = WarmUp::default();
    gate.summoned();
    let start = Instant::now();
    gate.due().await;
    assert!(start.elapsed() <= SETTLE + Duration::from_millis(5));
}
