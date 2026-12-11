//! 프로젝트 패널 항목의 복제·지우기, 새 빈과 시퀀스 ▸ 하위 시퀀스 만들기(FilmCraft
//! `crates/ui-egui/src/panels/project_views.rs`의 항목 메뉴). 편집 자체는 코어의 [`EditCommand::DuplicateItems`]·
//! [`EditCommand::ClearItems`]·[`EditCommand::NewBin`]·[`EditCommand::MakeSubsequence`]이고, 여기서는 무엇을 고르고
//! 무엇을 열지 정한다.
//!
//! - 복제하면 사본을 고른다.
//! - 새 빈은 고르고 바로 이름 바꾸기 창을 연다(FilmCraft와 같다).
//! - 시퀀스가 쓰는 항목을 지우려 하면 먼저 묻는다(프리미어와 같다). 소스 모니터에 열려 있던 항목이면 닫힌다.
//! - 하위 시퀀스는 프로젝트 패널에서 고르고 소스 모니터에 연다(FilmCraft와 같다). 타임라인은 그대로다.

use katarina_core::{AssetId, ClipId, EditCommand, Label, MediaAsset, Tick};
use katarina_i18n::t;

use super::{KatarinaApp, MessageKind, Pick, Prompt};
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

    /// 프로젝트 패널에서 고른 항목(빈 포함, 고른 순서).
    pub(super) fn chosen_project_items(&self) -> Vec<AssetId> {
        let all = self.project_item_ids();
        self.chosen_assets
            .iter()
            .copied()
            .filter(|id| all.contains(id))
            .collect()
    }

    /// 시퀀스로 만들 수 있는 항목인지(원본, 시퀀스, 합성 항목. 빈과 그래픽은 아니다).
    pub(super) fn is_clip_item(&self, item: AssetId) -> bool {
        self.project
            .asset(item)
            .is_some_and(|a| a.info.kind != katarina_core::MediaKind::Graphic)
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
            self.choose(Some(bin));
            self.open_item_rename(bin);
        }
    }

    /// 편집 ▸ 레이블이 붙일 곳: 프로젝트 패널에 초점이 있거나 고른 클립이 없으면 프로젝트 패널에서 고른 항목(빈
    /// 포함), 아니면 타임라인에서 고른 클립.
    pub(super) fn label_targets(&self) -> (Vec<AssetId>, Vec<ClipId>) {
        let clips = self.project.selection().to_vec();
        if self.focused_panel() != Some(Panel::Project) && !clips.is_empty() {
            return (Vec::new(), clips);
        }
        let all = self.project_item_ids();
        let items = self
            .chosen_assets
            .iter()
            .copied()
            .filter(|id| all.contains(id))
            .collect();
        (items, Vec::new())
    }

    /// 편집 ▸ 복제가 복제할 항목: 프로젝트 패널에서 고른 항목(빈은 복제하지 않는다).
    pub(super) fn duplicate_targets(&self) -> Vec<AssetId> {
        let bins: Vec<AssetId> = self.project.bins().iter().map(|b| b.id).collect();
        let all = self.project_item_ids();
        self.chosen_assets
            .iter()
            .copied()
            .filter(|id| all.contains(id) && !bins.contains(id))
            .collect()
    }

    /// 편집 ▸ 레이블 ▸ 레이블 그룹 선택(FilmCraft `select_label_group`): 고른 클립과 같은 레이블의 클립을 보는
    /// 시퀀스에서 모두 고르거나, 고른 항목과 같은 레이블의 항목을 프로젝트에서 모두 고른다.
    pub(super) fn select_label_group(&mut self) {
        let (items, clips) = self.label_targets();
        if let Some(seq) = self.project.sequence().filter(|_| !clips.is_empty()) {
            let labels: Vec<Label> = clips
                .iter()
                .filter_map(|id| seq.clip(*id).map(|(_, c)| self.project.clip_label(c)))
                .collect();
            let all: Vec<ClipId> = seq
                .clips()
                .filter(|c| labels.contains(&self.project.clip_label(c)))
                .map(|c| c.id)
                .collect();
            self.project.set_selection(all);
            return;
        }
        let labels: Vec<Label> = items.iter().map(|id| self.project.item_label(*id)).collect();
        let all: Vec<AssetId> = self
            .project_item_ids()
            .into_iter()
            .filter(|id| labels.contains(&self.project.item_label(*id)))
            .collect();
        self.chosen_anchor = all.first().copied();
        self.chosen_assets = all;
    }

    /// 편집 ▸ 일치 항목 모두 선택: 고른 클립과 같은 원본의 클립을 보는 시퀀스에서 모두 고른다.
    pub(super) fn select_all_matching(&mut self) {
        let Some(seq) = self.project.sequence() else { return };
        let sources: Vec<AssetId> = self
            .project
            .selection()
            .iter()
            .filter_map(|id| seq.clip(*id).map(|(_, c)| c.asset))
            .collect();
        let all: Vec<ClipId> = seq
            .clips()
            .filter(|c| sources.contains(&c.asset))
            .map(|c| c.id)
            .collect();
        self.project.set_selection(all);
    }

    /// 클립으로 바꾸기 ▸ 빈에서의 새 원본: 프로젝트 패널에서 마지막으로 고른 항목(빈 말고).
    pub(super) fn replacement_from_bin(&self) -> Option<AssetId> {
        let bins: Vec<AssetId> = self.project.bins().iter().map(|b| b.id).collect();
        let all = self.project_item_ids();
        self.chosen_assets
            .iter()
            .rev()
            .copied()
            .find(|id| all.contains(id) && !bins.contains(id))
    }

    /// 클립 ▸ 클립으로 바꾸기: 소스 모니터에서는 소스의 시작 표시(없으면 처음)부터, 프레임 일치는 소스 모니터의
    /// 프레임이 시퀀스 재생 헤드에 오게, 빈에서는 고른 항목의 시작 표시부터.
    pub(super) fn replace_with_clip(&mut self, command: crate::menu::Command) {
        use crate::menu::Command;
        let clips = self.project.selection().to_vec();
        let (item, matched) = match command {
            Command::ReplaceFromBin => match self.replacement_from_bin() {
                Some(item) => (item, None),
                None => return,
            },
            _ => {
                let Some(source) = &self.source else { return };
                let here = source.rate.frame_to_tick(source.position());
                let matched =
                    (command == Command::ReplaceFromSourceMatchFrame).then(|| (here, self.project.playhead()));
                (source.asset, matched)
            }
        };
        let offset = self.project.asset(item).map_or(Tick(0), MediaAsset::source_offset);
        let source_in = Tick(self.project.source_marks(item).mark_in.unwrap_or_default().0 + offset.0);
        self.edit(EditCommand::ReplaceWithClip {
            clips,
            item,
            source_in,
            matched,
        });
    }

    /// 지워진 항목을 프로젝트 패널의 고른 것에서 뺀다.
    pub(super) fn forget_gone_items(&mut self) {
        let all = self.project_item_ids();
        self.chosen_assets.retain(|id| all.contains(id));
        if self.chosen_anchor.is_some_and(|id| !all.contains(&id)) {
            self.chosen_anchor = self.chosen_assets.first().copied();
        }
    }

    /// 지우기(Delete)가 프로젝트 항목을 다루는지: 프로젝트 패널에 포커스가 있고 검색란에 커서가 없다(그러면
    /// 타임라인의 선택은 지우지 않는다, 프리미어와 같다).
    pub(super) fn project_panel_clears(&self) -> bool {
        self.focused_panel() == Some(Panel::Project) && !self.ctx.text_edit_focused()
    }

    /// 지우기(Delete)가 지울 프로젝트 항목들: [`Self::project_panel_clears`]일 때 고른 항목. 패널에 보이는 것만(다른
    /// 빈으로 옮겼거나 검색에 걸리지 않으면 고른 것으로 치지 않는다).
    pub(super) fn project_items_to_clear(&self) -> Vec<AssetId> {
        if !self.project_panel_clears() {
            return Vec::new();
        }
        self.shown_chosen()
    }

    /// 고른 항목들 가운데 패널에 보이는 것(고른 순서).
    pub(super) fn shown_chosen(&self) -> Vec<AssetId> {
        let all = self.project_item_ids();
        self.chosen_assets
            .iter()
            .copied()
            .filter(|id| all.contains(id) && self.project_item_shown(*id))
            .collect()
    }

    /// 항목 `item`의 메뉴 명령과 끌기가 다루는 것: 고른 것 가운데 하나면 고른 것 모두, 아니면 그것만(프리미어와
    /// 같다).
    pub(super) fn item_targets(&self, item: AssetId) -> Vec<AssetId> {
        let chosen = self.shown_chosen();
        if chosen.contains(&item) { chosen } else { vec![item] }
    }

    /// 프로젝트 패널의 항목을 누른 방법대로 고른다.
    pub(super) fn pick_item(&mut self, item: AssetId, pick: Pick) {
        match pick {
            Pick::Keep if self.chosen_assets.contains(&item) => {}
            Pick::Only | Pick::Keep => self.choose(Some(item)),
            Pick::Toggle => {
                match self.chosen_assets.iter().position(|c| *c == item) {
                    Some(at) => {
                        self.chosen_assets.remove(at);
                    }
                    None => self.chosen_assets.push(item),
                }
                self.chosen_anchor = Some(item);
            }
            Pick::Range { add } => {
                let order = self.shown_item_ids();
                let at = |id: AssetId| order.iter().position(|o| *o == id);
                let (Some(from), Some(to)) = (self.chosen_anchor.and_then(at), at(item)) else {
                    // 범위의 다른 끝이 보이지 않으면 그냥 누른 것과 같다.
                    self.choose(Some(item));
                    return;
                };
                if !add {
                    self.chosen_assets.clear();
                }
                // 누른 항목이 마지막(대표)이 되게 다른 끝부터 담는다.
                let range: Vec<AssetId> = if from <= to {
                    order[from..=to].to_vec()
                } else {
                    order[to..=from].iter().rev().copied().collect()
                };
                self.chosen_assets.retain(|c| !range.contains(c));
                self.chosen_assets.extend(range);
            }
        }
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
        let cleared = self.project.with_contents(&items);
        self.chosen_assets.retain(|id| !cleared.contains(id));
        if self.chosen_anchor.is_some_and(|id| cleared.contains(&id)) {
            self.chosen_anchor = None;
        }
        self.edit(EditCommand::ClearItems { items });
    }

    /// 항목들을 복제하고 사본들을 고른다.
    pub(super) fn duplicate_items(&mut self, items: Vec<AssetId>) {
        let before = self.project_item_ids();
        self.edit(EditCommand::DuplicateItems { items });
        let copies: Vec<AssetId> = self
            .project_item_ids()
            .into_iter()
            .filter(|id| !before.contains(id))
            .collect();
        if !copies.is_empty() {
            self.chosen_anchor = copies.first().copied();
            self.chosen_assets = copies;
        }
    }

    /// 시퀀스 ▸ 하위 시퀀스 만들기: 만든 시퀀스를 고르고 소스 모니터에 연다.
    pub(super) fn make_subsequence(&mut self) {
        let before = self.project.sequences().count();
        let clips = self.project.selection().to_vec();
        self.edit(EditCommand::MakeSubsequence { clips });
        if self.project.sequences().count() == before {
            // 고른 클립이 모두 시작~끝 표시 밖이거나, 표시 안의 대상 트랙이 비었다.
            self.say(MessageKind::Error, t!("하위 시퀀스로 복사할 클립이 없습니다."));
        } else if let Some(id) = self.project.sequences().last().map(|s| s.id()) {
            self.choose(Some(id));
            self.open_source(id, 0);
        }
    }
}
