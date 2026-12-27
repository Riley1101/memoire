//! The tokio runtime every AI request runs on, apart from sync's own so a
//! long run never holds up a push. A UI awaits the work from its own executor
//! with [`run`]; dropping that stops the work.

use std::future::Future;
use std::sync::OnceLock;

use crate::error::AiError;

pub(crate) fn runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("memoire-ai")
            .enable_all()
            .build()
            .expect("can't start the AI runtime")
    })
}

struct AbortOnDrop<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub async fn run<T: Send + 'static>(
    work: impl Future<Output = Result<T, AiError>> + Send + 'static,
) -> Result<T, AiError> {
    let mut task = AbortOnDrop(runtime().spawn(work));
    match (&mut task.0).await {
        Ok(result) => result,
        Err(panic) => Err(AiError::Agent(panic.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn dropping_a_request_stops_its_work() {
        let (held, released) = std::sync::mpsc::channel::<()>();
        let mut request = Box::pin(run(async move {
            let _held = held;
            tokio::time::sleep(Duration::from_secs(600)).await;
            Ok(())
        }));
        let waker = std::task::Waker::noop();
        let mut context = std::task::Context::from_waker(waker);
        assert!(request.as_mut().poll(&mut context).is_pending());
        drop(request);
        let stopped = released.recv_timeout(Duration::from_secs(5));
        assert_eq!(
            stopped,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        );
    }
}
