pub mod agy;
pub mod automemory;
pub mod handoff;
pub mod omp;
pub mod proposal;
pub mod tasklog;
pub mod transcript;

use std::io::BufRead;
use std::path::{Path, PathBuf};

use crate::core::item::Item;
use crate::error::{Base, SmError};

/// An error raised while reading, parsing or converting the source file `path`, for an import of
/// a path the user named: one line that names the file, in a class the CLI prints as
/// `error: <line>` (a class it would print as a traceback becomes a ValueError).
pub(crate) fn file_error(path: &str, e: SmError) -> SmError {
    let printed = matches!(
        e.base,
        Base::Value | Base::Key | Base::Type | Base::Os | Base::Sqlite
    );
    if !printed {
        return SmError::value(format!("{path}: {}: {}", e.class, e.msg));
    }
    if e.msg.contains(path) {
        return e;
    }
    SmError {
        msg: format!("{path}: {}", e.msg),
        ..e
    }
}

/// The files of a folder scan with their items, and `<path>: <reason>` for each file the parser
/// refused.
pub type PathScan = (Vec<(PathBuf, Item)>, Vec<String>);

/// `parse` on each file of a folder: an error raised while reading, parsing or converting one
/// file skips that file, never the rest of the folder.
pub(crate) fn parse_each_paths(
    files: Vec<PathBuf>,
    parse: impl Fn(&Path) -> Result<Item, SmError>,
) -> PathScan {
    let (mut parsed, mut skipped) = (Vec::new(), Vec::new());
    for f in files {
        match parse(&f) {
            Ok(item) => parsed.push((f, item)),
            Err(e) => {
                let f_str = f.to_string_lossy();
                let msg = file_error(&f_str, e)
                    .msg
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                skipped.push(if msg.starts_with(f_str.as_ref()) {
                    msg
                } else {
                    format!("{f_str}: {msg}")
                });
            }
        }
    }
    (parsed, skipped)
}

/// A file read line by line, streamed, never read whole (transcripts reach 580 MB).
pub(crate) struct TextLines {
    reader: std::io::BufReader<std::fs::File>,
}

impl TextLines {
    /// Native `Path` open: an OSError names the path; a folder is IsADirectoryError.
    pub(crate) fn open_path(p: &Path) -> Result<TextLines, SmError> {
        let file = std::fs::File::open(p).map_err(|e| SmError::from_io(&e, Some(p)))?;
        if file.metadata().is_ok_and(|m| m.is_dir()) {
            return Err(SmError::is_a_directory(p));
        }
        Ok(TextLines {
            reader: std::io::BufReader::new(file),
        })
    }

    /// The next line of `open(path, encoding="utf-8", errors="replace")`, `\n` included when it
    /// had one; None at the end. Lines end at `\n`, `\r\n` or `\r`, each read as `\n`
    /// (universal newlines), and bad bytes become U+FFFD.
    pub(crate) fn next_line(&mut self) -> Result<Option<String>, SmError> {
        let io = |e: std::io::Error| SmError::from_io(&e, None);
        let mut line: Vec<u8> = Vec::new();
        loop {
            let buf = self.reader.fill_buf().map_err(io)?;
            if buf.is_empty() {
                break;
            }
            match buf.iter().position(|&b| b == b'\n' || b == b'\r') {
                None => {
                    line.extend_from_slice(buf);
                    let n = buf.len();
                    self.reader.consume(n);
                }
                Some(i) => {
                    let cr = buf[i] == b'\r';
                    line.extend_from_slice(&buf[..i]);
                    line.push(b'\n');
                    self.reader.consume(i + 1);
                    if cr && self.reader.fill_buf().map_err(io)?.first() == Some(&b'\n') {
                        self.reader.consume(1);
                    }
                    return Ok(Some(String::from_utf8_lossy(&line).into_owned()));
                }
            }
        }
        Ok(if line.is_empty() {
            None
        } else {
            Some(String::from_utf8_lossy(&line).into_owned())
        })
    }

    /// The next line of `for raw in path.open("rb")`: lines end at `\n` only, which they keep.
    pub(crate) fn next_bytes(&mut self) -> Result<Option<Vec<u8>>, SmError> {
        let mut line = Vec::new();
        let n = self
            .reader
            .read_until(b'\n', &mut line)
            .map_err(|e| SmError::from_io(&e, None))?;
        Ok((n > 0).then_some(line))
    }
}

/// A temp root with no symlink in its path, so a test's resolved paths are its literal ones:
/// on macOS `/tmp` links to `/private/tmp`; on Linux `/tmp` is a plain folder.
#[cfg(test)]
pub(crate) const TEST_TMP: &str = if cfg!(target_os = "macos") {
    "/private/tmp"
} else {
    "/tmp"
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_sort_by_parts() {
        let got = crate::core::path::sorted_pathbufs(
            ["/b/a-b/x", "/b/a/x", "/b/a", "/a"]
                .map(PathBuf::from)
                .to_vec(),
        );
        let got: Vec<&str> = got.iter().map(|p| p.to_str().unwrap()).collect();
        assert_eq!(got, ["/a", "/b/a", "/b/a/x", "/b/a-b/x"]);
    }

    #[test]
    fn text_lines_read_crlf_and_cr_as_one_newline() {
        let d = tempfile::tempdir_in(crate::sources::TEST_TMP).unwrap();
        let p = d.path().join("t.txt");
        std::fs::write(&p, b"a\r\nb\rc\n\r\nd").unwrap();
        let mut lines = TextLines::open_path(&p).unwrap();
        let mut got = Vec::new();
        while let Some(l) = lines.next_line().unwrap() {
            got.push(l);
        }
        // Python: open(p).readlines() == ['a\n', 'b\n', 'c\n', '\n', 'd']
        assert_eq!(got, ["a\n", "b\n", "c\n", "\n", "d"]);
    }

    #[test]
    fn text_lines_read_bytes_split_at_lf_only() {
        let d = tempfile::tempdir_in(crate::sources::TEST_TMP).unwrap();
        let p = d.path().join("t.bin");
        std::fs::write(&p, b"a\r\nb\rc\n\n\xffd").unwrap();
        let mut lines = TextLines::open_path(&p).unwrap();
        let mut got: Vec<Vec<u8>> = Vec::new();
        while let Some(l) = lines.next_bytes().unwrap() {
            got.push(l);
        }
        // Python: list(open(p, "rb")) == [b'a\r\n', b'b\rc\n', b'\n', b'\xffd']
        assert_eq!(got, [&b"a\r\n"[..], b"b\rc\n", b"\n", b"\xffd"]);
        let dir = TextLines::open_path(d.path());
        assert_eq!(dir.err().unwrap().class, "IsADirectoryError");
    }
}
