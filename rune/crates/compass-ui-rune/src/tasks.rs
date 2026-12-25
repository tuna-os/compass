//! Carries out [`compass_ui::task::Task`], as `app/task_adapter.rs` does for
//! Iced: effects and ready messages at once, futures on a tokio runtime.
//!
//! A chain whose first half has to wait runs off the event thread as a whole,
//! and hands its messages over when all of them are in.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use compass_ui::Message;
use compass_ui::task::{Effect, Task};
use futures_util::future::join_all;

/// Something for the event thread.
pub enum Step {
    /// A message for the launcher's state.
    Deliver(Message),
    /// Something the window does.
    Do(Effect),
    /// Work that had to wait its turn.
    Then(Task<Message>),
}

/// Hands steps to the event thread.
pub type Post = Arc<dyn Fn(Vec<Step>) + Send + Sync>;

/// Whether `task` has nothing to wait for.
fn ready(task: &Task<Message>) -> bool {
    match task {
        Task::None | Task::Done(_) | Task::Effect(_) => true,
        Task::Future(_) => false,
        Task::Batch(tasks) => tasks.iter().all(ready),
        Task::Chain(first, next) => ready(first) && ready(next),
    }
}

/// Splits `task` into what can be done now, pushed to `now`, and what has to
/// wait, spawned on `runtime`.
pub fn run(
    task: Task<Message>,
    now: &mut Vec<Step>,
    runtime: &tokio::runtime::Handle,
    post: &Post,
) {
    match task {
        Task::None => {}
        Task::Done(message) => now.push(Step::Deliver(message)),
        Task::Effect(effect) => now.push(Step::Do(effect)),
        Task::Future(future) => {
            let post = Arc::clone(post);
            runtime.spawn(async move {
                if let Some(message) = future.await {
                    post(vec![Step::Deliver(message)]);
                }
            });
        }
        Task::Batch(tasks) => {
            for task in tasks {
                run(task, now, runtime, post);
            }
        }
        Task::Chain(first, next) if ready(&first) => {
            run(*first, now, runtime, post);
            run(*next, now, runtime, post);
        }
        Task::Chain(first, next) => {
            let post = Arc::clone(post);
            runtime.spawn(async move {
                let mut steps = collect(*first).await;
                steps.push(Step::Then(*next));
                post(steps);
            });
        }
    }
}

fn collect(task: Task<Message>) -> Pin<Box<dyn Future<Output = Vec<Step>> + Send>> {
    Box::pin(async move {
        match task {
            Task::None => Vec::new(),
            Task::Done(message) => vec![Step::Deliver(message)],
            Task::Effect(effect) => vec![Step::Do(effect)],
            Task::Future(future) => future.await.map(Step::Deliver).into_iter().collect(),
            Task::Batch(tasks) => join_all(tasks.into_iter().map(collect))
                .await
                .into_iter()
                .flatten()
                .collect(),
            Task::Chain(first, next) => {
                let mut steps = collect(*first).await;
                steps.push(Step::Then(*next));
                steps
            }
        }
    })
}
