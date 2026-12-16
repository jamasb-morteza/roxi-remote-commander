//! Pure-Rust structural code outline and targeted symbol reader.
//! Works identically across Linux (including Landlock/seccomp read workers) and Windows
//! with zero native C dependencies. Supports Rust, TypeScript/JavaScript/TSX/JSX,
//! Python, Go, and PHP.
use crate::{Error, Result};
use serde::Serialize;

const MAX_SYMBOLS: usize = 256;

#[derive(Debug, Clone, Serialize)]
pub struct SymbolEntry {
    pub name: String,
    pub qualified_name: String,
    pub kind: String,
    pub signature: String,
    pub start_line: usize,
    pub end_line: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct CodeOutline {
    pub path: String,
    pub language: String,
    pub total_lines: usize,
    pub revision: String,
    pub symbols: Vec<SymbolEntry>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SymbolRead {
    pub path: String,
    pub language: String,
    pub revision: String,
    pub symbol: SymbolEntry,
    pub start_line: usize,
    pub end_line: usize,
    pub content: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lang {
    Rust,
    TypeScript,
    Python,
    Go,
    Php,
    Generic,
}

impl Lang {
    fn detect(path: &str) -> Self {
        let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        match ext.as_str() {
            "rs" => Self::Rust,
            "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" => Self::TypeScript,
            "py" | "pyi" => Self::Python,
            "go" => Self::Go,
            "php" => Self::Php,
            _ => Self::Generic,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::TypeScript => "typescript",
            Self::Python => "python",
            Self::Go => "go",
            Self::Php => "php",
            Self::Generic => "generic",
        }
    }
}

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '$'
}

fn extract_ident(s: &str) -> Option<String> {
    let trimmed = s.trim_start();
    let end = trimmed.find(|c: char| !is_ident_char(c)).unwrap_or(trimmed.len());
    if end == 0 {
        None
    } else {
        Some(trimmed[..end].to_owned())
    }
}

fn clean_signature(line: &str) -> String {
    let mut sig = line.trim().to_owned();
    if let Some(pos) = sig.find('{') {
        sig.truncate(pos);
        sig = sig.trim_end().to_owned();
    }
    if sig.len() > 160 {
        let mut end = 160;
        while end > 0 && !sig.is_char_boundary(end) {
            end -= 1;
        }
        sig.truncate(end);
    }
    sig
}

fn strip_strings_and_line_comments(line: &str, hash_comments: bool) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    let mut quote: Option<char> = None;
    while i < chars.len() {
        let c = chars[i];
        if let Some(q) = quote {
            if c == '\\' && i + 1 < chars.len() {
                i += 2;
                continue;
            }
            if c == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if c == '/' && i + 1 < chars.len() && chars[i + 1] == '/' {
            break;
        }
        if hash_comments && c == '#' {
            break;
        }
        if matches!(c, '"' | '\'' | '`') {
            // In Rust lifetimes like `'a` are not string literals; only treat `'` as char literal if closed quickly.
            if c == '\'' && !hash_comments {
                if i + 2 < chars.len() && chars[i + 2] == '\'' {
                    i += 3;
                    continue;
                }
                if i + 3 < chars.len() && chars[i + 1] == '\\' && chars[i + 3] == '\'' {
                    i += 4;
                    continue;
                }
                out.push(c);
                i += 1;
                continue;
            }
            quote = Some(c);
            i += 1;
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

fn find_brace_block_end(lines: &[&str], start_idx: usize) -> usize {
    let mut depth: i32 = 0;
    let mut seen_open = false;
    for (idx, line) in lines.iter().enumerate().skip(start_idx) {
        let cleaned = strip_strings_and_line_comments(line, false);
        for ch in cleaned.chars() {
            if ch == '{' {
                depth += 1;
                seen_open = true;
            } else if ch == '}' {
                depth -= 1;
                if seen_open && depth <= 0 {
                    return idx + 1;
                }
            } else if ch == ';' && !seen_open {
                return idx + 1;
            }
        }
    }
    lines.len().max(start_idx + 1)
}

fn indent_width(line: &str) -> usize {
    line.chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .map(|c| if c == '\t' { 4 } else { 1 })
        .sum()
}

fn find_python_block_end(lines: &[&str], start_idx: usize) -> usize {
    let base_indent = indent_width(lines[start_idx]);
    let mut last_non_empty = start_idx;
    for (idx, line) in lines.iter().enumerate().skip(start_idx + 1) {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if indent_width(line) <= base_indent {
            return last_non_empty + 1;
        }
        last_non_empty = idx;
    }
    last_non_empty + 1
}

fn parse_rust(lines: &[&str]) -> (Vec<SymbolEntry>, bool) {
    let mut symbols = Vec::new();
    let mut truncated = false;
    // Track enclosing impl/mod/trait blocks: (name, end_line_1based)
    let mut containers: Vec<(String, usize)> = Vec::new();

    for (idx, raw) in lines.iter().enumerate() {
        let line_no = idx + 1;
        containers.retain(|(_, end)| *end >= line_no);
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with("/*") || trimmed.starts_with('*') {
            continue;
        }

        // Strip visibility/qualifiers
        let mut rest = trimmed;
        if let Some(after_pub) = rest.strip_prefix("pub") {
            if after_pub.starts_with('(') {
                if let Some(close) = after_pub.find(')') {
                    rest = after_pub[close + 1..].trim_start();
                }
            } else if after_pub.starts_with(char::is_whitespace) {
                rest = after_pub.trim_start();
            }
        }
        for kw in ["default ", "const ", "async ", "unsafe ", "extern \"C\" ", "extern "] {
            if let Some(after) = rest.strip_prefix(kw) {
                rest = after.trim_start();
            }
        }

        let detected = if let Some(after) = rest.strip_prefix("fn ") {
            extract_ident(after).map(|name| ("function", name, false))
        } else if let Some(after) = rest.strip_prefix("struct ") {
            extract_ident(after).map(|name| ("struct", name, false))
        } else if let Some(after) = rest.strip_prefix("enum ") {
            extract_ident(after).map(|name| ("enum", name, false))
        } else if let Some(after) = rest.strip_prefix("trait ") {
            extract_ident(after).map(|name| ("trait", name, true))
        } else if let Some(after) = rest.strip_prefix("type ") {
            extract_ident(after).map(|name| ("type", name, false))
        } else if let Some(after) = rest.strip_prefix("mod ") {
            extract_ident(after).map(|name| ("mod", name, rest.contains('{')))
        } else if let Some(after) = rest.strip_prefix("macro_rules! ") {
            extract_ident(after).map(|name| ("macro", name, false))
        } else if rest.starts_with("impl ") || rest.starts_with("impl<") {
            // Extract target type name (after `for ` if trait impl, else first ident after generics)
            let target = extract_rust_impl_target(rest);
            target.map(|name| ("impl", name, true))
        } else {
            None
        };

        if let Some((kind, name, is_container)) = detected {
            let end_line = find_brace_block_end(lines, idx);
            let qualified_name = if let Some((parent, _)) = containers.last() {
                if kind == "function" {
                    format!("{parent}::{name}")
                } else {
                    name.clone()
                }
            } else {
                name.clone()
            };
            let final_kind = if kind == "function" && !containers.is_empty() {
                "method"
            } else {
                kind
            };
            if symbols.len() >= MAX_SYMBOLS {
                truncated = true;
                break;
            }
            symbols.push(SymbolEntry {
                name: name.clone(),
                qualified_name,
                kind: final_kind.into(),
                signature: clean_signature(raw),
                start_line: line_no,
                end_line,
            });
            if is_container && end_line > line_no {
                containers.push((name, end_line));
            }
        }
    }
    (symbols, truncated)
}

fn extract_rust_impl_target(rest: &str) -> Option<String> {
    let header = rest.split('{').next().unwrap_or(rest);
    let header = header.split(" where ").next().unwrap_or(header).trim();
    if let Some((_, rhs)) = header.rsplit_once(" for ") {
        let base = rhs.trim().split('<').next().unwrap_or(rhs.trim());
        let last = base.rsplit("::").next().unwrap_or(base);
        return extract_ident(last);
    }
    // Strip leading `impl` and optional `<...>`
    let mut s = header.strip_prefix("impl")?.trim_start();
    if s.starts_with('<') {
        let mut depth = 0i32;
        let mut end = None;
        for (i, ch) in s.char_indices() {
            if ch == '<' {
                depth += 1;
            } else if ch == '>' {
                depth -= 1;
                if depth == 0 {
                    end = Some(i + 1);
                    break;
                }
            }
        }
        if let Some(pos) = end {
            s = s[pos..].trim_start();
        }
    }
    let base = s.split('<').next().unwrap_or(s);
    let last = base.rsplit("::").next().unwrap_or(base);
    extract_ident(last)
}

fn parse_typescript(lines: &[&str]) -> (Vec<SymbolEntry>, bool) {
    let mut symbols = Vec::new();
    let mut truncated = false;
    let mut classes: Vec<(String, usize)> = Vec::new();

    for (idx, raw) in lines.iter().enumerate() {
        let line_no = idx + 1;
        classes.retain(|(_, end)| *end >= line_no);
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with("/*") || trimmed.starts_with('*') {
            continue;
        }
        let mut rest = trimmed;
        for kw in ["export ", "default ", "declare ", "abstract ", "async "] {
            if let Some(after) = rest.strip_prefix(kw) {
                rest = after.trim_start();
            }
        }
        let detected = if let Some(after) = rest.strip_prefix("function ") {
            extract_ident(after).map(|name| ("function", name, false))
        } else if let Some(after) = rest.strip_prefix("class ") {
            extract_ident(after).map(|name| ("class", name, true))
        } else if let Some(after) = rest.strip_prefix("interface ") {
            extract_ident(after).map(|name| ("interface", name, false))
        } else if let Some(after) = rest.strip_prefix("type ") {
            extract_ident(after).map(|name| ("type", name, false))
        } else if let Some(after) = rest.strip_prefix("enum ") {
            extract_ident(after).map(|name| ("enum", name, false))
        } else if (rest.starts_with("const ") || rest.starts_with("let "))
            && (rest.contains("=>") || rest.contains("= function"))
        {
            let after = rest
                .strip_prefix("const ")
                .or_else(|| rest.strip_prefix("let "))
                .unwrap_or("");
            extract_ident(after).map(|name| ("function", name, false))
        } else if !classes.is_empty() {
            // Class method heuristic
            let mut m = rest;
            for kw in [
                "public ",
                "private ",
                "protected ",
                "static ",
                "readonly ",
                "override ",
                "async ",
                "get ",
                "set ",
            ] {
                if let Some(after) = m.strip_prefix(kw) {
                    m = after.trim_start();
                }
            }
            if let Some(name) = extract_ident(m) {
                let after = m[name.len()..].trim_start();
                if !matches!(
                    name.as_str(),
                    "if" | "for" | "while" | "switch" | "catch" | "return" | "new"
                ) && (after.starts_with('(') || after.starts_with('<'))
                    && (trimmed.contains('{') || trimmed.ends_with(')'))
                {
                    Some(("method", name, false))
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        if let Some((kind, name, is_class)) = detected {
            let end_line = find_brace_block_end(lines, idx);
            let qualified_name = if let Some((parent, _)) = classes.last() {
                if kind == "method" {
                    format!("{parent}.{name}")
                } else {
                    name.clone()
                }
            } else {
                name.clone()
            };
            if symbols.len() >= MAX_SYMBOLS {
                truncated = true;
                break;
            }
            symbols.push(SymbolEntry {
                name: name.clone(),
                qualified_name,
                kind: kind.into(),
                signature: clean_signature(raw),
                start_line: line_no,
                end_line,
            });
            if is_class && end_line > line_no {
                classes.push((name, end_line));
            }
        }
    }
    (symbols, truncated)
}

fn parse_python(lines: &[&str]) -> (Vec<SymbolEntry>, bool) {
    let mut symbols = Vec::new();
    let mut truncated = false;
    let mut classes: Vec<(String, usize, usize)> = Vec::new(); // (name, indent, end_line)

    for (idx, raw) in lines.iter().enumerate() {
        let line_no = idx + 1;
        let indent = indent_width(raw);
        classes.retain(|(_, cls_indent, end)| *end >= line_no && indent > *cls_indent);
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let detected = if let Some(after) = trimmed.strip_prefix("class ") {
            extract_ident(after).map(|name| ("class", name, true))
        } else if let Some(after) = trimmed
            .strip_prefix("async def ")
            .or_else(|| trimmed.strip_prefix("def "))
        {
            extract_ident(after).map(|name| ("function", name, false))
        } else {
            None
        };

        if let Some((kind, name, is_class)) = detected {
            let end_line = find_python_block_end(lines, idx);
            let (final_kind, qualified_name) = if kind == "function" {
                if let Some((parent, _, _)) = classes.last() {
                    ("method", format!("{parent}.{name}"))
                } else {
                    ("function", name.clone())
                }
            } else {
                (kind, name.clone())
            };
            if symbols.len() >= MAX_SYMBOLS {
                truncated = true;
                break;
            }
            symbols.push(SymbolEntry {
                name: name.clone(),
                qualified_name,
                kind: final_kind.into(),
                signature: trimmed.trim_end_matches(':').chars().take(160).collect(),
                start_line: line_no,
                end_line,
            });
            if is_class && end_line > line_no {
                classes.push((name, indent, end_line));
            }
        }
    }
    (symbols, truncated)
}

fn parse_go(lines: &[&str]) -> (Vec<SymbolEntry>, bool) {
    let mut symbols = Vec::new();
    let mut truncated = false;
    for (idx, raw) in lines.iter().enumerate() {
        let line_no = idx + 1;
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        let detected = if let Some(after) = trimmed.strip_prefix("func ") {
            if let Some(recv) = after.strip_prefix('(') {
                if let Some(close) = recv.find(')') {
                    let recv_type = recv[..close]
                        .split_whitespace()
                        .last()
                        .unwrap_or("")
                        .trim_start_matches('*');
                    extract_ident(&recv[close + 1..]).map(|name| {
                        let q = if recv_type.is_empty() {
                            name.clone()
                        } else {
                            format!("{recv_type}.{name}")
                        };
                        ("method", name, q)
                    })
                } else {
                    None
                }
            } else {
                extract_ident(after).map(|name| ("function", name.clone(), name))
            }
        } else if let Some(after) = trimmed.strip_prefix("type ") {
            extract_ident(after).map(|name| {
                let kind = if after.contains(" struct") {
                    "struct"
                } else if after.contains(" interface") {
                    "interface"
                } else {
                    "type"
                };
                (kind, name.clone(), name)
            })
        } else {
            None
        };
        if let Some((kind, name, qualified_name)) = detected {
            let end_line = find_brace_block_end(lines, idx);
            if symbols.len() >= MAX_SYMBOLS {
                truncated = true;
                break;
            }
            symbols.push(SymbolEntry {
                name,
                qualified_name,
                kind: kind.into(),
                signature: clean_signature(raw),
                start_line: line_no,
                end_line,
            });
        }
    }
    (symbols, truncated)
}

fn parse_php(lines: &[&str]) -> (Vec<SymbolEntry>, bool) {
    let mut symbols = Vec::new();
    let mut truncated = false;
    let mut classes: Vec<(String, usize)> = Vec::new();
    for (idx, raw) in lines.iter().enumerate() {
        let line_no = idx + 1;
        classes.retain(|(_, end)| *end >= line_no);
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with('#') || trimmed.starts_with('*') {
            continue;
        }
        let mut rest = trimmed;
        for kw in [
            "final ",
            "abstract ",
            "readonly ",
            "public ",
            "protected ",
            "private ",
            "static ",
        ] {
            if let Some(after) = rest.strip_prefix(kw) {
                rest = after.trim_start();
            }
        }
        let detected = if let Some(after) = rest.strip_prefix("class ") {
            extract_ident(after).map(|name| ("class", name, true))
        } else if let Some(after) = rest.strip_prefix("interface ") {
            extract_ident(after).map(|name| ("interface", name, true))
        } else if let Some(after) = rest.strip_prefix("trait ") {
            extract_ident(after).map(|name| ("trait", name, true))
        } else if let Some(after) = rest.strip_prefix("enum ") {
            extract_ident(after).map(|name| ("enum", name, true))
        } else if let Some(after) = rest.strip_prefix("function ") {
            let after = after.trim_start_matches('&');
            extract_ident(after).map(|name| ("function", name, false))
        } else {
            None
        };
        if let Some((kind, name, is_class)) = detected {
            let end_line = find_brace_block_end(lines, idx);
            let (final_kind, qualified_name) = if kind == "function" {
                if let Some((parent, _)) = classes.last() {
                    ("method", format!("{parent}::{name}"))
                } else {
                    ("function", name.clone())
                }
            } else {
                (kind, name.clone())
            };
            if symbols.len() >= MAX_SYMBOLS {
                truncated = true;
                break;
            }
            symbols.push(SymbolEntry {
                name: name.clone(),
                qualified_name,
                kind: final_kind.into(),
                signature: clean_signature(raw),
                start_line: line_no,
                end_line,
            });
            if is_class && end_line > line_no {
                classes.push((name, end_line));
            }
        }
    }
    (symbols, truncated)
}

pub fn build_outline(path: &str, content: &str, revision: &str) -> CodeOutline {
    let lang = Lang::detect(path);
    let lines: Vec<&str> = content.lines().collect();
    let (symbols, truncated) = match lang {
        Lang::Rust => parse_rust(&lines),
        Lang::TypeScript | Lang::Generic => parse_typescript(&lines),
        Lang::Python => parse_python(&lines),
        Lang::Go => parse_go(&lines),
        Lang::Php => parse_php(&lines),
    };
    CodeOutline {
        path: path.into(),
        language: lang.as_str().into(),
        total_lines: lines.len(),
        revision: revision.into(),
        symbols,
        truncated,
    }
}

pub fn extract_symbol(
    path: &str,
    content: &str,
    revision: &str,
    symbol: &str,
    include_doc: bool,
) -> Result<SymbolRead> {
    if symbol.is_empty() || symbol.len() > 160 || symbol.chars().any(char::is_control) {
        return Err(Error::Invalid);
    }
    let outline = build_outline(path, content, revision);
    let found = outline
        .symbols
        .iter()
        .find(|s| s.qualified_name == symbol)
        .or_else(|| outline.symbols.iter().find(|s| s.name == symbol))
        .cloned()
        .ok_or(Error::Conflict)?;

    let lines: Vec<&str> = content.lines().collect();
    let mut start_idx = found.start_line.saturating_sub(1);
    if include_doc {
        while start_idx > 0 {
            let prev = lines[start_idx - 1].trim();
            if prev.starts_with("///")
                || prev.starts_with("//!")
                || prev.starts_with("#[")
                || prev.starts_with("/**")
                || prev.starts_with('*')
                || prev.starts_with("*/")
                || prev.starts_with('@')
                || (outline.language == "python" && prev.starts_with('#'))
                || (outline.language == "go" && prev.starts_with("//"))
            {
                start_idx -= 1;
            } else {
                break;
            }
        }
    }
    let end_idx = found.end_line.min(lines.len());
    let snippet = lines[start_idx..end_idx].join("\n");
    Ok(SymbolRead {
        path: path.into(),
        language: outline.language,
        revision: revision.into(),
        start_line: start_idx + 1,
        end_line: end_idx,
        symbol: found,
        content: snippet,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rust_ts_python_and_go_and_reads_symbol_with_doc() {
        let rust_src = r#"/// Greets the user.
pub struct Greeter {
    pub name: String,
}

impl Greeter {
    /// Builds greeting message.
    #[inline]
    pub fn hello(&self) -> String {
        format!("hi {}", self.name)
    }
}
"#;
        let out = build_outline("src/lib.rs", rust_src, "rev1");
        assert_eq!(out.language, "rust");
        assert!(out.symbols.iter().any(|s| s.name == "Greeter" && s.kind == "struct"));
        assert!(
            out.symbols
                .iter()
                .any(|s| s.qualified_name == "Greeter::hello" && s.kind == "method")
        );
        let sym = extract_symbol("src/lib.rs", rust_src, "rev1", "Greeter::hello", true).unwrap();
        assert!(sym.content.contains("/// Builds greeting message."));
        assert!(sym.content.contains("pub fn hello"));

        let py_src = "class Calc:\n    def add(self, a, b):\n        return a + b\n\ndef top():\n    return 1\n";
        let py_out = build_outline("calc.py", py_src, "rev2");
        assert!(
            py_out
                .symbols
                .iter()
                .any(|s| s.qualified_name == "Calc.add" && s.kind == "method")
        );
        let py_sym = extract_symbol("calc.py", py_src, "rev2", "Calc.add", false).unwrap();
        assert_eq!(py_sym.content, "    def add(self, a, b):\n        return a + b");

        let ts_src = "export class Api {\n  async fetchUser(id: string) {\n    return id;\n  }\n}\nexport const helper = (x: number) => {\n  return x + 1;\n};\n";
        let ts_out = build_outline("api.ts", ts_src, "rev3");
        assert!(
            ts_out
                .symbols
                .iter()
                .any(|s| s.qualified_name == "Api.fetchUser" && s.kind == "method")
        );
        assert!(
            ts_out
                .symbols
                .iter()
                .any(|s| s.name == "helper" && s.kind == "function")
        );

        let go_src = "package p\ntype Server struct{}\nfunc (s *Server) Start() error {\n\treturn nil\n}\n";
        let go_out = build_outline("server.go", go_src, "rev4");
        assert!(go_out.symbols.iter().any(|s| s.name == "Server" && s.kind == "struct"));
        assert!(
            go_out
                .symbols
                .iter()
                .any(|s| s.qualified_name == "Server.Start" && s.kind == "method")
        );
    }
}
