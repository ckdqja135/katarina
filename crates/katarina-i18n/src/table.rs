//! 번역 표 조각(`*.tsv`)을 읽는다.
//!
//! 한 줄이 한 항목이다: `한국어<TAB>번역`, 같은 한국어를 자리마다 달리 옮길 때는 `문맥<TAB>한국어<TAB>번역`
//! ([`crate::tc!`]). 칸 안의 `\t`·`\n`·`\\`는 탭·줄바꿈·역빗금이다. `#`로 시작하는 줄과 빈 줄은 건너뛴다.

use std::collections::HashMap;

/// 표의 항목: (문맥, 한국어, 번역). 문맥이 없으면 빈 글자.
pub type Entry = (String, String, String);

/// 한 언어의 번역 표. 처음 쓸 때 한 번 만들어 프로세스가 끝날 때까지 둔다.
#[derive(Debug, Default)]
pub struct Table {
    /// 문맥 없는 항목: 한국어 → 번역.
    plain: HashMap<String, String>,
    /// 문맥 있는 항목: `문맥 \u{1} 한국어` → 번역.
    contextual: HashMap<String, String>,
}

pub fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// 조각 하나의 항목들과 읽지 못한 줄(줄 번호와 까닭). 틀린 줄은 건너뛰므로 화면은 깨지지 않는다(테스트는 틀린
/// 줄이 없기를 요구한다).
pub fn parse(text: &str) -> (Vec<Entry>, Vec<String>) {
    let mut entries = Vec::new();
    let mut errors = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        let (context, source, translation) = match cols.as_slice() {
            [source, translation] => ("", *source, *translation),
            [context, source, translation] if !context.is_empty() => (*context, *source, *translation),
            _ => {
                errors.push(format!(
                    "line {}: expected `korean<TAB>translation` or `context<TAB>korean<TAB>translation`",
                    n + 1
                ));
                continue;
            }
        };
        if source.is_empty() || translation.is_empty() {
            errors.push(format!("line {}: empty column", n + 1));
            continue;
        }
        entries.push((unescape(context), unescape(source), unescape(translation)));
    }
    (entries, errors)
}

impl Table {
    /// 조각들을 이어 읽는다. 같은 열쇠가 여러 조각에 있으면 뒤의 것이 남는다(테스트는 값이 다르지 않기를 요구한다).
    pub fn new(fragments: &[(&str, &str)]) -> Self {
        let mut table = Table::default();
        for (_, text) in fragments {
            for (context, source, translation) in parse(text).0 {
                if context.is_empty() {
                    table.plain.insert(source, translation);
                } else {
                    table.contextual.insert(format!("{context}\u{1}{source}"), translation);
                }
            }
        }
        table
    }

    pub fn plain(&self, source: &str) -> Option<&str> {
        self.plain.get(source).map(String::as_str)
    }

    pub fn contextual(&self, context: &str, source: &str) -> Option<&str> {
        self.contextual
            .get(&format!("{context}\u{1}{source}"))
            .map(String::as_str)
    }
}

/// 틀의 `{이름}` 자리들(나온 차례).
pub fn placeholders(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            break;
        };
        out.push(&after[..close]);
        rest = &after[close + 1..];
    }
    out
}
