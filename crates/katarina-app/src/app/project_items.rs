//! 프로젝트 패널 항목의 복제·지우기와 시퀀스 ▸ 하위 시퀀스 만들기(FilmCraft `crates/ui-egui/src/panels/project_views.rs`의
//! 항목 메뉴). 편집 자체는 코어의 [`EditCommand::DuplicateItems`]·[`EditCommand::ClearItems`]·
//! [`EditCommand::MakeSubsequence`]이고, 여기서는 무엇을 고르고 무엇을 열지 정한다.
//!
//! - 복제하면 사본을 고른다.
//! - 시퀀스가 쓰는 항목을 지우려 하면 먼저 묻는다(프리미어와 같다). 소스 모니터에 열려 있던 항목이면 닫힌다.
//! - 하위 시퀀스는 프로젝트 패널에서 고르고 소스 모니터에 연다(FilmCraft와 같다). 타임라인은 그대로다.

use katarina_core::{AssetId, EditCommand};

use super::{KatarinaApp, MessageKind, Prompt};
use crate::dock::Panel;

impl KatarinaApp {
    /// 프로젝트 패널의 모든 항목(원본, 시퀀스, 소스 그래픽).
    fn project_item_ids(&self) -> Vec<AssetId> {
        let assets = self.project.assets().iter().map(|a| a.id);
        let sequences = self.project.sequences().map(|s| s.id());
        let graphics = self.project.source_graphics().into_iter().map(|g| g.id);
        assets.chain(sequences).chain(graphics).collect()
    }

    /// 지우기(Delete)가 지울 프로젝트 항목: 프로젝트 패널에 포커스가 있고 검색란에 커서가 없을 때 고른 항목.
    pub(super) fn project_item_to_clear(&self) -> Option<AssetId> {
        if self.focused_panel() != Some(Panel::Project) || self.ctx.text_edit_focused() {
            return None;
        }
        self.chosen_asset.filter(|id| self.project_item_ids().contains(id))
    }

    /// 항목들을 지운다. 시퀀스가 그 항목을 쓰면 먼저 묻는다.
    pub(super) fn ask_clear_items(&mut self, items: Vec<AssetId>) {
        let used = self
            .project
            .sequences()
            .any(|s| s.clips().any(|c| items.contains(&c.asset)));
        if used {
            self.prompt = Some(Prompt::ClearUsed(items));
        } else {
            self.clear_items(items);
        }
    }

    pub(super) fn clear_items(&mut self, items: Vec<AssetId>) {
        if self.chosen_asset.is_some_and(|id| items.contains(&id)) {
            self.chosen_asset = None;
        }
        self.edit(EditCommand::ClearItems { items });
    }

    /// 항목을 복제하고 사본을 고른다.
    pub(super) fn duplicate_item(&mut self, item: AssetId) {
        let before = self.project_item_ids();
        self.edit(EditCommand::DuplicateItems { items: vec![item] });
        if let Some(copy) = self.project_item_ids().into_iter().find(|id| !before.contains(id)) {
            self.chosen_asset = Some(copy);
        }
    }

    /// 시퀀스 ▸ 하위 시퀀스 만들기: 만든 시퀀스를 고르고 소스 모니터에 연다.
    pub(super) fn make_subsequence(&mut self) {
        let before = self.project.sequences().count();
        let clips = self.project.selection().to_vec();
        self.edit(EditCommand::MakeSubsequence { clips });
        if self.project.sequences().count() == before {
            // 고른 클립이 모두 시작~끝 표시 밖이거나, 표시 안의 대상 트랙이 비었다.
            self.say(MessageKind::Error, "하위 시퀀스로 복사할 클립이 없습니다.");
        } else if let Some(id) = self.project.sequences().last().map(|s| s.id()) {
            self.chosen_asset = Some(id);
            self.open_source(id, 0);
        }
    }
}
