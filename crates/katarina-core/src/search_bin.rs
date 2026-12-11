//! 찾기 조건과 검색 빈(파일 ▸ 새로 만들기 ▸ 검색 빈). FilmCraft `crates/project/src/find.rs`의 `FindOp`·`FindRow`·
//! `FindQuery`·`SearchBin`과 `crates/engine/src/project_tools.rs`(`file.newSearchBin`, `project.deleteSearchBin`)를
//! 따른다(MIT/Apache-2.0).
//!
//! 검색 빈은 찾기 조건을 저장해 둔 빈이다. 내용은 보일 때마다 조건으로 다시 찾으므로 프로젝트의 모든 변화를 따른다.
//! 검색 빈은 프로젝트 패널의 맨 위에만 있고, 항목이 그 안으로 옮겨지지 않는다. 열마다 찾을 글자는 화면이 만든다:
//! 조건은 열의 이름표([`FindRow::column`])만 적는다.

use serde::{Deserialize, Serialize};

use crate::model::AssetId;

/// 찾기 한 줄의 조건: 열의 글자와 찾을 글자를 어떻게 견주는지.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FindOp {
    #[default]
    Contains,
    /// 열의 글자 전체가 찾을 글자와 같다.
    Matches,
    BeginsWith,
    EndsWith,
    DoesNotContain,
}

impl FindOp {
    pub const ALL: [FindOp; 5] = [
        FindOp::Contains,
        FindOp::Matches,
        FindOp::BeginsWith,
        FindOp::EndsWith,
        FindOp::DoesNotContain,
    ];

    pub fn test(self, hay: &str, needle: &str) -> bool {
        match self {
            FindOp::Contains => hay.contains(needle),
            FindOp::Matches => hay == needle,
            FindOp::BeginsWith => hay.starts_with(needle),
            FindOp::EndsWith => hay.ends_with(needle),
            FindOp::DoesNotContain => !hay.contains(needle),
        }
    }
}

/// 찾기 한 줄: `<열> <조건> <글자>`. 열은 화면이 정한 이름표다("all"은 모든 열).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FindRow {
    pub column: String,
    pub op: FindOp,
    pub text: String,
}

/// 찾기 조건. 글자가 없는 줄은 보지 않고, 글자가 있는 줄이 없으면 아무것도 맞지 않는다.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FindQuery {
    pub rows: Vec<FindRow>,
    /// 모두(글자가 있는 모든 줄)를 맞춰야 하는지, 하나로 되는지.
    pub match_all: bool,
    pub case_sensitive: bool,
}

impl FindQuery {
    /// 찾을 글자가 하나도 없다.
    pub fn is_empty(&self) -> bool {
        self.rows.iter().all(|r| r.text.is_empty())
    }

    /// 항목이 조건에 맞는지. `cells`는 줄의 열에서 볼 글자들이다(모든 열이면 열마다 하나). "포함 안 함"은 어느
    /// 글자에도 없을 때, 나머지 조건은 어느 한 글자가 맞을 때 그 줄이 맞는다.
    pub fn matches<S: AsRef<str>>(&self, cells: impl Fn(&FindRow) -> Vec<S>) -> bool {
        if self.is_empty() {
            return false;
        }
        let fold = |s: &str| {
            if self.case_sensitive {
                s.to_string()
            } else {
                s.to_lowercase()
            }
        };
        let row_ok = |r: &FindRow| {
            let needle = fold(&r.text);
            let hays: Vec<String> = cells(r).iter().map(|s| fold(s.as_ref())).collect();
            if r.op == FindOp::DoesNotContain {
                hays.iter().all(|h| r.op.test(h, &needle))
            } else {
                hays.iter().any(|h| r.op.test(h, &needle))
            }
        };
        let mut rows = self.rows.iter().filter(|r| !r.text.is_empty());
        if self.match_all {
            rows.all(row_ok)
        } else {
            rows.any(row_ok)
        }
    }
}

/// 프로젝트 패널 맨 위의 검색 빈: 이름과 찾기 조건.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchBin {
    pub id: AssetId,
    pub name: String,
    pub query: FindQuery,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(rows: &[(&str, FindOp, &str)], match_all: bool) -> FindQuery {
        FindQuery {
            rows: rows
                .iter()
                .map(|(column, op, text)| FindRow {
                    column: column.to_string(),
                    op: *op,
                    text: text.to_string(),
                })
                .collect(),
            match_all,
            case_sensitive: false,
        }
    }

    #[test]
    fn rows_match_all_or_any_and_empty_rows_are_ignored() {
        let cells = |r: &FindRow| match r.column.as_str() {
            "name" => vec!["Interview A"],
            "all" => vec!["Interview A", "29.97 fps"],
            _ => vec![""],
        };
        let q = query(
            &[("name", FindOp::Contains, "interview"), ("name", FindOp::Contains, "")],
            true,
        );
        assert!(q.matches(cells));
        let q = query(
            &[
                ("name", FindOp::BeginsWith, "inter"),
                ("all", FindOp::Contains, "25 fps"),
            ],
            true,
        );
        assert!(!q.matches(cells));
        let q = FindQuery { match_all: false, ..q };
        assert!(q.matches(cells));
        assert!(!query(&[("name", FindOp::Contains, "")], true).matches(cells));
        assert!(!FindQuery::default().matches(cells));
    }

    #[test]
    fn operators_and_case() {
        let cells = |_: &FindRow| vec!["Beach Day"];
        assert!(query(&[("name", FindOp::Matches, "beach day")], true).matches(cells));
        assert!(query(&[("name", FindOp::EndsWith, "DAY")], true).matches(cells));
        assert!(!query(&[("name", FindOp::DoesNotContain, "beach")], true).matches(cells));
        let strict = FindQuery {
            case_sensitive: true,
            ..query(&[("name", FindOp::Matches, "beach day")], true)
        };
        assert!(!strict.matches(cells));
        // 모든 열의 "포함 안 함"은 어느 열에도 없어야 맞는다.
        let all = |_: &FindRow| vec!["Beach Day", "48000 Hz"];
        assert!(!query(&[("all", FindOp::DoesNotContain, "48000")], true).matches(all));
        assert!(query(&[("all", FindOp::DoesNotContain, "44100")], true).matches(all));
    }
}
