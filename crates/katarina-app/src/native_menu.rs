//! macOS 메뉴 막대. 프리미어·FilmCraft처럼 메뉴는 화면 맨 위의 시스템 메뉴 막대에 둔다.
//!
//! 항목을 고르면 그 명령이 채널로 앱에 전달된다. 종료는 운영체제의 기본 항목 대신 앱의
//! 명령으로 처리해, 창을 닫는 정상 경로(진행 중인 작업 취소, 띄운 프로세스 정리)를 거친다.
//! 항목의 단축키는 키보드 단축키 설정을 따르고, 그 창이 열려 있는 동안은 뗀다(⌘ 조합을 창이 받게).

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, channel};

use eframe::egui;
use muda::accelerator::Accelerator;
use muda::{CheckMenuItem, IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};

use crate::menu::{Command, Item, MENUS, SETTINGS};

pub struct NativeMenu {
    events: Receiver<Command>,
    items: Vec<(Command, Native)>,
    enabled: HashMap<Command, bool>,
    checked: HashMap<Command, bool>,
    /// 항목에 붙인 단축키.
    keys: HashMap<Command, Option<egui::KeyboardShortcut>>,
    recent: RecentItems,
}

/// "최근 항목 열기" 하위 메뉴의 항목들. 목록이 바뀌면 그만큼만 보이게 다시 넣는다.
struct RecentItems {
    menu: Option<Submenu>,
    /// 하위 메뉴 안에서 목록이 시작하는 자리.
    position: usize,
    items: Vec<MenuItem>,
    /// 지금 보이는 이름들.
    shown: Vec<String>,
}

/// 메뉴 항목: 보통 항목이나 ✓ 항목.
#[derive(Clone)]
enum Native {
    Plain(MenuItem),
    Check(CheckMenuItem),
}

impl Native {
    fn as_item(&self) -> &dyn IsMenuItem {
        match self {
            Native::Plain(item) => item,
            Native::Check(item) => item,
        }
    }

    fn set_enabled(&self, on: bool) {
        match self {
            Native::Plain(item) => item.set_enabled(on),
            Native::Check(item) => item.set_enabled(on),
        }
    }

    fn set_accelerator(&self, accelerator: Option<Accelerator>) {
        let result = match self {
            Native::Plain(item) => item.set_accelerator(accelerator),
            Native::Check(item) => item.set_accelerator(accelerator),
        };
        if let Err(error) = result {
            log::warn!("could not set a menu key equivalent: {error}");
        }
    }
}

impl NativeMenu {
    /// 메뉴 막대를 설치한다. 앱이 만들어질 때(이벤트 루프가 돈 뒤) 한 번 부른다.
    pub fn install(ctx: egui::Context) -> Self {
        let bar = Menu::new();
        let mut items: Vec<(Command, Native)> = Vec::new();
        let mut ids: HashMap<String, Command> = HashMap::new();
        // 최근 항목은 미리 만들어 두고 목록에 따라 넣었다 뺀다.
        let recent_items: Vec<MenuItem> = (0..crate::prefs::RECENT_LIMIT)
            .map(|n| {
                let command = Command::OpenRecent(n);
                let id = format!("{command:?}");
                ids.insert(id.clone(), command);
                MenuItem::with_id(id, "", true, None)
            })
            .collect();
        let mut recent_menu: Option<(Submenu, usize)> = None;
        let mut item = |command: Command, check: bool| {
            let id = format!("{command:?}");
            let native = if check {
                Native::Check(CheckMenuItem::with_id(id.clone(), command.label(), true, false, None))
            } else {
                Native::Plain(MenuItem::with_id(id.clone(), command.label(), true, None))
            };
            ids.insert(id, command);
            items.push((command, native.clone()));
            native
        };

        let app = Submenu::new("Katarina", true);
        // Katarina ▸ 설정 ▸ <쪽>(FilmCraft와 같이 앱 메뉴에 두고 말줄임표를 뗀다).
        let settings = Submenu::new("설정", true);
        for entry in SETTINGS {
            if let Item::Command(command) = entry
                && let Native::Plain(page) = item(*command, false)
            {
                page.set_text(command.label().trim_end_matches('…'));
                let _ = settings.append(&page);
            }
        }
        let quit = item(Command::Quit, false);
        let _ = app.append_items(&[
            &settings,
            &PredefinedMenuItem::separator(),
            &PredefinedMenuItem::hide(Some("Katarina 가리기")),
            &PredefinedMenuItem::hide_others(Some("기타 가리기")),
            &PredefinedMenuItem::separator(),
            quit.as_item(),
        ]);
        let _ = bar.append(&app);

        fn fill(
            parent: &Submenu,
            list: &[Item],
            item: &mut dyn FnMut(Command, bool) -> Native,
            recent: &mut Option<(Submenu, usize)>,
        ) {
            for entry in list {
                match entry {
                    Item::Recent => *recent = Some((parent.clone(), parent.items().len())),
                    Item::Command(command) => {
                        let _ = parent.append(item(*command, false).as_item());
                    }
                    Item::Check(command) => {
                        let _ = parent.append(item(*command, true).as_item());
                    }
                    Item::Submenu(title, sub) => {
                        let child = Submenu::new(*title, true);
                        fill(&child, sub, item, recent);
                        let _ = parent.append(&child);
                    }
                    Item::Separator => {
                        let _ = parent.append(&PredefinedMenuItem::separator());
                    }
                    // 설정은 Katarina 메뉴에 있다.
                    Item::Settings => {}
                }
            }
        }
        let mut help = None;
        for menu in MENUS {
            let sub = Submenu::new(menu.title, true);
            fill(&sub, menu.items, &mut item, &mut recent_menu);
            let _ = bar.append(&sub);
            help = Some(sub);
        }
        bar.init_for_nsapp();
        if let Some(help) = help {
            help.set_as_help_menu_for_nsapp();
        }
        // 메뉴 막대는 앱이 끝날 때까지 살아 있어야 한다.
        Box::leak(Box::new(bar));

        let (tx, events) = channel();
        std::thread::spawn(move || {
            while let Ok(event) = MenuEvent::receiver().recv() {
                if let Some(command) = ids.get(&event.id().0)
                    && tx.send(*command).is_err()
                {
                    break;
                }
                ctx.request_repaint();
            }
        });
        Self {
            events,
            items,
            enabled: HashMap::new(),
            checked: HashMap::new(),
            keys: HashMap::new(),
            recent: RecentItems {
                position: recent_menu.as_ref().map_or(0, |(_, p)| *p),
                menu: recent_menu.map(|(m, _)| m),
                items: recent_items,
                shown: Vec::new(),
            },
        }
    }

    /// 지난번 이후 고른 메뉴 항목들.
    pub fn take_commands(&self) -> Vec<Command> {
        self.events.try_iter().collect()
    }

    /// 항목을 쓸 수 있는지, ✓, 단축키를 반영한다. 바뀐 항목만 건드린다.
    pub fn update(&mut self, state: &crate::menu::MenuState<'_>) {
        for (command, native) in &self.items {
            let now = (state.enabled)(*command);
            if self.enabled.insert(*command, now) != Some(now) {
                native.set_enabled(now);
            }
            let key = (state.shortcut)(*command);
            if self.keys.insert(*command, key) != Some(key) {
                native.set_accelerator(accelerator(*command, key));
            }
            if let Native::Check(check) = native {
                let on = (state.checked)(*command);
                if self.checked.insert(*command, on) != Some(on) {
                    check.set_checked(on);
                }
            }
        }
        let recent = &mut self.recent;
        if let Some(menu) = &recent.menu
            && recent.shown != state.recent
        {
            for item in recent.items.iter().take(recent.shown.len()) {
                let _ = menu.remove(item);
            }
            for (n, (item, name)) in recent.items.iter().zip(state.recent).enumerate() {
                item.set_text(name);
                let _ = menu.insert(item, recent.position + n);
            }
            recent.shown = state.recent.to_vec();
        }
    }
}

/// 시스템 메뉴 막대가 `command`의 단축키 `shortcut`을 받는지: ⌘·⌥ 조합이고 메뉴 단축키로 둘 수 있는 키다(둘 수
/// 없는 키, 예: `!`·`{`는 창이 받는다).
pub fn takes(command: Command, shortcut: egui::KeyboardShortcut) -> bool {
    accelerator(command, Some(shortcut)).is_some()
}

/// 메뉴가 받는 단축키. ⌘·⌥ 조합만 시스템 메뉴의 단축키로 둔다.
fn accelerator(command: Command, shortcut: Option<egui::KeyboardShortcut>) -> Option<Accelerator> {
    let shortcut = shortcut.filter(|s| command.handled_by_native_menu(*s))?;
    let mut text = String::new();
    // ⌃(Control). ⌘와 함께 쓰는 단축키는 없다.
    if shortcut.modifiers.ctrl {
        text.push_str("Ctrl+");
    }
    if shortcut.modifiers.command {
        text.push_str("CmdOrCtrl+");
    }
    if shortcut.modifiers.alt {
        text.push_str("Alt+");
    }
    if shortcut.modifiers.shift {
        text.push_str("Shift+");
    }
    text.push_str(match shortcut.logical_key {
        egui::Key::Num0 => "0",
        egui::Key::Num1 => "1",
        egui::Key::OpenBracket => "[",
        egui::Key::CloseBracket => "]",
        egui::Key::Equals => "=",
        egui::Key::Minus => "-",
        egui::Key::Backtick => "`",
        egui::Key::Comma => ",",
        egui::Key::Period => ".",
        egui::Key::Semicolon => ";",
        egui::Key::Slash => "/",
        egui::Key::Backslash => "\\",
        egui::Key::Quote => "'",
        key => key.name(),
    });
    text.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::menu::menu_commands;

    #[test]
    fn menu_shortcuts_become_key_equivalents_and_plain_keys_stay_in_the_app() {
        let mut commands = menu_commands();
        commands.push(Command::Quit);
        let native: Vec<Command> = commands
            .into_iter()
            .filter(|c| c.shortcut().is_some_and(|s| c.handled_by_native_menu(s)))
            .collect();
        assert!(native.contains(&Command::Import) && native.contains(&Command::ResetWorkspace));
        for command in native {
            assert!(
                accelerator(command, command.shortcut()).is_some(),
                "{command:?} has no key equivalent"
            );
        }
        // 바꾼 단축키: 메뉴에 둘 수 있는 기호(⌘=)는 메뉴가, 둘 수 없는 것(⌘!)은 앱이 받는다.
        let cmd = |key| egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, key);
        assert!(takes(Command::ZoomIn, cmd(egui::Key::Equals)));
        assert!(takes(Command::ZoomIn, cmd(egui::Key::Backtick)));
        assert!(!takes(Command::ZoomIn, cmd(egui::Key::Exclamationmark)));
        // 수식 키가 없거나 Shift만 있는 단축키는 앱이 받는다(입력란에 글자를 칠 수 있게).
        for command in [
            Command::ZoomIn,
            Command::Clear,
            Command::RippleDelete,
            Command::ShowPanel(crate::dock::Panel::Project),
        ] {
            assert!(accelerator(command, command.shortcut()).is_none(), "{command:?}");
        }
    }
}
