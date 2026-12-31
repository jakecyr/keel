use std::{
    io, thread,
    time::{Duration, Instant},
};

// Concurrent fork/exec can briefly inherit another thread's CLOEXEC writer.
// Linux then rejects a freshly published executable with ETXTBSY until that
// unrelated child execs. Retry only this pre-execution error, never test failures.
// See https://github.com/rust-lang/rust/issues/114554.
pub(crate) fn retry_executable_busy<T>(
    mut spawn: impl FnMut() -> io::Result<T>,
    deadline: Instant,
) -> io::Result<T> {
    loop {
        match spawn() {
            #[cfg(unix)]
            Err(error)
                if error.raw_os_error() == Some(libc::ETXTBSY) && Instant::now() < deadline =>
            {
                thread::sleep(
                    Duration::from_millis(2)
                        .min(deadline.saturating_duration_since(Instant::now())),
                );
            }
            result => return result,
        }
    }
}
