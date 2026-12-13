// Keeps include/lensed.h in step with src/lib.rs: the same functions with the same parameter names, the same struct fields in the same order, and the same constants.

use std::collections::BTreeMap;

fn read(rel: &str) -> String {
    std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)).unwrap()
}

// The text with C block comments and line comments removed.
fn strip_comments(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find("/*") {
        out.push_str(&rest[..i]);
        rest = rest[i..].find("*/").map_or("", |j| &rest[i + j + 2..]);
    }
    out.push_str(rest);
    out.lines().map(|l| l.split("//").next().unwrap()).collect::<Vec<_>>().join("\n")
}

// The last identifier of a declaration such as "const char *name" or "name: *const c_char".
fn param_name(p: &str, rust: bool) -> String {
    let p = p.trim();
    let head = if rust { p.split(':').next().unwrap() } else { p };
    head.trim().rsplit(|c: char| !(c.is_alphanumeric() || c == '_')).next().unwrap().to_string()
}

// The parameter list text after `open`, up to the matching close parenthesis.
fn params_after(text: &str, open: usize) -> &str {
    let mut depth = 0;
    for (k, c) in text[open..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return &text[open + 1..open + k];
                }
            }
            _ => {}
        }
    }
    panic!("unbalanced parentheses");
}

fn names(params: &str, rust: bool) -> Vec<String> {
    let p = params.trim();
    if p.is_empty() || p == "void" {
        return vec![];
    }
    p.split(',').filter(|s| !s.trim().is_empty()).map(|s| param_name(s, rust)).collect()
}

fn rust_functions(src: &str) -> BTreeMap<String, Vec<String>> {
    let mut out = BTreeMap::new();
    let marker = "extern \"C\" fn lensed_";
    let mut at = 0;
    while let Some(i) = src[at..].find(marker) {
        let start = at + i + marker.len() - "lensed_".len();
        let open = start + src[start..].find('(').unwrap();
        let name = src[start..open].to_string();
        out.insert(name, names(params_after(src, open), true));
        at = open;
    }
    out
}

fn header_functions(h: &str) -> BTreeMap<String, Vec<String>> {
    let mut out = BTreeMap::new();
    for stmt in h.split(';') {
        let s = stmt.trim();
        if s.contains("typedef") || s.contains('{') || s.contains('}') {
            continue;
        }
        let s = s.lines().filter(|l| !l.trim_start().starts_with('#')).collect::<Vec<_>>().join(" ");
        if let Some(i) = s.find("lensed_") {
            if let Some(open) = s[i..].find('(').map(|o| i + o) {
                let name = s[i..open].trim().to_string();
                out.insert(name, names(params_after(&s, open), false));
            }
        }
    }
    out
}

fn rust_struct(src: &str, name: &str) -> Vec<String> {
    let start = src.find(&format!("pub struct {name} {{")).unwrap_or_else(|| panic!("struct {name} in lib.rs"));
    let body = &src[start..start + src[start..].find("\n}").unwrap()];
    body.lines().skip(1).map(str::trim).filter(|l| l.starts_with("pub ")).map(|l| l[4..].split(':').next().unwrap().trim().to_string()).collect()
}

fn header_struct(h: &str, name: &str) -> Vec<String> {
    let start = h.find(&format!("typedef struct {name} {{")).unwrap_or_else(|| panic!("struct {name} in lensed.h"));
    let body = &h[start..start + h[start..].find(&format!("}} {name};")).unwrap()];
    body.lines()
        .skip(1)
        .map(str::trim)
        .filter(|l| l.ends_with(';'))
        .map(|l| {
            let decl = l.trim_end_matches(';');
            let decl = decl.split('[').next().unwrap();
            param_name(decl, false)
        })
        .collect()
}

fn header_constants(h: &str) -> BTreeMap<String, String> {
    h.lines()
        .filter_map(|l| l.trim().strip_prefix("#define "))
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            Some((it.next()?.to_string(), it.next()?.to_string()))
        })
        .filter(|(k, _)| k.starts_with("LENSED_") && k != "LENSED_H")
        .collect()
}

fn rust_constants(src: &str) -> BTreeMap<String, String> {
    src.lines()
        .filter_map(|l| l.trim().strip_prefix("pub const "))
        .filter_map(|l| {
            let (name, rest) = l.split_once(':')?;
            let value = rest.split_once('=')?.1.trim().trim_end_matches(';').trim().to_string();
            Some((name.trim().to_string(), value))
        })
        .collect()
}

#[test]
fn header_matches_the_library() {
    let src = read("src/lib.rs");
    let h = strip_comments(&read("include/lensed.h"));
    let rust = rust_functions(&src);
    let c = header_functions(&h);
    assert!(rust.len() >= 19, "found {} functions in lib.rs", rust.len());
    assert_eq!(rust.keys().collect::<Vec<_>>(), c.keys().collect::<Vec<_>>(), "function names differ");
    for (name, params) in &rust {
        assert_eq!(params, &c[name], "parameters of {name} differ");
    }
    for s in ["LensedEngineOptions", "LensedEmitter", "LensedLayerGain", "LensedView"] {
        assert_eq!(rust_struct(&src, s), header_struct(&h, s), "fields of {s} differ");
    }
    let rc = rust_constants(&src);
    let hc = header_constants(&h);
    assert_eq!(rc, hc, "constants differ");
}

#[test]
fn struct_sizes_are_those_of_the_header() {
    use std::mem::size_of;
    assert_eq!(size_of::<lensed_ffi::LensedEmitter>(), 64);
    assert_eq!(size_of::<lensed_ffi::LensedEngineOptions>(), 2 * size_of::<usize>());
    assert_eq!(size_of::<lensed_ffi::LensedLayerGain>(), 2 * size_of::<usize>());
    assert_eq!(size_of::<lensed_ffi::LensedView>(), 8 + 8 + 6 * size_of::<usize>());
}
