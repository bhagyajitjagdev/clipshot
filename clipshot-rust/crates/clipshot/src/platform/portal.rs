//! Shared portal set-up.

use std::cell::RefCell;

use futures_util::FutureExt;
use futures_util::future::{LocalBoxFuture, Shared};

use crate::config;

thread_local! {
    static REGISTERED: RefCell<Option<Shared<LocalBoxFuture<'static, bool>>>> = const { RefCell::new(None) };
}

/// Registers this process with the portal's host registry under the
/// application ID, once, before any other portal call (R2). Every caller
/// waits for the same registration. Returns whether it succeeded; without
/// it the portal still works but files permissions under a guessed ID.
pub async fn ensure_registered() -> bool {
    let fut = REGISTERED.with(|cell| {
        cell.borrow_mut()
            .get_or_insert_with(|| {
                async {
                    let Ok(id) = ashpd::AppID::try_from(config::APP_ID) else {
                        return false;
                    };
                    match ashpd::register_host_app(id).await {
                        Ok(()) => true,
                        Err(err) => {
                            eprintln!("clipshot: portal registration failed: {err}");
                            false
                        }
                    }
                }
                .boxed_local()
                .shared()
            })
            .clone()
    });
    fut.await
}
