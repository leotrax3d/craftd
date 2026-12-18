//! Validation of user-supplied paths and file names.
//!
//! Paths come from the client as `/`-separated strings relative to the
//! server's data directory (`""` is the directory itself). They are already
//! percent-decoded exactly once by axum (query string or JSON body); this
//! module never decodes again, so `%2e%2e` arriving here is a literal name.

use super::FileError;

/// Longest accepted path in bytes.
pub const MAX_PATH_BYTES: usize = 4096;
/// Longest accepted single name in bytes (Linux `NAME_MAX`).
pub const MAX_NAME_BYTES: usize = 255;
/// Deepest accepted path.
pub const MAX_DEPTH: usize = 64;

/// A validated path relative to a server's root: no absolute paths, no `.`
/// or `..`, no empty components, no backslashes, NUL or control characters.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RelPath(Vec<String>);

impl RelPath {
    pub fn parse(raw: &str) -> Result<Self, FileError> {
        if raw.is_empty() {
            return Ok(Self::default());
        }
        if raw.len() > MAX_PATH_BYTES {
            return Err(FileError::InvalidPath("path too long"));
        }
        if raw.starts_with('/') {
            return Err(FileError::InvalidPath("absolute paths are not allowed"));
        }
        if raw.contains('\\') {
            return Err(FileError::InvalidPath("backslashes are not allowed"));
        }
        if raw.chars().any(char::is_control) {
            return Err(FileError::InvalidPath("control characters are not allowed"));
        }
        let parts: Vec<String> = raw.split('/').map(str::to_string).collect();
        if parts.len() > MAX_DEPTH {
            return Err(FileError::InvalidPath("path too deep"));
        }
        for part in &parts {
            match part.as_str() {
                "" => return Err(FileError::InvalidPath("empty path component")),
                "." | ".." => return Err(FileError::InvalidPath("`.` and `..` are not allowed")),
                p if p.len() > MAX_NAME_BYTES => {
                    return Err(FileError::InvalidPath("name too long"))
                }
                _ => {}
            }
        }
        Ok(Self(parts))
    }

    pub fn is_root(&self) -> bool {
        self.0.is_empty()
    }

    pub fn components(&self) -> &[String] {
        &self.0
    }

    /// Parent components and the final name; `None` for the root.
    pub fn split_last(&self) -> Option<(&[String], &str)> {
        self.0
            .split_last()
            .map(|(last, parent)| (parent, last.as_str()))
    }

    /// The path joined with `/`, as shown to users and in the audit log.
    pub fn display(&self) -> String {
        self.0.join("/")
    }
}

/// Rules for names craftd creates (uploads, new folders, rename targets,
/// new files): the [`RelPath`] component rules plus a conservative charset
/// that works on every common filesystem and in shell-free tooling. Names
/// that already exist on disk are not held to this.
pub fn validate_new_name(name: &str) -> Result<(), FileError> {
    let bad = name.is_empty()
        || name.len() > MAX_NAME_BYTES
        || name == "."
        || name == ".."
        || name.starts_with(char::is_whitespace)
        || name.ends_with(char::is_whitespace)
        || name.chars().any(|c| {
            c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        });
    if bad {
        Err(FileError::InvalidName)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_normal_paths() {
        assert!(RelPath::parse("").expect("root").is_root());
        let p = RelPath::parse("plugins/Essentials/config.yml").expect("ok");
        assert_eq!(p.components().len(), 3);
        assert_eq!(p.display(), "plugins/Essentials/config.yml");
        let (parent, name) = p.split_last().expect("not root");
        assert_eq!(parent, ["plugins", "Essentials"]);
        assert_eq!(name, "config.yml");
        // Percent signs are literal: decoding happened once already.
        assert!(RelPath::parse("%2e%2e").is_ok());
        assert!(RelPath::parse("..%2f..%2fetc").is_ok());
        assert!(RelPath::parse(".hidden/..file").is_ok());
    }

    #[test]
    fn rejects_traversal_and_odd_input() {
        for bad in [
            "..",
            "../x",
            "a/../../x",
            "a/..",
            "./a",
            "a/./b",
            "/etc/passwd",
            "/",
            "a//b",
            "a/",
            "a\\..\\b",
            "..\\x",
            "a\0b",
            "a\nb",
            "a\u{7f}b",
        ] {
            assert!(RelPath::parse(bad).is_err(), "{bad:?}");
        }
        assert!(RelPath::parse(&"a/".repeat(MAX_DEPTH + 1)).is_err());
        assert!(RelPath::parse(&"x".repeat(MAX_NAME_BYTES + 1)).is_err());
        assert!(RelPath::parse(&"x".repeat(MAX_PATH_BYTES + 1)).is_err());
    }

    #[test]
    fn new_name_charset() {
        for ok in ["world", "my plugin.jar", "Ünïcødé.txt", ".env", "a.b-c_d"] {
            assert!(validate_new_name(ok).is_ok(), "{ok}");
        }
        for bad in [
            "", ".", "..", " lead", "trail ", "a/b", "a\\b", "c:", "a*", "a?", "a\"", "<a>", "a|b",
            "a\tb", "a\0",
        ] {
            assert!(validate_new_name(bad).is_err(), "{bad:?}");
        }
        assert!(validate_new_name(&"x".repeat(256)).is_err());
    }
}
