use std::ffi::OsString;
use std::fs::{self, Metadata};
use std::io;
use std::path::{Path, PathBuf};

use crate::tree::{Kind, disk_size};

/// A directory entry with what the scanner needs to know about it.
pub struct Entry {
    pub name: OsString,
    /// `None` for symlinks.
    pub kind: Option<Kind>,
    /// Bytes allocated on disk.
    pub size: u64,
    /// (device, inode) of a file with more than one hard link.
    pub shared: Option<(u64, u64)>,
}

/// An entry that couldn't be read, with the path to report it under.
pub type EntryResult = Result<Entry, (PathBuf, io::Error)>;

/// Lists `dir`. On macOS this reads entries and their metadata in batches
/// with `getattrlistbulk`, rather than a `lstat` call per entry.
pub fn read_dir(dir: &Path) -> io::Result<Box<dyn Iterator<Item = EntryResult>>> {
    #[cfg(target_os = "macos")]
    if let Some(entries) = bulk::Entries::open(dir)? {
        return Ok(Box::new(entries));
    }
    portable(dir)
}

fn portable(dir: &Path) -> io::Result<Box<dyn Iterator<Item = EntryResult>>> {
    let dir_path = dir.to_owned();
    Ok(Box::new(fs::read_dir(dir)?.map(move |entry| {
        let entry = entry.map_err(|e| (dir_path.clone(), e))?;
        let meta = entry.metadata().map_err(|e| (entry.path(), e))?;
        Ok(Entry::from_metadata(entry.file_name(), &meta))
    })))
}

impl Entry {
    fn from_metadata(name: OsString, meta: &Metadata) -> Self {
        let kind = (!meta.is_symlink()).then(|| Kind::from_metadata(meta));
        Entry { name, kind, size: disk_size(meta), shared: shared_id(meta) }
    }
}

#[cfg(unix)]
fn shared_id(meta: &Metadata) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    (meta.nlink() > 1 && !meta.is_dir()).then(|| (meta.dev(), meta.ino()))
}

#[cfg(not(unix))]
fn shared_id(_meta: &Metadata) -> Option<(u64, u64)> {
    None
}

#[cfg(target_os = "macos")]
mod bulk {
    use std::ffi::{CString, OsStr, OsString};
    use std::io;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Path, PathBuf};

    use libc::{
        ATTR_BIT_MAP_COUNT, ATTR_CMN_DEVID, ATTR_CMN_FILEID, ATTR_CMN_NAME, ATTR_CMN_OBJTYPE,
        ATTR_CMN_RETURNED_ATTRS, ATTR_DIR_ALLOCSIZE, ATTR_FILE_ALLOCSIZE, ATTR_FILE_LINKCOUNT, attrlist,
    };

    use super::{Entry, EntryResult};
    use crate::tree::Kind;

    // Missing from the libc crate; values from <sys/attr.h> and <sys/vnode.h>.
    const ATTR_CMN_ERROR: u32 = 0x2000_0000;
    const VREG: u32 = 1;
    const VDIR: u32 = 2;
    const VLNK: u32 = 5;

    const BUFFER_SIZE: usize = 32 * 1024;

    /// Entries of one directory, fetched a buffer at a time.
    pub struct Entries {
        dir: PathBuf,
        fd: OwnedFd,
        buffer: Vec<u8>,
        /// Records left in `buffer`, starting at byte `pos`.
        left: usize,
        pos: usize,
        done: bool,
    }

    impl Entries {
        /// `None` if the filesystem doesn't support bulk reads.
        pub fn open(dir: &Path) -> io::Result<Option<Self>> {
            let path = CString::new(dir.as_os_str().as_bytes())?;
            let fd = unsafe { libc::open(path.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC) };
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            let fd = unsafe { OwnedFd::from_raw_fd(fd) };
            let mut entries =
                Entries { dir: dir.to_owned(), fd, buffer: vec![0; BUFFER_SIZE], left: 0, pos: 0, done: false };
            match entries.fill() {
                Ok(()) => Ok(Some(entries)),
                Err(e) if matches!(e.raw_os_error(), Some(libc::ENOTSUP | libc::EINVAL)) => Ok(None),
                Err(e) => Err(e),
            }
        }

        fn fill(&mut self) -> io::Result<()> {
            let mut request = attrlist {
                bitmapcount: ATTR_BIT_MAP_COUNT,
                reserved: 0,
                commonattr: ATTR_CMN_RETURNED_ATTRS
                    | ATTR_CMN_ERROR
                    | ATTR_CMN_NAME
                    | ATTR_CMN_DEVID
                    | ATTR_CMN_OBJTYPE
                    | ATTR_CMN_FILEID,
                volattr: 0,
                dirattr: ATTR_DIR_ALLOCSIZE,
                fileattr: ATTR_FILE_LINKCOUNT | ATTR_FILE_ALLOCSIZE,
                forkattr: 0,
            };
            let count = unsafe {
                libc::getattrlistbulk(
                    self.fd.as_raw_fd(),
                    (&raw mut request).cast(),
                    self.buffer.as_mut_ptr().cast(),
                    self.buffer.len(),
                    0,
                )
            };
            if count < 0 {
                return Err(io::Error::last_os_error());
            }
            self.left = count as usize;
            self.pos = 0;
            self.done = count == 0;
            Ok(())
        }

        /// Decodes the record at `pos`. Fields come in a fixed order, each
        /// present only if its bit is set in the record's returned set.
        fn decode(&mut self) -> EntryResult {
            let record = Record { bytes: &self.buffer[self.pos..] };
            self.pos += record.u32(0) as usize;
            self.left -= 1;

            let (common, dir_attrs, file_attrs) = (record.u32(4), record.u32(12), record.u32(16));
            let mut at = 24;
            let mut take = |bit: u32, set: u32, width: usize| {
                let start = at;
                if set & bit != 0 {
                    at += width;
                    Some(start)
                } else {
                    None
                }
            };
            let error = take(ATTR_CMN_ERROR, common, 4).map_or(0, |at| record.u32(at));
            let name = take(ATTR_CMN_NAME, common, 8).map(|at| record.name(at)).unwrap_or_default();
            let device = take(ATTR_CMN_DEVID, common, 4).map_or(0, |at| record.u32(at));
            let object_type = take(ATTR_CMN_OBJTYPE, common, 4).map_or(0, |at| record.u32(at));
            let file_id = take(ATTR_CMN_FILEID, common, 8).map_or(0, |at| record.u64(at));
            let dir_size = take(ATTR_DIR_ALLOCSIZE, dir_attrs, 8).map(|at| record.u64(at));
            let links = take(ATTR_FILE_LINKCOUNT, file_attrs, 4).map_or(1, |at| record.u32(at));
            let file_size = take(ATTR_FILE_ALLOCSIZE, file_attrs, 8).map(|at| record.u64(at));

            if error != 0 {
                return Err((self.dir.join(&name), io::Error::from_raw_os_error(error as i32)));
            }
            let kind = match object_type {
                VLNK => None,
                VDIR => Some(Kind::Dir),
                VREG => Some(Kind::File),
                _ => Some(Kind::Other),
            };
            let shared = (links > 1 && kind != Some(Kind::Dir)).then_some((u64::from(device), file_id));
            let size = file_size.or(dir_size).unwrap_or(0);
            Ok(Entry { name, kind, size, shared })
        }
    }

    impl Iterator for Entries {
        type Item = EntryResult;

        fn next(&mut self) -> Option<EntryResult> {
            while self.left == 0 {
                if self.done {
                    return None;
                }
                if let Err(e) = self.fill() {
                    self.done = true;
                    return Some(Err((self.dir.clone(), e)));
                }
            }
            Some(self.decode())
        }
    }

    /// One packed record. Fields are only 4-byte aligned, so they're read
    /// byte-wise.
    struct Record<'a> {
        bytes: &'a [u8],
    }

    impl Record<'_> {
        fn u32(&self, at: usize) -> u32 {
            u32::from_ne_bytes(self.bytes[at..at + 4].try_into().unwrap())
        }

        fn u64(&self, at: usize) -> u64 {
            u64::from_ne_bytes(self.bytes[at..at + 8].try_into().unwrap())
        }

        /// An `attrreference_t` at `at`: an offset from itself to a
        /// NUL-terminated name, and the name's length including the NUL.
        fn name(&self, at: usize) -> OsString {
            let start = (at as i64 + i64::from(self.u32(at) as i32)) as usize;
            let len = (self.u32(at + 4) as usize).saturating_sub(1);
            OsStr::from_bytes(&self.bytes[start..start + len]).to_os_string()
        }
    }
}
