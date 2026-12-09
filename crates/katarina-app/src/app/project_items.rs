//! 프로젝트 패널 항목의 복제·지우기, 새 빈과 시퀀스 ▸ 하위 시퀀스 만들기(FilmCraft
//! `crates/ui-egui/src/panels/project_views.rs`의 항목 메뉴). 편집 자체는 코어의 [`EditCommand::DuplicateItems`]·
//! [`EditCommand::ClearItems`]·[`EditCommand::NewBin`]·[`EditCommand::MakeSubsequence`]이고, 여기서는 무엇을 고르고
//! 무엇을 열지 정한다.
//!
//! - 복제하면 사본을 고른다.
//! - 새 빈은 고르고 바로 이름 바꾸기 창을 연다(FilmCraft와 같다).
//! - 시퀀스가 쓰는 항목을 지우려 하면 먼저 묻는다(프리미어와 같다). 소스 모니터에 열려 있던 항목이면 닫힌다.
//! - 하위 시퀀스는 프로젝트 패널에서 고르고 소스 모니터에 연다(FilmCraft와 같다). 타임라인은 그대로다.

use katarina_core::{AssetId, EditCommand};

use super::{KatarinaApp, MessageKind, Prompt};
use crate::dock::Panel;

impl KatarinaApp {
    /// 프로젝트 패널의 모든 항목(원본, 시퀀스, 소스 그래픽, 합성 항목, 빈).
    pub(super) fn project_item_ids(&self) -> Vec<AssetId> {
        let assets = self.project.assets().iter().map(|a| a.id);
        let sequences = self.project.sequences().map(|s| s.id());
        let graphics = self.project.source_graphics().into_iter().map(|g| g.id);
        let synthetic = self.project.synthetic_items().iter().map(|s| s.id);
        let bins = self.project.bins().iter().map(|b| b.id);
        assets
            .chain(sequences)
            .chain(graphics)
            .chain(synthetic)
            .chain(bins)
            .collect()
    }

    /// 프로젝트 항목(빈 포함)의 이름.
    pub(super) fn item_name(&self, item: AssetId) -> Option<String> {
        self.project.asset(item).map(|a| a.name()).or_else(|| {
            let bin = self.project.bins().iter().find(|b| b.id == item);
            bin.map(|b| b.name.clone())
        })
    }

    /// 파일 ▸ 새로 만들기 ▸ 빈: 보는 빈 안에 새 빈을 만들어 고르고 이름 바꾸기 창을 연다.
    pub(super) fn new_bin(&mut self) {
        let before = self.project.bins().len();
        self.edit(EditCommand::NewBin);
        if self.project.bins().len() > before
            && let Some(bin) = self.project.bins().last().map(|b| b.id)
        {
            self.chosen_asset = Some(bin);
            self.open_item_rename(bin);
        }
    }

    /// 지우기(Delete)가 프로젝트 항목을 다루는지: 프로젝트 패널에 포커스가 있고 검색란에 커서가 없다(그러면
    /// 타임라인의 선택은 지우지 않는다, 프리미어와 같다).
    pub(super) fn project_panel_clears(&self) -> bool {
        self.focused_panel() == Some(Panel::Project) && !self.ctx.text_edit_focused()
    }

    /// 지우기(Delete)가 지울 프로젝트 항목: [`Self::project_panel_clears`]일 때 고른 항목. 패널에 보이는 것만(다른
    /// 빈으로 옮겼거나 검색에 걸리지 않으면 고른 것으로 치지 않는다).
    pub(super) fn project_item_to_clear(&self) -> Option<AssetId> {
        if !self.project_panel_clears() {
            return None;
        }
        self.chosen_asset
            .filter(|id| self.project_item_ids().contains(id) && self.project_item_shown(*id))
    }

    /// 항목들을 지운다. 시퀀스가 그 항목을(빈이면 그 안의 항목을) 쓰면 먼저 묻는다.
    pub(super) fn ask_clear_items(&mut self, items: Vec<AssetId>) {
        let all = self.project.with_contents(&items);
        let used = self
            .project
            .sequences()
            .any(|s| s.clips().any(|c| all.contains(&c.asset)));
        if used {
            self.prompt = Some(Prompt::ClearUsed(items));
        } else {
            self.clear_items(items);
        }
    }

    pub(super) fn clear_items(&mut self, items: Vec<AssetId>) {
        if self
            .chosen_asset
            .is_some_and(|id| self.project.with_contents(&items).contains(&id))
        {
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
