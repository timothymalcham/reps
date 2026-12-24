//! The three functions the WebAssembly module exports.
//!
//! To make a call, a binding:
//!
//! 1. asks for `reps_alloc(len)` bytes and writes the request there, as
//!    UTF-8 JSON;
//! 2. calls `reps_call(pointer, len)`, which returns the response's length;
//! 3. reads that many bytes of UTF-8 JSON from `reps_response()`.
//!
//! The module frees the request itself and keeps the response until the
//! next call, so a binding never frees anything. Calls must not overlap.

use std::cell::RefCell;

thread_local! {
    static RESPONSE: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// Reserves `len` bytes for a request. Pass the pointer to [`reps_call`]
/// exactly once.
#[no_mangle]
pub extern "C" fn reps_alloc(len: usize) -> *mut u8 {
    Box::into_raw(vec![0u8; len].into_boxed_slice()).cast()
}

/// Answers the request at `pointer` and returns the length of the response,
/// which [`reps_response`] then points to.
///
/// # Safety
///
/// `pointer` must come from `reps_alloc(len)` with the same `len`, and must
/// not be used again afterwards.
#[no_mangle]
pub unsafe extern "C" fn reps_call(pointer: *mut u8, len: usize) -> usize {
    // SAFETY: the caller got `pointer` from `reps_alloc(len)`, which leaked
    // a boxed slice of exactly `len` bytes, and hands it back once.
    let request = unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(pointer, len)) };
    let response = match std::str::from_utf8(&request) {
        Ok(request) => crate::call(request),
        Err(_) => r#"{"error":"the request is not UTF-8"}"#.to_owned(),
    };
    RESPONSE.with(|slot| {
        let mut slot = slot.borrow_mut();
        *slot = response.into_bytes();
        slot.len()
    })
}

/// Where the response to the latest [`reps_call`] is. Valid until the next
/// call.
#[no_mangle]
pub extern "C" fn reps_response() -> *const u8 {
    RESPONSE.with(|slot| slot.borrow().as_ptr())
}
