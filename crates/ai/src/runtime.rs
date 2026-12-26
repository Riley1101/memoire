//! The tokio runtime every AI request runs on, apart from sync's own so a
//! long run never holds up a push. A UI awaits the work from its own executor
//! with [`run`].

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

pub async fn run<T: Send + 'static>(
    work: impl Future<Output = Result<T, AiError>> + Send + 'static,
) -> Result<T, AiError> {
    match runtime().spawn(work).await {
        Ok(result) => result,
        Err(panic) => Err(AiError::Agent(panic.to_string())),
    }
}
