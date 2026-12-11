//! FCP7 XML과 FCPXML에 쓰는 작은 XML 읽기·쓰기. 읽기는 요소·속성·글자·CDATA와 기본 개체(`&amp;` 등, 숫자
//! 참조)만 다루고, 주석·처리 지시·DOCTYPE은 건너뛴다. 개체를 정의하는 내부 DTD는 받지 않는다.

use std::fmt::Display;

use katarina_i18n::{t, tf};

/// 요소.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Element {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Element>,
    /// 바로 안의 글자(CDATA 포함)를 이어 붙인 것.
    pub text: String,
}

impl Element {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    pub fn child(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.name == name)
    }

    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Element> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }

    /// 자식 요소의 글자(앞뒤 공백 없이).
    pub fn text_of(&self, name: &str) -> Option<&str> {
        self.child(name).map(|c| c.text.trim())
    }

    pub fn number(&self, name: &str) -> Option<f64> {
        self.text_of(name)?.parse::<f64>().ok().filter(|v| v.is_finite())
    }

    /// 정수(소수는 반올림). 시간으로 쓰므로 ±[`super::MAX_TICKS`] 안으로 자른다.
    pub fn integer(&self, name: &str) -> Option<i64> {
        let text = self.text_of(name)?;
        let limit = super::MAX_TICKS;
        text.parse::<i64>()
            .ok()
            .or_else(|| {
                text.parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite())
                    .map(|v| v.round() as i64)
            })
            .map(|v| v.clamp(-limit, limit))
    }

    /// `TRUE`/`FALSE`(대소문자 무시), `1`/`0`.
    pub fn flag(&self, name: &str) -> Option<bool> {
        match self.text_of(name)?.to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" => Some(true),
            "false" | "0" | "no" => Some(false),
            _ => None,
        }
    }

    /// `path`(`/`로 나눈 자식 이름들)의 요소.
    pub fn at(&self, path: &str) -> Option<&Element> {
        path.split('/').try_fold(self, |e, name| e.child(name))
    }
}

/// 요소가 이보다 깊으면 읽지 않는다.
const MAX_DEPTH: usize = 512;

/// 문서의 뿌리 요소.
pub(crate) fn parse(text: &str) -> Result<Element, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut stack: Vec<Element> = Vec::new();
    let mut root: Option<Element> = None;
    let mut i = 0;
    let bytes = text.as_bytes();
    while i < bytes.len() {
        if bytes[i] != b'<' {
            let end = text[i..].find('<').map_or(text.len(), |n| i + n);
            let raw = &text[i..end];
            if let Some(top) = stack.last_mut() {
                top.text.push_str(&decode(raw)?);
            } else if !raw.trim().is_empty() {
                return Err(t!("XML 요소 밖에 글자가 있습니다.").into());
            }
            i = end;
            continue;
        }
        let rest = &text[i..];
        if rest.starts_with("<?") {
            i += rest.find("?>").ok_or(t!("XML 처리 지시가 닫히지 않았습니다."))? + 2;
        } else if rest.starts_with("<!--") {
            i += rest.find("-->").ok_or(t!("XML 주석이 닫히지 않았습니다."))? + 3;
        } else if rest.starts_with("<![CDATA[") {
            let end = rest.find("]]>").ok_or(t!("CDATA가 닫히지 않았습니다."))?;
            if let Some(top) = stack.last_mut() {
                top.text.push_str(&rest[9..end]);
            }
            i += end + 3;
        } else if rest.starts_with("<!") {
            // DOCTYPE: 내부 부분 집합(`[...]`)이 있으면 개체 정의가 없을 때만 건너뛴다.
            let mut depth = 0;
            let mut end = None;
            for (n, c) in rest.char_indices().skip(2) {
                match c {
                    '[' => depth += 1,
                    ']' => depth -= 1,
                    '>' if depth <= 0 => {
                        end = Some(n);
                        break;
                    }
                    _ => {}
                }
            }
            let end = end.ok_or(t!("DOCTYPE이 닫히지 않았습니다."))?;
            if rest[..end].contains("<!ENTITY") {
                return Err(t!("개체를 정의하는 DTD가 있는 XML은 읽지 않습니다.").into());
            }
            i += end + 1;
        } else if let Some(close) = rest.strip_prefix("</") {
            let end = close.find('>').ok_or(t!("닫는 태그가 끝나지 않았습니다."))?;
            let name = close[..end].trim();
            let done = stack.pop().ok_or(t!("여는 태그 없이 닫는 태그가 있습니다."))?;
            if done.name != name {
                return Err(tf!("<{open}>이(가) </{name}>로 닫혔습니다.", open = done.name, name));
            }
            match stack.last_mut() {
                Some(parent) => parent.children.push(done),
                None => root = Some(done),
            }
            i += end + 3;
        } else {
            let (element, empty, used) = open_tag(&rest[1..])?;
            i += used + 1;
            if root.is_some() {
                return Err(t!("XML 뿌리 요소가 둘 이상입니다.").into());
            }
            if empty {
                match stack.last_mut() {
                    Some(parent) => parent.children.push(element),
                    None => root = Some(element),
                }
            } else {
                if stack.len() >= MAX_DEPTH {
                    return Err(t!("XML이 너무 깊습니다.").into());
                }
                stack.push(element);
            }
        }
    }
    if let Some(open) = stack.last() {
        return Err(tf!("<{name}>이(가) 닫히지 않았습니다.", name = open.name));
    }
    root.ok_or_else(|| t!("XML 요소가 없습니다.").into())
}

/// `<` 뒤의 여는 태그: (요소, 빈 요소인지, 읽은 바이트 수).
fn open_tag(text: &str) -> Result<(Element, bool, usize), String> {
    let name_end = text
        .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
        .ok_or(t!("태그가 끝나지 않았습니다."))?;
    let mut element = Element {
        name: text[..name_end].to_string(),
        ..Element::default()
    };
    if element.name.is_empty() {
        return Err(t!("이름 없는 태그가 있습니다.").into());
    }
    let mut i = name_end;
    loop {
        let rest = &text[i..];
        let skipped = rest.len() - rest.trim_start().len();
        i += skipped;
        let rest = &text[i..];
        if rest.starts_with("/>") {
            return Ok((element, true, i + 2));
        }
        if rest.starts_with('>') {
            return Ok((element, false, i + 1));
        }
        let eq = rest.find('=').ok_or(t!("속성에 값이 없습니다."))?;
        let key = rest[..eq].trim().to_string();
        let value = rest[eq + 1..].trim_start();
        let offset = rest.len() - value.len();
        let quote = value
            .chars()
            .next()
            .filter(|c| *c == '"' || *c == '\'')
            .ok_or(t!("속성 값에 따옴표가 없습니다."))?;
        let close = value[1..].find(quote).ok_or(t!("속성 값이 닫히지 않았습니다."))?;
        let raw = &value[1..1 + close];
        let normalized: String = raw.chars().map(|c| if c.is_whitespace() { ' ' } else { c }).collect();
        element.attrs.push((key, decode(&normalized)?));
        i += offset + close + 2;
    }
}

/// 개체 참조를 푼다.
fn decode(text: &str) -> Result<String, String> {
    if !text.contains('&') {
        return Ok(text.to_string());
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let end = rest[at..].find(';').ok_or(t!("XML 개체 참조가 끝나지 않았습니다."))?;
        let entity = &rest[at + 1..at + end];
        let c = match entity {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let code = if let Some(hex) = entity.strip_prefix("#x").or_else(|| entity.strip_prefix("#X")) {
                    u32::from_str_radix(hex, 16).ok()
                } else if let Some(dec) = entity.strip_prefix('#') {
                    dec.parse::<u32>().ok()
                } else {
                    None
                };
                code.and_then(char::from_u32)
                    .ok_or_else(|| tf!("XML 개체 &{entity};을(를) 모릅니다.", entity))?
            }
        };
        out.push(c);
        rest = &rest[at + end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// 글자를 XML에 넣을 수 있게(제어 문자는 뺀다).
pub(crate) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            '\t' => out.push_str("&#9;"),
            c if (c as u32) < 0x20 => {}
            c => out.push(c),
        }
    }
    out
}

/// 들여쓴 XML 쓰기(두 칸, 한 줄에 요소 하나).
pub(crate) struct Writer {
    out: String,
    stack: Vec<String>,
}

impl Writer {
    pub fn new(doctype: &str) -> Self {
        Self {
            out: format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE {doctype}>\n"),
            stack: Vec::new(),
        }
    }

    fn tag(&mut self, name: &str, attrs: &[(&str, String)]) {
        for _ in 0..self.stack.len() {
            self.out.push_str("  ");
        }
        self.out.push('<');
        self.out.push_str(name);
        for (k, v) in attrs {
            self.out.push_str(&format!(" {k}=\"{}\"", escape(v)));
        }
    }

    pub fn open(&mut self, name: &str, attrs: &[(&str, String)]) {
        self.tag(name, attrs);
        self.out.push_str(">\n");
        self.stack.push(name.to_string());
    }

    pub fn empty(&mut self, name: &str, attrs: &[(&str, String)]) {
        self.tag(name, attrs);
        self.out.push_str("/>\n");
    }

    pub fn text(&mut self, name: &str, value: impl Display) {
        self.tag(name, &[]);
        self.out
            .push_str(&format!(">{}</{name}>\n", escape(&value.to_string())));
    }

    pub fn close(&mut self) {
        let name = self.stack.pop().expect("an open element");
        for _ in 0..self.stack.len() {
            self.out.push_str("  ");
        }
        self.out.push_str(&format!("</{name}>\n"));
    }

    pub fn finish(mut self) -> String {
        while !self.stack.is_empty() {
            self.close();
        }
        self.out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn documents_are_read_with_entities_cdata_and_doctype() {
        let doc = parse(
            "\u{feff}<?xml version=\"1.0\"?>\n<!DOCTYPE xmeml>\n<!-- c -->\n<a x='1 &amp; 2' y=\"&#x41;\">\
             <b>t &lt;1&gt;</b><c/><b><![CDATA[<raw>]]></b></a>",
        )
        .unwrap();
        assert_eq!(doc.name, "a");
        assert_eq!(doc.attr("x"), Some("1 & 2"));
        assert_eq!(doc.attr("y"), Some("A"));
        let texts: Vec<&str> = doc.all("b").map(|b| b.text.as_str()).collect();
        assert_eq!(texts, ["t <1>", "<raw>"]);
        assert!(doc.child("c").is_some());
        assert!(parse("<a><b></a>").is_err());
        assert!(parse("<!DOCTYPE a [<!ENTITY x \"y\">]><a>&x;</a>").is_err());
        assert!(parse("<a>&nope;</a>").is_err());
    }

    #[test]
    fn written_text_reads_back() {
        let mut w = Writer::new("x");
        w.open("x", &[("name", "a\"b<c>\n".into())]);
        w.text("t", "1 & 2");
        w.empty("e", &[]);
        let text = w.finish();
        let doc = parse(&text).unwrap();
        assert_eq!(doc.attr("name"), Some("a\"b<c>\n"));
        assert_eq!(doc.text_of("t"), Some("1 & 2"));
    }
}
