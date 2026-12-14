//! File handling with the sibling repos' hardening: every read goes
//! through a regular-file guard (no FIFOs, no devices; a symlink to a
//! regular file is followed for READS only, since reading through it
//! cannot modify anything), every write refuses to follow symlinks,
//! and reads are size-capped before the bytes are pulled into memory.
//!
//! On Unix the opens use `O_NONBLOCK` so even the open itself cannot hang
//! on a FIFO, then `fstat` the fd and require a regular file. On other
//! platforms the metadata check is the fallback (same as the siblings).

use std::path::{Path, PathBuf};

/// Escape characters that must never reach a terminal or a log
/// verbatim: ASCII/control characters (Cc) and Unicode format
/// characters (Cf) such as U+202E RIGHT-TO-LEFT OVERRIDE, zero-width
/// joiners, or BOM. Cf characters reorder or hide text in terminals
/// and viewers; control characters include ESC, which starts ANSI
/// sequences. Plain text passes through unchanged.
pub fn escape_unsafe_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_control()
            || matches!(c,
                '\u{00AD}' // SOFT HYPHEN
                | '\u{200B}'..='\u{200F}' // ZERO WIDTH SPACE..RLM
                | '\u{202A}'..='\u{202E}' // bidi controls incl. RLO
                | '\u{2060}'..='\u{2064}' // WORD JOINER..INVISIBLE PLUS
                | '\u{FEFF}' // ZERO WIDTH NO-BREAK SPACE / BOM
            )
        {
            out.push_str(&format!("\\u{{{:x}}}", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

/// A path rendered for an error message or a terminal print: control
/// and format characters escaped, so a maliciously named file cannot
/// inject ANSI sequences into stderr or spoof later output lines.
pub fn safe_display(path: &Path) -> String {
    escape_unsafe_text(&path.display().to_string())
}

/// A short, safe excerpt of user-supplied content (a parser line, a
/// field, a format name) for an error message: escaped, then cut to
/// 120 characters. Without the cut, one 5 MB line echoes back as
/// 5 MB of stderr (log flooding + the file's own content leaking
/// into logs); without the escape, ESC bytes in the line inject
/// terminal sequences.
pub fn snippet(s: &str) -> String {
    let esc = escape_unsafe_text(s);
    let count = esc.chars().count();
    if count <= 120 {
        esc
    } else {
        let head: String = esc.chars().take(120).collect();
        format!("{head}… (truncated, {count} chars total)")
    }
}

/// Lexically normalize a path for identity comparison (batch
/// duplicate-output detection): absolutize, drop `.`, resolve `..`
/// by popping. Does not touch the filesystem, so it works for
/// outputs that do not exist yet.
pub fn normalize_path(p: &Path) -> PathBuf {
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(p)
    };
    let mut out = PathBuf::new();
    for comp in abs.components() {
        match comp {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            c => out.push(c.as_os_str()),
        }
    }
    out
}

/// Open `path` for reading only if it is a regular file.
pub fn open_regular_file(path: &Path) -> Result<std::fs::File, String> {
    open_regular_file_inner(path)
}

#[cfg(unix)]
fn open_regular_file_inner(path: &Path) -> Result<std::fs::File, String> {
    use std::os::unix::io::FromRawFd;
    let cstr = std::ffi::CString::new(path.as_os_str().as_encoded_bytes())
        .map_err(|_| format!("path contains NUL: {}", safe_display(path)))?;
    let fd = unsafe {
        libc::open(
            cstr.as_ptr(),
            libc::O_RDONLY | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(format!(
            "cannot open {}: {}",
            safe_display(path),
            std::io::Error::last_os_error()
        ));
    }
    // SAFETY: fd is a valid, freshly opened file descriptor we own.
    let file = unsafe { std::fs::File::from_raw_fd(fd) };
    let md = file
        .metadata()
        .map_err(|e| format!("cannot stat {}: {e}", safe_display(path)))?;
    if !md.is_file() {
        return Err(format!("not a regular file: {}", safe_display(path)));
    }
    // A regular file never blocks on read; clear O_NONBLOCK for normal use.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags >= 0 {
        unsafe {
            libc::fcntl(fd, libc::F_SETFL, flags & !libc::O_NONBLOCK);
        }
    }
    Ok(file)
}

#[cfg(not(unix))]
fn open_regular_file_inner(path: &Path) -> Result<std::fs::File, String> {
    let md = std::fs::metadata(path).map_err(|e| {
        // Keep the missing-input diagnostic consistent with the Unix open path.
        let operation = if e.kind() == std::io::ErrorKind::NotFound {
            "open"
        } else {
            "stat"
        };
        format!("cannot {operation} {}: {e}", safe_display(path))
    })?;
    if !md.is_file() {
        return Err(format!("not a regular file: {}", safe_display(path)));
    }
    std::fs::File::open(path).map_err(|e| format!("cannot open {}: {e}", safe_display(path)))
}

/// Open `path` for writing only if it is (or would be) a regular file.
/// Refuses FIFOs/devices; creates the file with `create` semantics.
pub fn open_output_file(path: &Path) -> Result<std::fs::File, String> {
    open_output_file_inner(path)
}

#[cfg(unix)]
fn open_output_file_inner(path: &Path) -> Result<std::fs::File, String> {
    use std::os::unix::io::FromRawFd;
    let cstr = std::ffi::CString::new(path.as_os_str().as_encoded_bytes())
        .map_err(|_| format!("path contains NUL: {}", safe_display(path)))?;
    // O_NOFOLLOW: a symlinked output path is refused (ELOOP) instead of
    // silently truncating the symlink's target. Without it, an attacker
    // who plants a symlink at a predictable output path (shared /tmp,
    // scripted pipelines) gets an arbitrary regular-file truncation as
    // the invoking user — confirmed by the audit hunter on dxfplan,
    // fixed here from the start.
    //
    // NO O_TRUNC here: the file is truncated only after the hardlink
    // check below. With O_TRUNC, opening a hardlinked output would
    // already have destroyed the shared inode's contents before any
    // check could run (audit finding M2).
    let fd = unsafe {
        libc::open(
            cstr.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_NONBLOCK | libc::O_CLOEXEC | libc::O_NOFOLLOW,
            0o666,
        )
    };
    if fd < 0 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::ELOOP) {
            return Err(format!(
                "output path is a symlink — refusing to follow it: {}",
                safe_display(path)
            ));
        }
        return Err(format!("cannot open {}: {err}", safe_display(path)));
    }
    // SAFETY: fd is a valid, freshly opened file descriptor we own.
    let file = unsafe { std::fs::File::from_raw_fd(fd) };
    let md = file
        .metadata()
        .map_err(|e| format!("cannot stat {}: {e}", safe_display(path)))?;
    if !md.is_file() {
        return Err(format!("not a regular file: {}", safe_display(path)));
    }
    // Hardlink guard (audit finding M2): O_NOFOLLOW stops symlinks
    // but a hardlink shares the victim's inode, so O_TRUNC would
    // destroy the victim file's contents. Refuse any output with
    // more than one link, BEFORE truncating. (Residual race: a link
    // created between this check and the truncate below — the window
    // is the few instructions between them; accepted, same as the
    // siblings' TOCTOU notes.)
    {
        use std::os::unix::fs::MetadataExt;
        if md.nlink() > 1 {
            return Err(format!(
                "output path has {} hard links — refusing to truncate it: {}",
                md.nlink(),
                safe_display(path)
            ));
        }
    }
    // Now it is safe to truncate: a fresh file, or a regular file
    // owned by this path alone.
    file.set_len(0)
        .map_err(|e| format!("cannot truncate {}: {e}", safe_display(path)))?;
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags >= 0 {
        unsafe {
            libc::fcntl(fd, libc::F_SETFL, flags & !libc::O_NONBLOCK);
        }
    }
    Ok(file)
}

#[cfg(windows)]
fn check_windows_output(path: &Path, attributes: u32, links: u32) -> Result<(), String> {
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    if attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(format!(
            "output path is a symlink or reparse point: {}",
            safe_display(path)
        ));
    }
    if links != 1 {
        return Err(format!(
            "output path has {links} hard links — refusing to truncate it: {}",
            safe_display(path)
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn open_output_file_inner(path: &Path) -> Result<std::fs::File, String> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        GetFileInformationByHandle,
    };

    // Open the leaf itself, never its symlink target. No truncation until the
    // same handle has passed the regular-file, reparse and link-count checks.
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|e| format!("cannot open {}: {e}", safe_display(path)))?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: file owns the live handle for this call; info is writable and
    // uses the Win32 layout. Never use its contents on a failed query.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        let e = std::io::Error::last_os_error();
        return Err(format!("cannot inspect output {}: {e}", safe_display(path)));
    }
    check_windows_output(path, info.dwFileAttributes, info.nNumberOfLinks)?;
    if !file
        .metadata()
        .map_err(|e| format!("cannot stat {}: {e}", safe_display(path)))?
        .is_file()
    {
        return Err(format!("not a regular file: {}", safe_display(path)));
    }
    file.set_len(0)
        .map_err(|e| format!("cannot truncate {}: {e}", safe_display(path)))?;
    Ok(file)
}

#[cfg(not(any(unix, windows)))]
fn open_output_file_inner(path: &Path) -> Result<std::fs::File, String> {
    // Refuse symlinks (same rule as the Unix O_NOFOLLOW branch).
    if let Ok(md) = std::fs::symlink_metadata(path) {
        if md.file_type().is_symlink() {
            return Err(format!(
                "output path is a symlink — refusing to follow it: {}",
                safe_display(path)
            ));
        }
        if !md.is_file() {
            return Err(format!("not a regular file: {}", safe_display(path)));
        }
    }
    std::fs::File::create(path).map_err(|e| format!("cannot open {}: {e}", safe_display(path)))
}

/// True when both paths name the same file (same device+inode on Unix;
/// canonical-parent + file name elsewhere). Used to refuse writing an
/// output over its own input.
pub fn same_file(a: &Path, b: &Path) -> bool {
    same_file_inner(a, b)
}

#[cfg(unix)]
fn same_file_inner(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(ma), Ok(mb)) => ma.dev() == mb.dev() && ma.ino() == mb.ino(),
        _ => {
            // One of them does not exist yet: compare canonical parents.
            let (pa, pb) = (a.parent(), b.parent());
            match (pa, pb) {
                (Some(pa), Some(pb)) => {
                    let (ca, cb) = (std::fs::canonicalize(pa), std::fs::canonicalize(pb));
                    match (ca, cb) {
                        (Ok(ca), Ok(cb)) => {
                            ca == cb && a.file_name() == b.file_name() && a.file_name().is_some()
                        }
                        _ => false,
                    }
                }
                _ => false,
            }
        }
    }
}

#[cfg(not(unix))]
fn same_file_inner(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => {
            let (pa, pb) = (a.parent(), b.parent());
            match (pa, pb) {
                (Some(pa), Some(pb)) => {
                    let (ca, cb) = (std::fs::canonicalize(pa), std::fs::canonicalize(pb));
                    match (ca, cb) {
                        (Ok(ca), Ok(cb)) => {
                            ca == cb && a.file_name() == b.file_name() && a.file_name().is_some()
                        }
                        _ => false,
                    }
                }
                _ => false,
            }
        }
    }
}

/// Read a file as UTF-8, refusing anything larger than `max_bytes`.
/// The size check happens on the metadata before any byte is read,
/// AND the cap is enforced during the read itself: procfs/sysfs
/// regular files report size 0 in metadata but can stream much more
/// (`/proc/kallsyms` reports 0 yet reads ~10 MB), so trusting
/// metadata alone lets a size-0 file bypass the cap. `Take` bounds
/// the read to `max_bytes + 1`; anything longer is refused.
pub fn read_capped_text(path: &Path, max_bytes: u64) -> Result<String, String> {
    let f = open_regular_file(path)?;
    let md = f
        .metadata()
        .map_err(|e| format!("cannot stat {}: {e}", safe_display(path)))?;
    if md.len() > max_bytes {
        return Err(format!(
            "file too large ({} bytes, cap {} bytes): {}",
            md.len(),
            max_bytes,
            safe_display(path)
        ));
    }
    let mut buf = Vec::new();
    {
        use std::io::Read;
        let mut limited = f.take(max_bytes + 1);
        limited
            .read_to_end(&mut buf)
            .map_err(|e| format!("cannot read {}: {e}", safe_display(path)))?;
    }
    if buf.len() as u64 > max_bytes {
        return Err(format!(
            "file too large (more than {} bytes): {}",
            max_bytes,
            safe_display(path)
        ));
    }
    String::from_utf8(buf).map_err(|_| format!("not valid UTF-8: {}", safe_display(path)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_refuses_hardlink() {
        // Regression (audit M2): a hardlinked output must be refused
        // BEFORE any truncation, so the shared inode survives.
        let dir = std::env::temp_dir().join(format!("subkit-util-hardlink-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let victim = dir.join("victim.txt");
        std::fs::write(&victim, b"KEEP-ME").unwrap();
        let link = dir.join("hard-out.srt");
        std::fs::hard_link(&victim, &link).unwrap();
        let err = open_output_file(&link).expect_err("hardlinked output must be refused");
        assert!(err.contains("hard link"), "{err}");
        assert_eq!(std::fs::read(&victim).unwrap(), b"KEEP-ME");
        let _ = std::fs::remove_file(&link);
        let _ = std::fs::remove_file(&victim);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn output_truncates_existing_regular_file() {
        // The no-O_TRUNC + set_len(0) path must still overwrite a
        // normal existing file completely.
        let dir = std::env::temp_dir().join("subkit-util-trunc");
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("out.srt");
        std::fs::write(&p, b"old content that is longer than new").unwrap();
        {
            use std::io::Write as _;
            let mut f = open_output_file(&p).unwrap();
            f.write_all(b"new").unwrap();
        }
        assert_eq!(std::fs::read(&p).unwrap(), b"new");
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn snippet_truncates_and_escapes() {
        // Regression (audit M4): a 5 MB line must not echo back whole.
        let long = "x".repeat(5000);
        let s = snippet(&long);
        assert!(s.chars().count() < 200, "len {}", s.chars().count());
        assert!(s.contains("truncated"), "{s}");
        assert_eq!(snippet("plain"), "plain");
        assert_eq!(snippet("a\u{1b}[31mRED"), "a\\u{1b}[31mRED");
    }

    #[test]
    fn escape_unsafe_text_keeps_plain_text() {
        assert_eq!(escape_unsafe_text("café — ünïcode"), "café — ünïcode");
        assert!(escape_unsafe_text("bidi\u{202e}xyz").contains("\\u{202e}"));
    }

    #[test]
    fn normalize_path_resolves_dots() {
        let n = normalize_path(std::path::Path::new("a/./b/../c.srt"));
        assert!(n.ends_with("a/c.srt"), "{n:?}");
        let a = normalize_path(std::path::Path::new("x.srt"));
        let b = normalize_path(std::path::Path::new("./x.srt"));
        assert_eq!(a, b);
    }

    #[test]
    fn output_refuses_symlink() {
        let dir = std::env::temp_dir().join(format!("subkit-util-symlink-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let target = dir.join("target.txt");
        std::fs::write(&target, b"keep me").unwrap();
        let link = dir.join("link.srt");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, &link).unwrap();
        #[cfg(windows)]
        {
            use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
            let err = check_windows_output(&link, FILE_ATTRIBUTE_REPARSE_POINT, 1).unwrap_err();
            assert!(err.contains("symlink"), "{err}");
            if let Err(e) = std::os::windows::fs::symlink_file(&target, &link) {
                if e.raw_os_error() == Some(1314) {
                    println!("SUBKIT_WINDOWS_SYMLINK=NOT_RUN_PRIVILEGE_1314");
                    std::fs::remove_file(&target).unwrap();
                    std::fs::remove_dir(&dir).unwrap();
                    return;
                }
                panic!("could not create test symlink: {e}");
            }
        }
        let err = open_output_file(&link).expect_err("symlink output must be refused");
        assert!(err.contains("symlink"), "{err}");
        assert_eq!(std::fs::read(&target).unwrap(), b"keep me");
        #[cfg(windows)]
        println!("SUBKIT_WINDOWS_SYMLINK=PASS");
        let _ = std::fs::remove_file(&link);
        let _ = std::fs::remove_file(&target);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn capped_read_rejects_oversized_file() {
        let dir = std::env::temp_dir().join("subkit-util-cap");
        let _ = std::fs::create_dir_all(&dir);
        let big = dir.join("big.txt");
        std::fs::write(&big, vec![b'x'; 300]).unwrap();
        let err = read_capped_text(&big, 100).expect_err("over-cap file must be refused");
        assert!(err.contains("too large"), "{err}");
        let ok = read_capped_text(&big, 300).unwrap();
        assert_eq!(ok.len(), 300);
        let _ = std::fs::remove_file(&big);
    }

    #[test]
    fn capped_read_rejects_size_zero_streaming_file() {
        // /proc files report size 0 in metadata but stream far more
        // than the cap — the cap must be enforced during the read, not
        // just on metadata. Skipped where /proc is absent.
        let path = std::path::Path::new("/proc/kallsyms");
        if let Ok(md) = std::fs::metadata(path) {
            if md.len() == 0 {
                let err = read_capped_text(path, 1024)
                    .expect_err("size-0 file streaming >1 KiB must be refused");
                assert!(err.contains("too large"), "{err}");
            }
        }
    }

    #[test]
    fn fifo_is_not_a_regular_file() {
        #[cfg(unix)]
        {
            let dir = std::env::temp_dir().join("subkit-util-fifo");
            let _ = std::fs::create_dir_all(&dir);
            let fifo = dir.join("pipe");
            let _ = std::fs::remove_file(&fifo);
            let cstr = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
            let rc = unsafe { libc::mkfifo(cstr.as_ptr(), 0o600) };
            assert_eq!(rc, 0);
            let err = open_regular_file(&fifo).expect_err("FIFO must be refused");
            assert!(err.contains("not a regular file"), "{err}");
            let _ = std::fs::remove_file(&fifo);
        }
    }
}
