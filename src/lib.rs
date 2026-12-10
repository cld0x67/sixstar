#[forbid(unsafe_code)]
pub mod engine;
#[forbid(unsafe_code)]
pub mod ui;

/// What `build.rs` generates from `ui/*.slint`, and nothing else: the generated code allows
/// `unsafe_code` for itself, which does not compile under a `forbid`.
#[expect(
    clippy::clone_on_ref_ptr,
    clippy::unwrap_used,
    let_underscore_drop,
    missing_debug_implementations,
    unreachable_pub,
    reason = "generated code"
)]
mod markup {
    slint::include_modules!();
}
