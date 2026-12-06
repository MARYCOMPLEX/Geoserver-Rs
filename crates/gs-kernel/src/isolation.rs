//! Panic isolation (`catch_unwind`) and Rayon compute pool helpers (`KRN-11`, `KRN-13`).
//!
//! Ensures panics inside CPU-bound rendering, geometry operations, or plugin parsers
//! are caught cleanly, counted in Prometheus metrics, and converted to [`GsError::Internal`]
//! instead of crashing worker threads.

use crate::error::{GsError, GsResult};
use std::panic::{self, AssertUnwindSafe};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

/// Extract a diagnostic message from a panic payload.
#[must_use]
pub fn extract_panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_owned()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "non-string panic payload".to_owned()
    }
}

/// Execute a fallible closure inside [`panic::catch_unwind`], recording any panic
/// under the `gs_isolated_panics_total` counter and returning [`GsError::Internal`].
pub fn run_isolated<T, F>(component: &'static str, f: F) -> GsResult<T>
where
    F: FnOnce() -> GsResult<T>,
{
    match panic::catch_unwind(AssertUnwindSafe(f)) {
        Ok(res) => res,
        Err(payload) => {
            let msg = extract_panic_message(payload);
            metrics::counter!("gs_isolated_panics_total", "component" => component).increment(1);
            tracing::error!(component, panic_message = %msg, "isolated task panicked");
            Err(GsError::Internal {
                message: format!("component '{component}' panicked: {msg}"),
            })
        }
    }
}

/// Offload a CPU-bound closure onto the global Rayon thread pool with cooperative
/// cancellation checks and [`catch_unwind`](panic::catch_unwind) panic isolation (`KRN-11`).
pub async fn run_on_compute_pool<T, F>(
    component: &'static str,
    cancel_token: CancellationToken,
    work: F,
) -> GsResult<T>
where
    T: Send + 'static,
    F: FnOnce(&CancellationToken) -> GsResult<T> + Send + 'static,
{
    if cancel_token.is_cancelled() {
        return Err(GsError::Cancelled);
    }
    let (tx, rx) = oneshot::channel();
    let token_clone = cancel_token.clone();

    rayon::spawn(move || {
        if token_clone.is_cancelled() {
            let _ = tx.send(Err(GsError::Cancelled));
            return;
        }
        let outcome = run_isolated(component, || work(&token_clone));
        let _ = tx.send(outcome);
    });

    tokio::select! {
        biased;
        () = cancel_token.cancelled() => Err(GsError::Cancelled),
        res = rx => res.unwrap_or_else(|_| Err(GsError::Internal {
            message: format!("compute pool channel dropped for '{component}'"),
        })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_isolated_catches_panics() {
        let res: GsResult<()> = run_isolated("render-test", || {
            panic!("simulated raster panic");
        });
        assert!(
            matches!(res, Err(GsError::Internal { message }) if message.contains("simulated raster panic"))
        );
    }

    #[tokio::test]
    async fn compute_pool_runs_and_isolates_panic() {
        let token = CancellationToken::new();
        let val = run_on_compute_pool("math", token.clone(), |_| Ok(6 * 7))
            .await
            .unwrap();
        assert_eq!(val, 42);

        let err = run_on_compute_pool::<i32, _>("boom", token, |_| {
            panic!("boom on rayon");
        })
        .await;
        assert!(
            matches!(err, Err(GsError::Internal { message }) if message.contains("boom on rayon"))
        );
    }

    #[tokio::test]
    async fn compute_pool_aborts_immediately_when_cancelled() {
        let token = CancellationToken::new();
        token.cancel();
        let err = run_on_compute_pool("cancelled", token, |_| Ok(1)).await;
        assert!(matches!(err, Err(GsError::Cancelled)));
    }
}
