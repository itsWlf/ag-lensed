// Lens references: `pack:<id>/<path under the pack's lenses/>`, `user:<path under the user lenses/>`, or a path under the built in lenses/.
// A reference is checked before the file system is touched: no `..` or `.` part, no absolute path, no drive letter, no backslash, no colon after the prefix.
// Pack ids and pack file names are lower case, so a reference that resolves on Windows resolves on a Linux render node; a pack reference is read without case.

use crate::LibraryError;

/// A parsed lens reference.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum LensRef {
    /// A path under the built in lenses/.
    Builtin(String),
    /// A lens of a pack: the pack id and the path under the pack's lenses/.
    Pack { id: String, file: String },
    /// A lens under the user lenses/ ("My lenses").
    User(String),
}

/// Whether `text` is a pack or user reference, the forms a scene or a command line takes in place of a file path.
pub fn is_reference(text: &str) -> bool {
    text.starts_with("pack:") || text.starts_with("user:")
}

impl LensRef {
    /// Parses a reference; text without a `pack:` or `user:` prefix is a built in path.
    pub fn parse(text: &str) -> Result<LensRef, LibraryError> {
        let bad = |reason: &str| LibraryError::BadReference { reference: text.to_string(), reason: reason.to_string() };
        if let Some(rest) = text.strip_prefix("pack:") {
            let rest = rest.to_lowercase();
            let (id, file) = rest.split_once('/').ok_or_else(|| bad("expected pack:<pack id>/<file>"))?;
            if !valid_pack_id(id) {
                return Err(bad("a pack id is 3 to 64 of a to z, 0 to 9, dots, and dashes, starting with a letter or digit"));
            }
            check_path(file, true).map_err(|r| bad(&r))?;
            Ok(LensRef::Pack { id: id.to_string(), file: file.to_string() })
        } else if let Some(rest) = text.strip_prefix("user:") {
            check_path(rest, false).map_err(|r| bad(&r))?;
            Ok(LensRef::User(rest.to_string()))
        } else {
            let rest = text.strip_prefix("lenses/").unwrap_or(text);
            check_path(rest, false).map_err(|r| bad(&r))?;
            Ok(LensRef::Builtin(rest.to_string()))
        }
    }

    /// The pack id of a pack reference.
    pub fn pack_id(&self) -> Option<&str> {
        match self {
            LensRef::Pack { id, .. } => Some(id),
            _ => None,
        }
    }
}

impl std::fmt::Display for LensRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LensRef::Builtin(p) => f.write_str(p),
            LensRef::Pack { id, file } => write!(f, "pack:{id}/{file}"),
            LensRef::User(p) => write!(f, "user:{p}"),
        }
    }
}

/// Whether `id` is a pack id: 3 to 64 of a to z, 0 to 9, `.`, and `-`, starting with a letter or digit and not ending with `.`.
pub fn valid_pack_id(id: &str) -> bool {
    let b = id.as_bytes();
    (3..=64).contains(&b.len())
        && b[0].is_ascii_alphanumeric()
        && !b[0].is_ascii_uppercase()
        && b.iter().all(|&c| c.is_ascii_digit() || c.is_ascii_lowercase() || c == b'.' || c == b'-')
        && !id.ends_with('.')
        && !reserved_name(id)
}

// Device names Windows reserves in every folder, with or without an extension.
fn reserved_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).to_ascii_lowercase();
    matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
        || ((stem.starts_with("com") || stem.starts_with("lpt")) && stem.len() == 4 && stem.as_bytes()[3].is_ascii_digit())
}

/// Whether `name` is one part of a lower case pack path: a to z, 0 to 9, `.`, `_`, and `-`, not starting or ending with `.`, and not a name Windows reserves.
pub fn valid_pack_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name.bytes().all(|c| c.is_ascii_digit() || c.is_ascii_lowercase() || c == b'.' || c == b'_' || c == b'-')
        && !name.starts_with('.')
        && !name.ends_with('.')
        && !reserved_name(name)
}

/// Checks a relative path of a reference or an archive entry: forward slashes, no empty, `.`, or `..` part, no drive letter, no colon, no backslash, no leading slash.
/// With `lower`, every part is also a lower case pack name (valid_pack_name).
pub fn check_path(path: &str, lower: bool) -> Result<(), String> {
    if path.is_empty() {
        return Err("the path is empty".into());
    }
    if path.contains('\\') {
        return Err("a backslash is not allowed; use forward slashes".into());
    }
    if path.starts_with('/') {
        return Err("an absolute path is not allowed".into());
    }
    if path.contains(':') {
        return Err("a drive letter or colon is not allowed".into());
    }
    if path.chars().any(char::is_control) {
        return Err("a control character is not allowed".into());
    }
    for part in path.split('/') {
        match part {
            "" => return Err("an empty path part is not allowed".into()),
            "." | ".." => return Err("a . or .. path part is not allowed".into()),
            p if lower && !valid_pack_name(p) => return Err(format!("{p:?} is not a lower case name of a to z, 0 to 9, dots, underscores, and dashes")),
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references_parse_into_their_three_forms() {
        assert_eq!(LensRef::parse("lookalike/x/x.50mm.json").unwrap(), LensRef::Builtin("lookalike/x/x.50mm.json".into()));
        assert_eq!(LensRef::parse("lenses/dgauss.50mm.json").unwrap(), LensRef::Builtin("dgauss.50mm.json".into()));
        assert_eq!(
            LensRef::parse("pack:example.anamorphic-a/anamorphic-a.50mm.json").unwrap(),
            LensRef::Pack { id: "example.anamorphic-a".into(), file: "anamorphic-a.50mm.json".into() }
        );
        assert_eq!(LensRef::parse("user:My Tweak.lens.json").unwrap(), LensRef::User("My Tweak.lens.json".into()));
        assert_eq!(LensRef::parse("pack:a.b-c/x.json").unwrap().to_string(), "pack:a.b-c/x.json");
    }

    #[test]
    fn pack_references_are_read_without_case() {
        assert_eq!(LensRef::parse("pack:Example.Set/Lens.50MM.json").unwrap(), LensRef::parse("pack:example.set/lens.50mm.json").unwrap());
    }

    #[test]
    fn escaping_references_are_refused_before_the_file_system() {
        for bad in [
            "pack:abc/../x.json",
            "pack:abc/./x.json",
            "pack:abc//x.json",
            "pack:abc/a\\b.json",
            "pack:abc/C:x.json",
            "pack:abc/x y.json",
            "pack:abc/con.json",
            "pack:abc",
            "pack:ab/x.json",
            "pack:.abc/x.json",
            "pack:abc./x.json",
            "pack:nul/x.json",
            "user:../x.json",
            "user:/etc/passwd",
            "user:C:/x.json",
            "user:a\\..\\b.json",
            "../outside.json",
            "/abs.json",
            "C:/abs.json",
            "",
        ] {
            assert!(matches!(LensRef::parse(bad), Err(LibraryError::BadReference { .. })), "{bad} parsed");
        }
    }

    #[test]
    fn pack_ids_follow_the_pattern() {
        for good in ["abc", "example.anamorphic-a", "a-1.b", &"a".repeat(64)] {
            assert!(valid_pack_id(good), "{good}");
        }
        for bad in ["ab", "Abc", "-abc", ".abc", "abc.", "ab_c", "ab c", &"a".repeat(65), "com1", "aux.x"] {
            assert!(!valid_pack_id(bad), "{bad}");
        }
    }
}
