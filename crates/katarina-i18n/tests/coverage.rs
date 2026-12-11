//! 번역 범위 검사: 작업 공간 크레이트들의 `src/`(테스트 코드와 `katarina-testkit` 제외)를 읽어
//!
//! - `t!`·`tf!`·`tn!`·`tc!`의 글자가 모두 영어 표에 있는지([`marked_text_has_english`], 늘 돈다),
//! - 그 밖의 한글 문자열 리터럴이 없는지([`hangul_text_is_marked`], 늘 돈다)
//!
//! 본다. 주석, `#[cfg(test)]`·`#[test]` 코드, 속성(`#[…]`) 안, 로그·`panic!`·`assert!`·`.expect(…)`의 글자는 보지
//! 않는다. 일부러 둔 한국어(언어 이름 "한국어", 한국어 추임새 목록, 한국어 예시 글)는 `allowlist.tsv`에 적는다.
//!
//! 자기 파일만 보려면 `KATARINA_I18N_SCOPE`에 작업 공간 기준 경로의 앞부분을 쉼표로 적는다:
//!
//! ```sh
//! KATARINA_I18N_SCOPE=crates/katarina-app/src/app/export_page.rs \
//!     cargo test -p katarina-i18n --test coverage
//! ```

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use katarina_i18n::Language;

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root")
}

fn is_hangul(c: char) -> bool {
    matches!(c, '\u{1100}'..='\u{11ff}' | '\u{3130}'..='\u{318f}' | '\u{ac00}'..='\u{d7a3}')
}

#[derive(Clone, Debug, PartialEq)]
enum Kind {
    Ident,
    Punct,
    /// 문자열 리터럴: 따옴표 안의 글자 그대로와 날 글자(raw)인지.
    Str {
        raw: bool,
    },
    Other,
}

#[derive(Clone, Debug)]
struct Token {
    kind: Kind,
    text: String,
    line: usize,
}

/// 주석을 빼고 토큰으로 나눈다. 숫자와 글자 리터럴은 [`Kind::Other`]로 둔다.
fn lex(src: &str) -> Vec<Token> {
    let chars: Vec<char> = src.chars().collect();
    let n = chars.len();
    let mut out = Vec::new();
    let (mut i, mut line) = (0, 1);
    let ident_char = |c: char| c.is_alphanumeric() || c == '_';
    let count_lines = |from: usize, to: usize| chars[from..to.min(n)].iter().filter(|c| **c == '\n').count();
    while i < n {
        let c = chars[i];
        if c == '\n' {
            line += 1;
            i += 1;
            continue;
        }
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        // 주석
        if c == '/' && chars.get(i + 1) == Some(&'/') {
            while i < n && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '/' && chars.get(i + 1) == Some(&'*') {
            let (start, mut depth) = (i, 1);
            i += 2;
            while i < n && depth > 0 {
                if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
                    depth += 1;
                    i += 2;
                } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            line += count_lines(start, i);
            continue;
        }
        let after_ident = i > 0 && ident_char(chars[i - 1]);
        // 날 문자열: r"…", r#"…"#, br"…", cr"…"
        if !after_ident && (c == 'r' || ((c == 'b' || c == 'c') && chars.get(i + 1) == Some(&'r'))) {
            let mut j = if c == 'r' { i + 1 } else { i + 2 };
            let mut hashes = 0;
            while chars.get(j) == Some(&'#') {
                hashes += 1;
                j += 1;
            }
            if chars.get(j) == Some(&'"') {
                let body = j + 1;
                let mut k = body;
                let end = loop {
                    if k >= n {
                        break n;
                    }
                    if chars[k] == '"' && (0..hashes).all(|h| chars.get(k + 1 + h) == Some(&'#')) {
                        break k;
                    }
                    k += 1;
                };
                out.push(Token {
                    kind: Kind::Str { raw: true },
                    text: chars[body..end].iter().collect(),
                    line,
                });
                line += count_lines(i, end);
                i = end + 1 + hashes;
                continue;
            }
        }
        // 문자열: "…", b"…", c"…"
        if c == '"' || (!after_ident && (c == 'b' || c == 'c') && chars.get(i + 1) == Some(&'"')) {
            let body = if c == '"' { i + 1 } else { i + 2 };
            let mut k = body;
            while k < n && chars[k] != '"' {
                k += if chars[k] == '\\' { 2 } else { 1 };
            }
            let end = k.min(n);
            out.push(Token {
                kind: Kind::Str { raw: false },
                text: chars[body..end].iter().collect(),
                line,
            });
            line += count_lines(i, end);
            i = end + 1;
            continue;
        }
        // 글자 리터럴 또는 수명
        if c == '\'' {
            if chars.get(i + 1) == Some(&'\\') {
                let mut k = i + 3;
                while k < n && chars[k] != '\'' && chars[k] != '\n' {
                    k += 1;
                }
                out.push(Token {
                    kind: Kind::Other,
                    text: String::new(),
                    line,
                });
                i = k + 1;
                continue;
            }
            if chars.get(i + 2) == Some(&'\'') {
                out.push(Token {
                    kind: Kind::Other,
                    text: String::new(),
                    line,
                });
                i += 3;
                continue;
            }
            // 수명('a)
            let mut k = i + 1;
            while k < n && ident_char(chars[k]) {
                k += 1;
            }
            out.push(Token {
                kind: Kind::Other,
                text: String::new(),
                line,
            });
            i = k.max(i + 1);
            continue;
        }
        if c.is_alphabetic() || c == '_' {
            let mut k = i;
            while k < n && ident_char(chars[k]) {
                k += 1;
            }
            out.push(Token {
                kind: Kind::Ident,
                text: chars[i..k].iter().collect(),
                line,
            });
            i = k;
            continue;
        }
        if c.is_ascii_digit() {
            let mut k = i;
            while k < n
                && (ident_char(chars[k]) || (chars[k] == '.' && chars.get(k + 1).is_some_and(char::is_ascii_digit)))
            {
                k += 1;
            }
            out.push(Token {
                kind: Kind::Other,
                text: String::new(),
                line,
            });
            i = k;
            continue;
        }
        out.push(Token {
            kind: Kind::Punct,
            text: c.to_string(),
            line,
        });
        i += 1;
    }
    out
}

/// 러스트 문자열 리터럴의 이스케이프를 푼다.
fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('0') => out.push('\0'),
            Some('\\') => out.push('\\'),
            Some('"') => out.push('"'),
            Some('\'') => out.push('\''),
            Some('x') => {
                let hex: String = chars.by_ref().take(2).collect();
                if let Some(c) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                    out.push(c);
                }
            }
            Some('u') => {
                let hex: String = chars.by_ref().skip(1).take_while(|c| *c != '}').collect();
                if let Some(c) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                    out.push(c);
                }
            }
            // 줄 끝의 \ 는 줄바꿈과 다음 줄 앞의 빈칸을 뺀다.
            Some('\n') => {
                while chars.peek().is_some_and(|c| c.is_whitespace()) {
                    chars.next();
                }
            }
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

/// 글자를 담은 리터럴 하나: 줄, 따옴표 안 글자 그대로, 이스케이프를 푼 값.
struct Literal {
    line: usize,
    written: String,
    value: String,
}

/// 파일 하나에서 찾은 것.
#[derive(Default)]
struct Scan {
    /// 번역 매크로의 글자: (줄, 문맥, 한국어).
    keys: Vec<(usize, Option<String>, String)>,
    /// 번역 매크로 밖의 한글 리터럴.
    hangul: Vec<Literal>,
    /// `#[cfg(test)] mod x;`로 테스트에만 쓰는 모듈 이름.
    test_modules: Vec<String>,
}

/// 글자가 화면에 보이지 않는 매크로(로그, 개발자용 오류).
const QUIET_MACROS: &[&str] = &[
    "trace",
    "debug",
    "info",
    "warn",
    "error",
    "log",
    "panic",
    "unreachable",
    "todo",
    "unimplemented",
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
];

/// `tokens[open]`(여는 괄호)에 맞는 닫는 괄호의 자리.
fn closing(tokens: &[Token], open: usize) -> usize {
    let mut depth = 0usize;
    for (k, t) in tokens.iter().enumerate().skip(open) {
        if t.kind == Kind::Punct {
            match t.text.as_str() {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return k;
                    }
                }
                _ => {}
            }
        }
    }
    tokens.len().saturating_sub(1)
}

fn scan(src: &str) -> Scan {
    // Windows에서 받은 소스는 줄 끝이 CRLF다. 러스트 컴파일러처럼 LF로 읽어야 줄 끝의 \ 가 같은 글자가 된다.
    let tokens = lex(&src.replace("\r\n", "\n"));
    let mut result = Scan::default();
    // 건너뛸 토큰(테스트 코드, 속성 안, 조용한 매크로 인자)과 번역 매크로의 글자.
    let mut skip = vec![false; tokens.len()];
    let mut key_of: Vec<Option<(Option<String>, bool)>> = vec![None; tokens.len()];
    let punct = |k: usize, p: &str| tokens.get(k).is_some_and(|t| t.kind == Kind::Punct && t.text == p);
    let ident = |k: usize| tokens.get(k).filter(|t| t.kind == Kind::Ident).map(|t| t.text.as_str());
    let mut k = 0;
    while k < tokens.len() {
        // 속성: #[…], #![…]
        if punct(k, "#") && (punct(k + 1, "[") || (punct(k + 1, "!") && punct(k + 2, "["))) {
            let open = if punct(k + 1, "[") { k + 1 } else { k + 2 };
            let close = closing(&tokens, open);
            let words: Vec<&str> = tokens[open + 1..close]
                .iter()
                .filter(|t| t.kind == Kind::Ident)
                .map(|t| t.text.as_str())
                .collect();
            let test = words == ["test"]
                || (words.first() == Some(&"cfg") && words.contains(&"test") && !words.contains(&"not"));
            for s in skip.iter_mut().take(close + 1).skip(k) {
                *s = true;
            }
            if test && open == k + 2 {
                // #![cfg(test)]: 파일 전체가 테스트다.
                return Scan::default();
            }
            if test {
                // 다음 항목: 첫 `;`까지, 아니면 첫 `{ … }`까지.
                let mut m = close + 1;
                while m < tokens.len() && !punct(m, ";") && !punct(m, "{") {
                    m += 1;
                }
                let end = if punct(m, "{") { closing(&tokens, m) } else { m };
                if punct(m, ";") && m >= 2 && ident(m - 2) == Some("mod") {
                    result.test_modules.push(tokens[m - 1].text.clone());
                }
                for s in skip.iter_mut().take(end + 1).skip(close) {
                    *s = true;
                }
                k = end + 1;
                continue;
            }
            k = close + 1;
            continue;
        }
        // 매크로 호출 name!(…) 과 .expect(…)
        let macro_name =
            (ident(k).is_some() && punct(k + 1, "!") && (punct(k + 2, "(") || punct(k + 2, "[") || punct(k + 2, "{")))
                .then(|| (ident(k).unwrap_or_default(), k + 2));
        let call = macro_name.or_else(|| {
            (k > 0 && punct(k - 1, ".") && ident(k) == Some("expect") && punct(k + 1, "(")).then_some(("expect", k + 1))
        });
        if let Some((name, open)) = call {
            let close = closing(&tokens, open);
            if QUIET_MACROS.contains(&name) || name == "expect" {
                for s in skip.iter_mut().take(close + 1).skip(open) {
                    *s = true;
                }
                k = close + 1;
                continue;
            }
            if matches!(name, "t" | "tf" | "tn" | "tc") {
                let literals: Vec<usize> = (open + 1..close)
                    .filter(|m| matches!(tokens[*m].kind, Kind::Str { .. }))
                    .collect();
                if name == "tc" {
                    if let [context, key, ..] = literals.as_slice() {
                        key_of[*context] = Some((None, false));
                        key_of[*key] = Some((Some(literal_value(&tokens[*context])), true));
                    }
                } else if let Some(key) = literals.first() {
                    key_of[*key] = Some((None, true));
                }
            }
        }
        k += 1;
    }
    for (k, token) in tokens.iter().enumerate() {
        if skip[k] || !matches!(token.kind, Kind::Str { .. }) {
            continue;
        }
        match &key_of[k] {
            Some((context, true)) => result.keys.push((token.line, context.clone(), literal_value(token))),
            Some((_, false)) => {}
            None if token.text.chars().any(is_hangul) => result.hangul.push(Literal {
                line: token.line,
                written: token.text.clone(),
                value: literal_value(token),
            }),
            None => {}
        }
    }
    result
}

fn literal_value(token: &Token) -> String {
    match token.kind {
        Kind::Str { raw: true } => token.text.clone(),
        _ => unescape(&token.text),
    }
}

/// `allowlist.tsv`: `경로<TAB>리터럴`(따옴표 안 글자를 소스에 쓴 그대로, 끝의 빈칸은 보지 않는다). 경로 `*`는 모든 파일, 리터럴 `*`는 그 파일의
/// 모든 리터럴이다.
fn allowlist() -> HashSet<(String, String)> {
    let text = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("allowlist.tsv")).expect("allowlist.tsv");
    text.lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| {
            let (path, literal) = l
                .split_once('\t')
                .unwrap_or_else(|| panic!("allowlist.tsv: no TAB in {l:?}"));
            (path.to_string(), literal.trim_end().to_string())
        })
        .collect()
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// 검사할 파일(작업 공간 기준 경로)과 그 내용의 검사 결과. 테스트에만 쓰는 모듈 파일은 뺀다.
fn scanned() -> Vec<(String, Scan)> {
    let root = workspace();
    let scope: Vec<String> = std::env::var("KATARINA_I18N_SCOPE")
        .unwrap_or_default()
        .split(',')
        .map(|s| s.trim().trim_start_matches("./").replace('\\', "/"))
        .filter(|s| !s.is_empty())
        .collect();
    let mut files = Vec::new();
    let Ok(crates) = fs::read_dir(root.join("crates")) else {
        panic!("no crates folder in {}", root.display());
    };
    for entry in crates.flatten() {
        if entry.file_name() == "katarina-testkit" {
            continue;
        }
        rust_files(&entry.path().join("src"), &mut files);
    }
    files.sort();
    let mut scans: Vec<(PathBuf, Scan)> = files
        .into_iter()
        .map(|path| {
            let src = fs::read_to_string(&path).unwrap_or_default();
            let scan = scan(&src);
            (path, scan)
        })
        .collect();
    // `#[cfg(test)] mod x;`의 파일: 선언한 파일이 lib.rs·main.rs·mod.rs면 같은 폴더, 아니면 그 이름의 폴더 안.
    let mut test_files = HashSet::new();
    for (path, scan) in &scans {
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
        let dir = path.parent().unwrap_or(Path::new(""));
        let base = if matches!(stem, "lib" | "main" | "mod") {
            dir.to_path_buf()
        } else {
            dir.join(stem)
        };
        for module in &scan.test_modules {
            test_files.insert(base.join(format!("{module}.rs")));
            test_files.insert(base.join(module).join("mod.rs"));
        }
    }
    // 테스트 모듈 아래의 모듈(그 이름의 폴더 안)도 테스트다.
    let module_dir = |t: &PathBuf| {
        if t.file_name().is_some_and(|n| n == "mod.rs") {
            t.parent().map(Path::to_path_buf).unwrap_or_default()
        } else {
            t.with_extension("")
        }
    };
    scans.retain(|(path, _)| !test_files.iter().any(|t| path == t || path.starts_with(module_dir(t))));
    scans
        .into_iter()
        .map(|(path, scan)| {
            let rel = path
                .strip_prefix(&root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            (rel, scan)
        })
        .filter(|(rel, _)| scope.is_empty() || scope.iter().any(|s| rel.starts_with(s.as_str())))
        .collect()
}

/// 번역 매크로의 글자는 모두 영어 표에 있다.
#[test]
fn marked_text_has_english() {
    let mut missing = Vec::new();
    for (path, scan) in scanned() {
        for (line, context, key) in &scan.keys {
            if Language::En.lookup(context.as_deref(), key).is_none() {
                let context = context.as_ref().map(|c| format!("[{c}] ")).unwrap_or_default();
                missing.push(format!("{path}:{line}: {context}{key:?}"));
            }
        }
    }
    assert!(
        missing.is_empty(),
        "{} marked text(s) have no English entry (add them to crates/katarina-i18n/src/en/…):\n{}",
        missing.len(),
        missing.join("\n")
    );
}

/// 번역 매크로 밖의 한글 리터럴이 없다(허용 목록 제외).
#[test]
fn hangul_text_is_marked() {
    let allowed = allowlist();
    let allows = |path: &str, written: &str| {
        [path, "*"].iter().any(|p| {
            allowed.contains(&(p.to_string(), written.to_string())) || allowed.contains(&(p.to_string(), "*".into()))
        })
    };
    let mut lines = Vec::new();
    let mut per_file: BTreeMap<String, usize> = BTreeMap::new();
    for (path, scan) in scanned() {
        for literal in &scan.hangul {
            if allows(&path, literal.written.trim_end()) {
                continue;
            }
            *per_file.entry(path.clone()).or_default() += 1;
            let shown: String = literal.value.chars().take(80).collect();
            lines.push(format!("{path}:{}: {shown:?}", literal.line));
        }
    }
    let total: usize = per_file.values().sum();
    let mut counts: Vec<(&String, &usize)> = per_file.iter().collect();
    counts.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    let summary: Vec<String> = counts.iter().map(|(path, n)| format!("{n:5}  {path}")).collect();
    eprintln!("{}", lines.join("\n"));
    assert!(
        total == 0,
        "{total} Hangul literal(s) outside t!/tf!/tn!/tc! in {} file(s) (details above):\n{}",
        per_file.len(),
        summary.join("\n")
    );
}

/// 검사기 자신: 주석, 테스트 코드, 로그, 속성은 보지 않고, 번역 매크로의 글자와 문맥을 읽는다.
#[test]
fn scanner_reads_keys_and_skips_comments_tests_and_logs() {
    let src = r##"
// "주석의 글자"
/* "막은 주석" /* "겹친 주석" */ */
#[serde(rename = "속성")]
fn f(x: &str) -> String {
    log::warn!("로그 {x}");
    let _ = x.parse::<u8>().expect("개발자용");
    let a = t!("열쇠");
    let b = tc!("menu", "문맥 열쇠");
    let c = tf!("{n}개", n = 3);
    let d = format!("{a}개 남음");
    let e = r#"날 "글자""#;
    let f = 'a';
    let g = "줄\n바꿈";
    let h = 'x: loop { break 'x "한글"; };
    format!("{d}{e}{f}{g}{h}")
}
#[cfg(test)]
mod tests {
    fn g() -> &'static str { "테스트 글자" }
}
#[cfg(test)]
mod more_tests;
"##;
    let scan = scan(src);
    assert_eq!(
        scan.keys,
        [
            (8, None, "열쇠".to_string()),
            (9, Some("menu".to_string()), "문맥 열쇠".to_string()),
            (10, None, "{n}개".to_string()),
        ]
    );
    let hangul: Vec<(usize, &str, &str)> = scan
        .hangul
        .iter()
        .map(|l| (l.line, l.written.as_str(), l.value.as_str()))
        .collect();
    assert_eq!(
        hangul,
        [
            (11, "{a}개 남음", "{a}개 남음"),
            (12, "날 \"글자\"", "날 \"글자\""),
            (14, "줄\\n바꿈", "줄\n바꿈"),
            (15, "한글", "한글"),
        ]
    );
    assert_eq!(scan.test_modules, ["more_tests"]);
}

/// 줄 끝의 \ 로 이은 글자는 줄 끝이 CRLF(Windows에서 받은 소스)여도 같은 열쇠다.
#[test]
fn scanner_reads_crlf_line_continuations() {
    let lf = "let a = t!(\"첫 줄 \\\n        둘째 줄\");\n";
    let crlf = lf.replace('\n', "\r\n");
    assert_eq!(scan(lf).keys, [(1, None, "첫 줄 둘째 줄".to_string())]);
    assert_eq!(scan(&crlf).keys, scan(lf).keys);
}
