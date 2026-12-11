//! 모니터의 눈금자와 안내선(FilmCraft `crates/ui-egui/src/panels/monitor_view.rs`의 `rulers`·`guides`,
//! MIT/Apache-2.0). 보기 ▸ 눈금자 표시를 켜면 화면 위·왼쪽에 시퀀스(원본) 픽셀 눈금자가 생기고, 눈금자에서
//! 화면으로 끌면 안내선이 생긴다. 잠그지 않은 안내선은 끌어 옮기고, 화면 밖(눈금자)으로 끌어 놓으면 지운다.
//! Esc는 끄는 중인 안내선을 처음 자리로 되돌린다.

use eframe::egui::{self, Align2, Color32, CursorIcon, PointerButton, Rect, Sense, Stroke, Ui, pos2, vec2};
use katarina_i18n::t;
use serde::{Deserialize, Serialize};

use crate::theme;

/// 눈금자의 두께(점).
pub const RULER: f32 = 16.0;
const GUIDE_COLOR: Color32 = Color32::from_rgb(0x3d, 0xa5, 0xff);
const RULER_BG: Color32 = Color32::from_rgb(0x1a, 0x1a, 0x1a);

/// 안내선: 세로선이면 가로 위치, 가로선이면 세로 위치(화면 픽셀).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Guide {
    pub vertical: bool,
    pub position: i32,
}

/// 보기 ▸ 안내선 템플릿 ▸ 안내선을 템플릿으로 저장…으로 남긴 안내선들(설정 파일에 저장한다).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuideTemplate {
    pub name: String,
    pub guides: Vec<Guide>,
}

#[derive(Clone, Copy, Debug)]
enum Drag {
    /// 눈금자에서 새 안내선을 끄는 중.
    New { vertical: bool },
    /// 안내선 `index`를 옮기는 중(처음 자리).
    Move { index: usize, before: i32 },
}

/// 한 모니터의 눈금자·안내선 상태.
#[derive(Debug, Default)]
pub struct Guides {
    pub show_rulers: bool,
    pub show_guides: bool,
    pub lock: bool,
    pub list: Vec<Guide>,
    drag: Option<Drag>,
}

impl Guides {
    pub fn new() -> Self {
        Self {
            show_guides: true,
            ..Self::default()
        }
    }

    /// 안내선을 더한다(안내선이 보이게 된다).
    pub fn add(&mut self, guide: Guide) {
        self.list.push(guide);
        self.show_guides = true;
    }

    pub fn clear(&mut self) {
        self.list.clear();
        self.drag = None;
    }

    /// 템플릿의 안내선으로 바꾼다(안내선이 보이게 된다).
    pub fn apply(&mut self, guides: &[Guide]) {
        self.list = guides.to_vec();
        self.drag = None;
        self.show_guides = true;
    }

    /// 눈금자를 보이면 화면 자리에서 눈금자 둘(위, 왼쪽)을 떼어 낸다.
    pub fn carve(&self, area: Rect) -> (Option<(Rect, Rect)>, Rect) {
        if !self.show_rulers {
            return (None, area);
        }
        let top = Rect::from_min_max(
            pos2(area.min.x + RULER, area.min.y),
            pos2(area.max.x, area.min.y + RULER),
        );
        let left = Rect::from_min_max(
            pos2(area.min.x, area.min.y + RULER),
            pos2(area.min.x + RULER, area.max.y),
        );
        (
            Some((top, left)),
            Rect::from_min_max(area.min + vec2(RULER, RULER), area.max),
        )
    }

    /// 눈금자를 그리고, 눈금자에서 화면으로 끌면 새 안내선을 만든다. `pic`은 화면이 그려진 사각형, `frame`은
    /// 그 픽셀 크기.
    pub fn rulers(
        &mut self,
        ui: &Ui,
        (top, left): (Rect, Rect),
        area: Rect,
        pic: Rect,
        frame: (u32, u32),
        id: egui::Id,
    ) {
        let p = ui.painter().clone();
        let corner = Rect::from_min_max(left.min - vec2(0.0, RULER), top.min + vec2(0.0, RULER));
        for r in [top, left, corner] {
            p.rect_filled(r, 0.0, RULER_BG);
        }
        let (kx, ky) = scale(pic, frame);
        for (r, vertical, k, o) in [(top, false, kx, pic.min.x), (left, true, ky, pic.min.y)] {
            let cp = p.with_clip_rect(r);
            let step = nice_step(k);
            let (lo, hi) = if vertical {
                (r.min.y, r.max.y)
            } else {
                (r.min.x, r.max.x)
            };
            let first = ((lo - o) / k / step * 5.0).floor() as i64;
            let last = ((hi - o) / k / step * 5.0).ceil() as i64;
            for i in first..=last {
                let v = i as f32 * step / 5.0;
                let s = o + v * k;
                let major = i % 5 == 0;
                let len = if major { RULER * 0.6 } else { RULER * 0.25 };
                let tick = Stroke::new(1.0, theme::ruler_tick());
                if vertical {
                    cp.line_segment([pos2(r.max.x - len, s), pos2(r.max.x, s)], tick);
                } else {
                    cp.line_segment([pos2(s, r.max.y - len), pos2(s, r.max.y)], tick);
                }
                if major {
                    let at = if vertical {
                        pos2(r.min.x + 1.0, s + 2.0)
                    } else {
                        pos2(s + 2.0, r.min.y + 1.0)
                    };
                    cp.text(
                        at,
                        Align2::LEFT_TOP,
                        format!("{}", v as i64),
                        theme::ui(8.0),
                        theme::ruler_text(),
                    );
                }
            }
        }
        for (r, name, vertical) in [(top, t!("위 눈금자"), false), (left, t!("왼쪽 눈금자"), true)] {
            let resp = ui.interact(r, id.with(name), Sense::drag());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
            if resp.hovered() {
                ui.ctx().set_cursor_icon(if vertical {
                    CursorIcon::ResizeHorizontal
                } else {
                    CursorIcon::ResizeVertical
                });
            }
            if resp.drag_started_by(PointerButton::Primary) {
                self.drag = Some(Drag::New { vertical });
            }
            if !matches!(self.drag, Some(Drag::New { vertical: v }) if v == vertical) {
                continue;
            }
            let (dragging, released) = (resp.dragged_by(PointerButton::Primary), resp.drag_stopped());
            if escaped(ui) || !dragging {
                self.drag = None;
            }
            if escaped(ui) || !(dragging || released) {
                continue;
            }
            let Some(pos) = resp.interact_pointer_pos().or(ui.ctx().pointer_latest_pos()) else {
                continue;
            };
            if area.contains(pos) {
                let seg = if vertical {
                    [pos2(pos.x, area.min.y), pos2(pos.x, area.max.y)]
                } else {
                    [pos2(area.min.x, pos.y), pos2(area.max.x, pos.y)]
                };
                p.with_clip_rect(area).line_segment(seg, Stroke::new(1.0, GUIDE_COLOR));
                if released {
                    let position = if vertical {
                        (pos.x - pic.min.x) / kx
                    } else {
                        (pos.y - pic.min.y) / ky
                    };
                    self.add(Guide {
                        vertical,
                        position: position.round() as i32,
                    });
                }
            }
        }
    }

    /// 안내선을 그리고, 잠그지 않았으면 끌어 옮기거나 화면 밖으로 끌어 지운다.
    pub fn guides(&mut self, ui: &Ui, area: Rect, pic: Rect, frame: (u32, u32), id: egui::Id) {
        if !self.show_guides || self.list.is_empty() {
            return;
        }
        let (kx, ky) = scale(pic, frame);
        let p = ui.painter().with_clip_rect(area);
        let mut remove = None;
        for i in 0..self.list.len() {
            let g = self.list[i];
            let c = if g.vertical {
                pic.min.x + g.position as f32 * kx
            } else {
                pic.min.y + g.position as f32 * ky
            };
            let (seg, hit) = if g.vertical {
                (
                    [pos2(c, area.min.y), pos2(c, area.max.y)],
                    Rect::from_min_max(pos2(c - 3.0, area.min.y), pos2(c + 3.0, area.max.y)),
                )
            } else {
                (
                    [pos2(area.min.x, c), pos2(area.max.x, c)],
                    Rect::from_min_max(pos2(area.min.x, c - 3.0), pos2(area.max.x, c + 3.0)),
                )
            };
            p.line_segment(seg, Stroke::new(1.0, GUIDE_COLOR));
            if self.lock {
                continue;
            }
            let name = if g.vertical {
                t!("세로 안내선")
            } else {
                t!("가로 안내선")
            };
            let resp = ui.interact(hit.intersect(area), id.with(("guide", i)), Sense::drag());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
            if resp.hovered() || resp.dragged() {
                ui.ctx().set_cursor_icon(if g.vertical {
                    CursorIcon::ResizeHorizontal
                } else {
                    CursorIcon::ResizeVertical
                });
            }
            if resp.drag_started_by(PointerButton::Primary) {
                self.drag = Some(Drag::Move {
                    index: i,
                    before: g.position,
                });
            }
            let Some(Drag::Move { index, before }) = self
                .drag
                .filter(|d| matches!(d, Drag::Move { index, .. } if *index == i))
            else {
                continue;
            };
            let (dragging, released) = (resp.dragged_by(PointerButton::Primary), resp.drag_stopped());
            if escaped(ui) {
                self.list[index].position = before;
                self.drag = None;
                continue;
            }
            if !dragging {
                self.drag = None;
            }
            if (dragging || released)
                && let Some(pos) = resp.interact_pointer_pos()
            {
                if !area.contains(pos) {
                    // 화면 밖에 놓으면 지운다.
                    if released {
                        remove = Some(i);
                    }
                } else {
                    let position = if g.vertical {
                        (pos.x - pic.min.x) / kx
                    } else {
                        (pos.y - pic.min.y) / ky
                    };
                    self.list[i].position = position.round() as i32;
                }
            }
        }
        if let Some(i) = remove {
            self.list.remove(i);
        }
    }
}

/// 화면 픽셀 하나의 크기(점).
fn scale(pic: Rect, frame: (u32, u32)) -> (f32, f32) {
    (
        pic.width() / frame.0.max(1) as f32,
        pic.height() / frame.1.max(1) as f32,
    )
}

/// 눈금 간격(화면 픽셀): 큰 눈금 사이가 50점 이상이 되는 가장 작은 값.
fn nice_step(px_per_unit: f32) -> f32 {
    [1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0]
        .into_iter()
        .find(|s| s * px_per_unit >= 50.0)
        .unwrap_or(5000.0)
}

fn escaped(ui: &Ui) -> bool {
    ui.input(|i| i.key_pressed(egui::Key::Escape))
}
