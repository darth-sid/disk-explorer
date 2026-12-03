use std::borrow::Cow;
use std::ffi::OsStr;
use std::io::{self, Write};
use std::sync::Mutex;

use crate::tree::Kind;

/// Writes one node per line as nodes complete, so every child precedes its
/// parent. A node's id is its 0-based line number:
///
/// ```text
/// f4096 main.rs        kind letter, size, name
/// d12288:1,1,1 src     directories also list their children
/// ```
///
/// Children are listed as gaps between line numbers, newest first: the first
/// gap is back from the directory's own line, each later one back from the
/// previous child. Sequential scans keep these gaps small.
pub struct Output<W> {
    state: Mutex<State<W>>,
}

struct State<W> {
    out: W,
    next_line: u64,
    /// The first write error; reported by `finish` so callers needn't thread
    /// it through the scan.
    error: Option<io::Error>,
}

impl<W: Write> Output<W> {
    pub fn new(out: W) -> Self {
        Output { state: Mutex::new(State { out, next_line: 0, error: None }) }
    }

    pub fn leaf(&self, kind: Kind, size: u64, name: &OsStr) -> u64 {
        self.write_line(name, |out, _| write!(out, "{}{size}", kind.code()))
    }

    pub fn dir(&self, size: u64, mut children: Vec<u64>, name: &OsStr) -> u64 {
        children.sort_unstable_by(|a, b| b.cmp(a));
        self.write_line(name, |out, line| {
            write!(out, "d{size}:")?;
            let mut prev = line;
            for (i, &child) in children.iter().enumerate() {
                if i > 0 {
                    out.write_all(b",")?;
                }
                write!(out, "{}", prev - child)?;
                prev = child;
            }
            Ok(())
        })
    }

    pub fn finish(self) -> io::Result<W> {
        let state = self.state.into_inner().unwrap();
        match state.error {
            Some(e) => Err(e),
            None => Ok(state.out),
        }
    }

    fn write_line(&self, name: &OsStr, head: impl FnOnce(&mut W, u64) -> io::Result<()>) -> u64 {
        let mut guard = self.state.lock().unwrap();
        let state = &mut *guard;
        let line = state.next_line;
        state.next_line += 1;
        if state.error.is_none() {
            let result = head(&mut state.out, line)
                .and_then(|_| state.out.write_all(b" "))
                .and_then(|_| write_escaped(&mut state.out, &name_bytes(name)))
                .and_then(|_| state.out.write_all(b"\n"));
            state.error = result.err();
        }
        line
    }
}

/// Names may contain any byte but `/` and NUL, so only newline and the escape
/// character itself need escaping to keep one node per line.
fn write_escaped(out: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    let mut start = 0;
    for (i, &b) in bytes.iter().enumerate() {
        let escaped: &[u8] = match b {
            b'\n' => b"\\n",
            b'\\' => b"\\\\",
            _ => continue,
        };
        out.write_all(&bytes[start..i])?;
        out.write_all(escaped)?;
        start = i + 1;
    }
    out.write_all(&bytes[start..])
}

#[cfg(unix)]
fn name_bytes(name: &OsStr) -> Cow<'_, [u8]> {
    use std::os::unix::ffi::OsStrExt;
    Cow::Borrowed(name.as_bytes())
}

#[cfg(not(unix))]
fn name_bytes(name: &OsStr) -> Cow<'_, [u8]> {
    match name.to_string_lossy() {
        Cow::Borrowed(s) => Cow::Borrowed(s.as_bytes()),
        Cow::Owned(s) => Cow::Owned(s.into_bytes()),
    }
}
