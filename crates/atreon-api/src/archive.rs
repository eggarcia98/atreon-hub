//! Walking a folder of the file explorer, for downloads and search, and
//! writing it as a ZIP archive.
//!
//! The walk applies the explorer's rules: hidden names (`.git`,
//! credential-like names, entries outside an agent folder's list) and the
//! instance's own files are left out, and a symlink is kept only when it
//! points to a file inside its folder. Linked folders are left out, so a
//! walk never loops.
//!
//! The archive is written while it is sent: entries are stored without
//! compression, with a data descriptor after each file (sizes and CRC are
//! known only once the file has been read). There is no ZIP64, so an
//! archive holds at most [`MAX_ARCHIVE_ENTRIES`] entries and
//! [`MAX_ARCHIVE_BYTES`] of file data.

use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::files::{FileError, Root};

/// The most entries (files and folders) one archive holds.
pub(crate) const MAX_ARCHIVE_ENTRIES: usize = 60_000;
/// The most file data one archive holds, below the 4 GiB ZIP limit.
pub(crate) const MAX_ARCHIVE_BYTES: u64 = 3_500 * 1024 * 1024;

/// One file or folder found by a walk.
#[derive(Debug, Clone)]
pub(crate) struct Item {
    /// The path inside the archive, `/`-separated; folders end with `/`.
    pub(crate) name: String,
    /// The file to read; `None` for a folder.
    pub(crate) path: Option<PathBuf>,
    pub(crate) size: u64,
    pub(crate) mode: u32,
    pub(crate) modified: SystemTime,
}

/// Limits of a walk; it stops with [`FileError::TooLarge`] past them.
pub(crate) struct Limits {
    pub(crate) entries: usize,
    pub(crate) bytes: u64,
}

pub(crate) const ARCHIVE_LIMITS: Limits = Limits {
    entries: MAX_ARCHIVE_ENTRIES,
    bytes: MAX_ARCHIVE_BYTES,
};

/// Walks `rel` inside `root` and appends what it finds to `out`, named
/// under `prefix` (which ends with `/` or is empty). `visit` may stop the
/// walk early by returning `false`.
pub(crate) fn walk(
    root: &Root,
    rel: &str,
    prefix: &str,
    forbidden: &[PathBuf],
    visit: &mut dyn FnMut(Item) -> Result<bool, FileError>,
) -> Result<(), FileError> {
    let dir = root.resolve(rel)?;
    if !dir.is_dir() {
        return Err(FileError::Invalid(format!("{rel} is not a folder")));
    }
    let base = root.canonical_base()?;
    let depth = dir
        .strip_prefix(&base)
        .map_or(0, |r| r.components().count());
    walk_dir(root, &base, &dir, depth, prefix, forbidden, visit).map(|_| ())
}

fn walk_dir(
    root: &Root,
    base: &Path,
    dir: &Path,
    depth: usize,
    prefix: &str,
    forbidden: &[PathBuf],
    visit: &mut dyn FnMut(Item) -> Result<bool, FileError>,
) -> Result<bool, FileError> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .map_err(|e| FileError::Io(format!("{}: {e}", dir.display())))?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| root.shows(n, depth))
        .collect();
    names.sort();
    for name in names {
        let path = dir.join(&name);
        if forbidden.iter().any(|f| path.starts_with(f)) {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        let (path, meta) = if meta.file_type().is_symlink() {
            let Ok(target) = fs::canonicalize(&path) else {
                continue;
            };
            if root.check_resolved(base, &target).is_err()
                || forbidden.iter().any(|f| target.starts_with(f))
            {
                continue;
            }
            match fs::metadata(&target) {
                // Linked folders are left out: they could loop.
                Ok(m) if m.is_file() => (target, m),
                _ => continue,
            }
        } else {
            (path, meta)
        };
        let item = Item {
            name: format!("{prefix}{name}{}", if meta.is_dir() { "/" } else { "" }),
            path: meta.is_file().then(|| path.clone()),
            size: if meta.is_file() { meta.len() } else { 0 },
            mode: meta.permissions().mode() & 0o7777,
            modified: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
        };
        if meta.is_dir() {
            let child = item.name.clone();
            if !visit(item)? {
                return Ok(false);
            }
            if !walk_dir(root, base, &path, depth + 1, &child, forbidden, visit)? {
                return Ok(false);
            }
        } else if meta.is_file() && !visit(item)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// A visitor that collects items up to `limits`.
pub(crate) fn collect_into<'a>(
    out: &'a mut Vec<Item>,
    limits: &'a Limits,
) -> impl FnMut(Item) -> Result<bool, FileError> + 'a {
    let mut bytes = 0u64;
    move |item: Item| {
        bytes += item.size;
        if out.len() >= limits.entries || bytes > limits.bytes {
            return Err(FileError::Invalid(format!(
                "the folder is too large to download: at most {} items and {} MiB",
                limits.entries,
                limits.bytes / 1024 / 1024
            )));
        }
        out.push(item);
        Ok(true)
    }
}

// ---------------------------------------------------------------------------
// ZIP

const CRC_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            k += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
};

fn crc_update(crc: u32, bytes: &[u8]) -> u32 {
    let mut c = !crc;
    for &b in bytes {
        c = CRC_TABLE[((c ^ u32::from(b)) & 0xFF) as usize] ^ (c >> 8);
    }
    !c
}

/// MS-DOS date and time, as ZIP stores them; dates before 1980 become 1980.
fn dos_time(t: SystemTime) -> (u16, u16) {
    let t = time::OffsetDateTime::from(t);
    if t.year() < 1980 {
        return (0, (1 << 5) | 1);
    }
    let time =
        (u16::from(t.hour()) << 11) | (u16::from(t.minute()) << 5) | u16::from(t.second() / 2);
    let date = (((t.year() - 1980).min(127) as u16) << 9)
        | (u16::from(u8::from(t.month())) << 5)
        | u16::from(t.day());
    (time, date)
}

struct Central {
    name: String,
    crc: u32,
    size: u32,
    offset: u32,
    time: u16,
    date: u16,
    external: u32,
    flags: u16,
}

/// Counts what passes through, for header offsets.
struct Counting<W> {
    inner: W,
    written: u64,
}

impl<W: Write> Write for Counting<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.written += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

fn too_big() -> io::Error {
    io::Error::other("the archive is over the 4 GiB ZIP limit")
}

/// Writes `items` as a ZIP archive to `out`.
pub(crate) fn write_zip(items: &[Item], out: impl Write) -> io::Result<()> {
    let mut out = Counting {
        inner: out,
        written: 0,
    };
    let mut central = Vec::with_capacity(items.len());
    let mut buf = vec![0u8; 64 * 1024];
    for item in items {
        let offset = u32::try_from(out.written).map_err(|_| too_big())?;
        let (time, date) = dos_time(item.modified);
        let dir = item.path.is_none();
        // Bit 11: UTF-8 names. Bit 3: sizes and CRC follow the data.
        let flags: u16 = if dir { 0x0800 } else { 0x0808 };
        let name = item.name.as_bytes();
        let name_len = u16::try_from(name.len()).map_err(|_| io::Error::other("name too long"))?;
        out.write_all(&0x0403_4b50u32.to_le_bytes())?;
        out.write_all(&20u16.to_le_bytes())?;
        out.write_all(&flags.to_le_bytes())?;
        out.write_all(&0u16.to_le_bytes())?; // stored
        out.write_all(&time.to_le_bytes())?;
        out.write_all(&date.to_le_bytes())?;
        out.write_all(&[0u8; 12])?; // CRC and sizes
        out.write_all(&name_len.to_le_bytes())?;
        out.write_all(&0u16.to_le_bytes())?;
        out.write_all(name)?;
        let (mut crc, mut size) = (0u32, 0u64);
        if let Some(path) = &item.path {
            let mut file = fs::File::open(path)?;
            loop {
                let n = file.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                crc = crc_update(crc, &buf[..n]);
                size += n as u64;
                out.write_all(&buf[..n])?;
            }
            let size32 = u32::try_from(size).map_err(|_| too_big())?;
            out.write_all(&0x0807_4b50u32.to_le_bytes())?;
            out.write_all(&crc.to_le_bytes())?;
            out.write_all(&size32.to_le_bytes())?;
            out.write_all(&size32.to_le_bytes())?;
        }
        let kind = if dir { 0o040_000 } else { 0o100_000 };
        central.push(Central {
            name: item.name.clone(),
            crc,
            size: u32::try_from(size).map_err(|_| too_big())?,
            offset,
            time,
            date,
            external: ((kind | item.mode) << 16) | if dir { 0x10 } else { 0 },
            flags,
        });
    }
    let start = u32::try_from(out.written).map_err(|_| too_big())?;
    for c in &central {
        out.write_all(&0x0201_4b50u32.to_le_bytes())?;
        out.write_all(&((3u16 << 8) | 20).to_le_bytes())?; // made by Unix
        out.write_all(&20u16.to_le_bytes())?;
        out.write_all(&c.flags.to_le_bytes())?;
        out.write_all(&0u16.to_le_bytes())?;
        out.write_all(&c.time.to_le_bytes())?;
        out.write_all(&c.date.to_le_bytes())?;
        out.write_all(&c.crc.to_le_bytes())?;
        out.write_all(&c.size.to_le_bytes())?;
        out.write_all(&c.size.to_le_bytes())?;
        out.write_all(&(c.name.len() as u16).to_le_bytes())?;
        out.write_all(&[0u8; 8])?; // extra, comment, disk, internal attributes
        out.write_all(&c.external.to_le_bytes())?;
        out.write_all(&c.offset.to_le_bytes())?;
        out.write_all(c.name.as_bytes())?;
    }
    let end = u32::try_from(out.written).map_err(|_| too_big())?;
    let count = u16::try_from(central.len()).map_err(|_| io::Error::other("too many entries"))?;
    out.write_all(&0x0605_4b50u32.to_le_bytes())?;
    out.write_all(&[0u8; 4])?;
    out.write_all(&count.to_le_bytes())?;
    out.write_all(&count.to_le_bytes())?;
    out.write_all(&(end - start).to_le_bytes())?;
    out.write_all(&start.to_le_bytes())?;
    out.write_all(&0u16.to_le_bytes())?;
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_matches_the_reference() {
        assert_eq!(crc_update(0, b"123456789"), 0xCBF4_3926);
        let split = crc_update(crc_update(0, b"1234"), b"56789");
        assert_eq!(split, 0xCBF4_3926);
    }
}
