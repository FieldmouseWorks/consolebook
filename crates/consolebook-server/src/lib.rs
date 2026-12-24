//! Consolebook server library.
//!
//! The binary in `main.rs` is a thin command-line wrapper; everything it does
//! lives here so integration tests exercise the same code paths operators use.

pub mod acknowledgments;
pub mod amendments;
pub mod assignments;
pub mod audit;
pub mod backup;
pub mod backup_copy;
pub mod canonical;
pub mod capabilities;
mod closed_vocabulary;
pub mod data_dir;
pub mod disposition_evidence;
pub mod disposition_recovery;
pub mod doctor;
pub mod draft_access;
pub mod draft_content;
pub mod draft_review;
pub mod drafts_http;
pub mod enrollments;
pub mod evaluation_drafts;
pub mod export_stream;
pub mod export_verify;
pub mod exports_http;
pub mod finalization;
pub mod getting_started;
pub mod http;
pub mod installation_export;
pub mod installation_verify;
pub mod lifecycle;
pub mod notices;
pub mod packet_verify;
pub mod program_export;
pub mod programs;
pub mod programs_http;
pub mod public_url;
pub mod record_envelope;
pub mod record_export;
pub mod record_pdf;
pub mod restore;
pub mod scheduler;
pub mod secrets;
pub mod serve_lock;
pub mod session_membership;
pub mod session_time;
pub mod sessions;
pub mod setup;
pub mod storage;
pub mod summaries;
pub mod task_signoffs;
pub mod trainee_packet;
pub mod training_http;
pub mod training_sessions;
pub mod users;
pub mod web_assets;
pub mod zip_container;

/// Version of the running build, as reported by `/api/health` and `doctor`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The source commit this binary was built from, recorded by `build.rs`
/// (ADR 0022): a release build pins it with `CONSOLEBOOK_BUILD_COMMIT`;
/// otherwise it is the checkout's `HEAD`, or `unknown` without git.
pub const BUILD_COMMIT: &str = env!("CONSOLEBOOK_BUILD_COMMIT");

/// Version and commit together, as `--version` and the startup log show them.
pub const BUILD_IDENTITY: &str = concat!(
    env!("CARGO_PKG_VERSION"),
    " (",
    env!("CONSOLEBOOK_BUILD_COMMIT"),
    ")"
);

pub mod retention;
pub mod retention_http;
