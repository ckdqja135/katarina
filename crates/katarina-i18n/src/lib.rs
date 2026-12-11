//! Katarina 화면 글자의 번역(FilmCraft `crates/ui-egui/src/i18n.rs`와 같은 방식). 코드의 글자는 한국어이고 그대로
//! 번역 표의 열쇠다. 언어마다 표 조각(`src/<언어 코드>/**/*.tsv`, 형식은 [`table`])을 두고, 그 글자를 만드는 자리에서
//! 지금 언어([`current`])로 바꾼다. 표에 없는 글자는 한국어로 보이므로 번역을 조금씩 늘려 갈 수 있다.
//!
//! - [`t!`]: 글자 리터럴을 지금 언어로(`&'static str`). 이름, 단추, 제목, 도구 설명, 알림에 쓴다.
//! - [`tf!`]: `{이름}` 자리가 있는 틀을 옮긴 뒤 값을 채운다(`format!` 대신). 번역은 자리 순서를 바꿔도 된다.
//! - [`tc!`]: 같은 한국어를 자리마다 달리 옮길 때(메뉴 "편집"은 Edit, 작업 영역 "편집"은 Editing) 문맥을 붙인다.
//! - [`tn!`]: `const` 표처럼 함수를 부를 수 없는 자리의 글자에 번역할 글자라는 표시만 한다(값은 그대로). 그릴 때
//!   [`t_dyn`]으로 바꾼다.
//! - [`t_dyn`]: 리터럴이 아닌 글자(표의 열쇠와 똑같은 글자가 실행 중에 오는 것)를 지금 언어로.
//!
//! 지금 언어는 프로세스 전체에 하나다(작업 스레드가 만드는 알림도 같은 언어). 설정 파일에 남기거나 비교하는 값(직렬화
//! 값, 파일 이름, 사전 설정 열쇠, 프로젝트에 남는 이름)은 옮기지 않는다.
//!
//! 영어 표는 FilmCraft(MIT/Apache-2.0)의 한국어 번역(`ko.tsv`)에 같은 한국어가 있으면 그 영어 원문을 쓴다.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

pub mod table;

mod fragments {
    include!(concat!(env!("OUT_DIR"), "/fragments.rs"));
}

use table::Table;

/// 화면 언어. 한국어가 원문이다.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Language {
    #[default]
    Ko,
    En,
}

/// 언어마다의 번역 표(처음 쓸 때 만든다).
static TABLES: [OnceLock<Table>; Language::ALL.len()] = [const { OnceLock::new() }; Language::ALL.len()];

impl Language {
    /// 고를 수 있는 언어(편집 ▸ 언어와 설정 ▸ 일반 ▸ 인터페이스 언어의 차례).
    pub const ALL: [Language; 2] = [Language::Ko, Language::En];

    /// 설정 파일에 남기는 코드(`general.interface_language`). [`Language::parse`]가 다시 읽는다. 번역 표 조각의
    /// 폴더 이름(`src/en/`)이기도 하다.
    pub const fn code(self) -> &'static str {
        match self {
            Language::Ko => "ko",
            Language::En => "en",
        }
    }

    pub fn parse(code: &str) -> Option<Language> {
        Language::ALL.into_iter().find(|l| l.code() == code)
    }

    /// 그 언어로 쓴 언어 이름(어느 언어로 보든 같다).
    pub const fn name(self) -> &'static str {
        match self {
            Language::Ko => "한국어",
            Language::En => "English",
        }
    }

    /// 설정 ▸ 일반 ▸ 인터페이스 언어 ▸ 시스템 언어(FilmCraft `Language::from_locales`): 사용자가 고른 언어들(BCP 47이나
    /// POSIX 꼴 `ko-KR`, `en_US.UTF-8`, 앞의 것이 먼저) 가운데 화면이 가진 첫 언어, 없으면 영어.
    pub fn from_locales(tags: &[String]) -> Language {
        tags.iter()
            .find_map(|tag| {
                let primary = tag.split(['-', '_', '.', '@']).next().unwrap_or_default();
                Language::ALL
                    .into_iter()
                    .find(|l| primary.eq_ignore_ascii_case(l.code()))
            })
            .unwrap_or(Language::En)
    }

    /// 이 언어의 번역 표 조각들(조각 이름, 내용). 한국어는 원문이라 없다.
    pub fn fragments(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Language::Ko => &[],
            _ => fragments::fragments(self.code()),
        }
    }

    fn table(self) -> Option<&'static Table> {
        if self == Language::Ko {
            return None;
        }
        Some(TABLES[self as usize].get_or_init(|| Table::new(self.fragments())))
    }

    /// 표에 있는 번역. 문맥이 있으면 그 문맥의 항목을 먼저, 없으면 문맥 없는 항목을 본다. 한국어나 표에 없는 글자는 `None`.
    pub fn lookup(self, context: Option<&str>, text: &str) -> Option<&'static str> {
        let table = self.table()?;
        context
            .and_then(|c| table.contextual(c, text))
            .or_else(|| table.plain(text))
    }

    /// 한국어 글자를 이 언어로. 표에 없으면 그대로.
    pub fn tr(self, text: &str) -> &str {
        self.lookup(None, text).unwrap_or(text)
    }

    /// [`Language::tr`]과 같고, 문맥이 있는 항목을 먼저 본다.
    pub fn tr_ctx<'a>(self, context: &str, text: &'a str) -> &'a str {
        self.lookup(Some(context), text).unwrap_or(text)
    }
}

/// 지금 화면 언어([`Language`]의 차례 번호).
static CURRENT: AtomicU8 = AtomicU8::new(Language::Ko as u8);

/// 화면 언어를 바꾼다. 다음에 그리는 글자부터 이 언어다(egui는 프레임마다 모두 다시 그린다).
pub fn set_current(language: Language) {
    CURRENT.store(language as u8, Ordering::Relaxed);
}

/// 지금 화면 언어. 정하기 전에는 한국어다(테스트는 늘 한국어로 돈다).
pub fn current() -> Language {
    Language::ALL
        .get(usize::from(CURRENT.load(Ordering::Relaxed)))
        .copied()
        .unwrap_or_default()
}

/// 한국어 글자를 지금 언어로([`t!`]가 리터럴에 쓴다). 실행 중에 오는 글자는 표의 열쇠와 똑같을 때만 바뀐다.
pub fn t_dyn(text: &str) -> &str {
    current().tr(text)
}

/// [`t_dyn`]과 같고, `context` 문맥의 항목을 먼저 본다([`tc!`]).
pub fn t_ctx<'a>(context: &str, text: &'a str) -> &'a str {
    current().tr_ctx(context, text)
}

/// `{이름}` 자리를 채운다. 모르는 자리는 그대로 둔다.
pub fn fmt(template: &str, args: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some((before, after)) = rest.split_once('{') {
        out.push_str(before);
        let Some((name, tail)) = after.split_once('}') else {
            out.push('{');
            out.push_str(after);
            return out;
        };
        match args.iter().find(|(key, _)| *key == name) {
            Some((_, value)) => out.push_str(value),
            None => {
                out.push('{');
                out.push_str(name);
                out.push('}');
            }
        }
        rest = tail;
    }
    out.push_str(rest);
    out
}

/// 한국어 글자 리터럴을 지금 언어로: `t!("저장")`. `&'static str`.
#[macro_export]
macro_rules! t {
    ($s:literal) => {
        $crate::t_dyn($s)
    };
}

/// 문맥이 붙은 [`t!`]: `tc!("workspace", "편집")`. 표에 그 문맥의 항목이 없으면 문맥 없는 항목을 쓴다.
#[macro_export]
macro_rules! tc {
    ($context:literal, $s:literal) => {
        $crate::t_ctx($context, $s)
    };
}

/// 번역할 글자라는 표시만 한다(값은 그 리터럴 그대로라 `const`에 쓸 수 있다). 그릴 때 [`t_dyn`]으로 바꾼다.
#[macro_export]
macro_rules! tn {
    ($s:literal) => {
        $s
    };
}

/// `{이름}` 자리가 있는 틀을 옮기고 채운다: `tf!("클립 {n}개", n = clips.len())`, 같은 이름의 변수는
/// `tf!("{name} 저장됨", name)`. 값은 `Display`로 쓴다(소수 자리 같은 꼴은 먼저 `format!`으로 만든다).
#[macro_export]
macro_rules! tf {
    (@v $k:ident = $v:expr) => {
        $v
    };
    (@v $k:ident) => {
        $k
    };
    ($s:literal $(, $k:ident $(= $v:expr)?)* $(,)?) => {
        $crate::fmt(
            $crate::t_dyn($s),
            &[$((stringify!($k), ::std::string::ToString::to_string(&$crate::tf!(@v $k $(= $v)?)).as_str())),*],
        )
    };
}

#[cfg(test)]
mod tests;
