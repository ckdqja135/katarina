//! 단축키 설정(편집 ▸ 키보드 단축키…, 프리미어·FilmCraft와 같다): 명령마다의 단축키. 기본값([`Command::shortcut`]과
//! [`Command::extra_keys`])과 다르게 바꾼 명령만 담는다. 설정 파일에는 명령 이름(`Debug`, 예: `NewBin`,
//! `Tool(Pen)`)과 단축키 글자(`Cmd+Shift+S`, `Cmd`는 macOS의 ⌘·그 밖의 Ctrl)로 남긴다. 모르는 이름이나 키는
//! 버린다(그 명령은 기본값이다).

use std::collections::{BTreeMap, HashMap};

use eframe::egui::{Event, Key, KeyboardShortcut, Modifiers};

use crate::menu::{self, Command};

/// 단축키 하나: 수식 키와 키.
pub type Chord = (Modifiers, Key);

/// 명령마다의 단축키.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Keymap {
    /// 기본값과 다른 명령의 단축키(비면 단축키가 없다).
    changed: HashMap<Command, Vec<Chord>>,
}

/// 수식 키를 한 가지 모양으로: ⌘(macOS)와 Ctrl(그 밖)은 `command`, macOS의 ⌃만 `ctrl`이다.
pub fn normalize(m: Modifiers) -> Modifiers {
    let command = m.command || m.mac_cmd;
    Modifiers {
        alt: m.alt,
        ctrl: m.ctrl && (cfg!(target_os = "macos") || !command),
        shift: m.shift,
        mac_cmd: false,
        command,
    }
}

/// 키 대신 들어온 잘라내기·복사·붙여넣기 사건을 누른 키로 되돌린다. egui는 Ctrl+X·C·V를(macOS에서는 메뉴가
/// 받지 않은 ⌘X·C·V를), Windows에서는 Shift+Delete·Ctrl+Insert·Shift+Insert도 이렇게 바꾼다.
pub fn clipboard_chord(event: &Event, held: Modifiers) -> Option<Chord> {
    // Shift만 누르고 있으면 Windows의 Shift+Delete·Shift+Insert다.
    let shift_only = held.shift && !(held.command || held.ctrl || held.mac_cmd);
    Some(match event {
        Event::Cut if shift_only => (Modifiers::SHIFT, Key::Delete),
        Event::Cut => (Modifiers::COMMAND, Key::X),
        Event::Copy => (Modifiers::COMMAND, Key::C),
        Event::Paste(_) if shift_only => (Modifiers::SHIFT, Key::Insert),
        Event::Paste(_) => (Modifiers::COMMAND, Key::V),
        _ => return None,
    })
}

fn same(a: Chord, b: Chord) -> bool {
    a.1 == b.1 && normalize(a.0) == normalize(b.0)
}

/// 설정 파일에 남기는 글자(`Cmd+Shift+S`).
fn chord_name((m, key): Chord) -> String {
    let m = normalize(m);
    let mut text = String::new();
    for (on, name) in [(m.command, "Cmd"), (m.ctrl, "Ctrl"), (m.alt, "Alt"), (m.shift, "Shift")] {
        if on {
            text.push_str(name);
            text.push('+');
        }
    }
    text.push_str(key.name());
    text
}

fn parse_chord(text: &str) -> Option<Chord> {
    let mut parts: Vec<&str> = text.split('+').collect();
    let key = Key::from_name(parts.pop()?)?;
    let mut m = Modifiers::NONE;
    for part in parts {
        match part {
            "Cmd" => m.command = true,
            "Ctrl" => m.ctrl = true,
            "Alt" => m.alt = true,
            "Shift" => m.shift = true,
            _ => return None,
        }
    }
    Some((m, key))
}

impl Keymap {
    /// 명령의 기본 단축키.
    pub fn defaults(command: Command) -> Vec<Chord> {
        command
            .shortcut()
            .map(|s| (s.modifiers, s.logical_key))
            .into_iter()
            .chain(command.extra_keys().iter().copied())
            .collect()
    }

    /// 명령의 단축키(앞의 것이 메뉴에 보인다).
    pub fn keys(&self, command: Command) -> Vec<Chord> {
        self.changed
            .get(&command)
            .cloned()
            .unwrap_or_else(|| Self::defaults(command))
    }

    /// 메뉴에 보이는 단축키.
    pub fn first(&self, command: Command) -> Option<KeyboardShortcut> {
        self.keys(command).first().map(|&(m, k)| KeyboardShortcut::new(m, k))
    }

    /// 명령의 단축키를 `keys`로(같은 것은 한 번만). 기본값과 같으면 바꾼 것에서 뺀다.
    fn set(&mut self, command: Command, keys: Vec<Chord>) {
        let mut unique: Vec<Chord> = Vec::new();
        for k in keys {
            if !unique.iter().any(|u| same(*u, k)) {
                unique.push(k);
            }
        }
        if unique == Self::defaults(command) {
            self.changed.remove(&command);
        } else {
            self.changed.insert(command, unique);
        }
    }

    /// 단축키로 실행할 명령, 그 명령의 몇 번째 단축키인지, 단축키. Shift+←처럼 수식 키가 더 많은 단축키를
    /// 먼저 둔다(그래야 ←가 가로채지 않는다).
    pub fn bindings(&self) -> Vec<(Command, usize, Chord)> {
        let mut all: Vec<(Command, usize, Chord)> = menu::shortcut_commands()
            .into_iter()
            .flat_map(|c| self.keys(c).into_iter().enumerate().map(move |(i, k)| (c, i, k)))
            .collect();
        all.sort_by_key(|(_, _, (m, _))| {
            std::cmp::Reverse(
                u8::from(m.alt) + u8::from(m.ctrl) + u8::from(m.shift) + u8::from(m.mac_cmd) + u8::from(m.command),
            )
        });
        all
    }

    /// 단축키를 쓰는 명령.
    pub fn owner(&self, chord: Chord) -> Option<Command> {
        menu::shortcut_commands()
            .into_iter()
            .find(|c| self.keys(*c).iter().any(|k| same(*k, chord)))
    }

    /// 명령의 `slot`번째 단축키를 `chord`로 바꾼다(`None`이거나 없는 자리면 끝에 더한다). 다른 명령이 쓰던
    /// 단축키면 그 명령에서 빼고 그 명령을 돌려준다.
    pub fn assign(&mut self, command: Command, slot: Option<usize>, chord: Chord) -> Option<Command> {
        let chord = (normalize(chord.0), chord.1);
        let other = self.owner(chord).filter(|c| *c != command);
        if let Some(other) = other {
            let keys = self.keys(other).into_iter().filter(|k| !same(*k, chord)).collect();
            self.set(other, keys);
        }
        let mut keys = self.keys(command);
        match slot {
            Some(i) if i < keys.len() => keys[i] = chord,
            _ => keys.push(chord),
        }
        self.set(command, keys);
        other
    }

    /// 명령의 `slot`번째 단축키를 뺀다.
    pub fn remove(&mut self, command: Command, slot: usize) {
        let mut keys = self.keys(command);
        if slot < keys.len() {
            keys.remove(slot);
            self.set(command, keys);
        }
    }

    /// 설정 파일에 남길 것: 바꾼 명령의 이름과 단축키 글자.
    pub fn to_prefs(&self) -> BTreeMap<String, Vec<String>> {
        self.changed
            .iter()
            .map(|(c, keys)| (format!("{c:?}"), keys.iter().map(|k| chord_name(*k)).collect()))
            .collect()
    }

    /// 설정 파일에서 읽는다. 모르는 명령은 버리고, 읽지 못한 단축키는 뺀다(하나도 읽지 못하면 그 명령은
    /// 기본값이다. 빈 목록은 단축키를 모두 뺀 것이다).
    pub fn from_prefs(saved: &BTreeMap<String, Vec<String>>) -> Keymap {
        let mut map = Keymap::default();
        for command in menu::shortcut_commands() {
            if let Some(names) = saved.get(&format!("{command:?}")) {
                let keys: Vec<Chord> = names.iter().filter_map(|k| parse_chord(k)).collect();
                if keys.is_empty() && !names.is_empty() {
                    continue;
                }
                map.set(command, keys);
            }
        }
        map
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assigning_moves_a_key_from_its_owner_and_saved_names_read_back() {
        let mut map = Keymap::default();
        let cmd_shift_b = (Modifiers::COMMAND | Modifiers::SHIFT, Key::B);
        // 쓰지 않는 키: 빈(⌘B)의 단축키를 바꾼다.
        assert_eq!(map.assign(Command::NewBin, Some(0), cmd_shift_b), None);
        assert_eq!(map.keys(Command::NewBin), [cmd_shift_b]);
        assert_eq!(map.owner((Modifiers::COMMAND, Key::B)), None);
        // 다른 명령이 쓰던 키(⌘S)를 더하면 저장에서 빠진다.
        let save = (Modifiers::COMMAND, Key::S);
        assert_eq!(map.assign(Command::NewBin, None, save), Some(Command::Save));
        assert!(map.keys(Command::Save).is_empty());
        assert_eq!(map.keys(Command::NewBin), [cmd_shift_b, save]);
        // macOS의 ⌘ 입력(mac_cmd)도 같은 단축키다.
        let pressed = Modifiers {
            mac_cmd: cfg!(target_os = "macos"),
            ctrl: !cfg!(target_os = "macos"),
            ..Modifiers::COMMAND
        };
        assert_eq!(map.owner((pressed, Key::S)), Some(Command::NewBin));

        let saved = map.to_prefs();
        assert_eq!(saved["NewBin"], ["Cmd+Shift+B", "Cmd+S"]);
        assert_eq!(saved["Save"], Vec::<String>::new());
        assert_eq!(Keymap::from_prefs(&saved), map);
        // 모르는 이름과 키는 버린다.
        let odd = BTreeMap::from([
            ("NoSuchCommand".to_string(), vec!["Cmd+A".to_string()]),
            ("Save".to_string(), vec!["Hyper+S".to_string(), "Cmd+Comma".to_string()]),
        ]);
        let read = Keymap::from_prefs(&odd);
        assert_eq!(read.keys(Command::Save), [(Modifiers::COMMAND, Key::Comma)]);
        // 하나도 읽지 못하면 기본값이고, 빈 목록은 단축키를 모두 뺀 것이다.
        let unreadable = BTreeMap::from([("NewBin".to_string(), vec!["Hyper+B".to_string()])]);
        assert_eq!(Keymap::from_prefs(&unreadable), Keymap::default());
        let none = BTreeMap::from([("NewBin".to_string(), Vec::new())]);
        assert!(Keymap::from_prefs(&none).keys(Command::NewBin).is_empty());
        // 빼고 다시 기본값으로 돌아가면 바꾼 것에서 빠진다.
        map.remove(Command::NewBin, 1);
        map.remove(Command::NewBin, 0);
        map.assign(Command::NewBin, None, (Modifiers::COMMAND, Key::B));
        map.assign(Command::Save, None, save);
        assert_eq!(map, Keymap::default());
    }

    #[test]
    fn clipboard_events_find_the_command_of_the_pressed_key() {
        let map = Keymap::default();
        let ctrl = Modifiers {
            ctrl: true,
            command: true,
            ..Modifiers::NONE
        };
        let owner = |event: Event, held| map.owner(clipboard_chord(&event, held).unwrap());
        assert_eq!(owner(Event::Cut, ctrl), Some(Command::Cut));
        assert_eq!(owner(Event::Copy, ctrl), Some(Command::Copy));
        assert_eq!(owner(Event::Paste("x".into()), ctrl), Some(Command::Paste));
        // 수식 키를 알 수 없으면 Ctrl+V로 본다.
        assert_eq!(owner(Event::Paste("x".into()), Modifiers::NONE), Some(Command::Paste));
        // Windows의 Shift+Delete는 잘라내기 사건으로 오지만 리플 삭제다.
        assert_eq!(owner(Event::Cut, Modifiers::SHIFT), Some(Command::RippleDelete));
        assert_eq!(clipboard_chord(&Event::Text("x".into()), ctrl), None);
    }
}
