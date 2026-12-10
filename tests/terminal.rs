// SPDX-FileCopyrightText: 2026 Marcel Petrick
// SPDX-License-Identifier: GPL-3.0-or-later

use std::fs;

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use tokenrustage::snapshot::{Group, Period, Theme, View};
use tokenrustage::terminal::{
    Action, Controller, load_preferences, reset_preferences, save_preferences,
};

#[test]
fn terminal_navigation_and_factory_reset() {
    let theme = View {
        theme: Theme::Amber,
        ..View::default()
    };
    let mut controller = Controller::new(theme.clone(), theme);
    let account = vec!["codex".into()];
    let mut handle = |key| controller.handle(KeyEvent::new(key, KeyModifiers::NONE), &account, 7);
    for code in [
        KeyCode::Left,
        KeyCode::PageUp,
        KeyCode::Home,
        KeyCode::Right,
        KeyCode::PageDown,
        KeyCode::End,
    ] {
        assert_eq!(handle(code), Action::None);
    }
    assert_eq!(handle(KeyCode::Char('u')), Action::None);
    assert_eq!(handle(KeyCode::F(1)), Action::None);
    assert_eq!(handle(KeyCode::Char(' ')), Action::None);
    assert_eq!(handle(KeyCode::Char('a')), Action::Persist);
    assert_eq!(handle(KeyCode::Char('a')), Action::Persist);
    assert_eq!(handle(KeyCode::Char('1')), Action::Persist);
    assert_eq!(handle(KeyCode::Char('R')), Action::Reset);
    assert_eq!(controller.view.cursor, 0);
    assert_eq!(controller.view.period, Period::Day);
    assert!(!controller.paused);
    assert_eq!(
        controller.handle(
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE),
            &account,
            7
        ),
        Action::None
    );
    assert_eq!(
        controller.handle(
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
            &account,
            7
        ),
        Action::Quit
    );
    let release = KeyEvent::new_with_kind(
        KeyCode::Char('x'),
        KeyModifiers::NONE,
        KeyEventKind::Release,
    );
    assert_eq!(controller.handle(release, &account, 7), Action::None);
}

#[test]
fn preferences_read_legacy_fields_independently_and_save_privately() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("view/view.json");
    assert_eq!(load_preferences(&file).period, Period::Day);
    fs::create_dir(file.parent().unwrap()).unwrap();
    fs::write(&file,r#"{"period":"month","group":"future-group","theme":"amber","interval":-9,"palette":9999999999,"account":""}"#).unwrap();
    let view = load_preferences(&file);
    assert_eq!(view.period, Period::Month);
    assert_eq!(view.group, Group::Account);
    assert_eq!(view.theme, Theme::Amber);
    assert_eq!(view.interval, 2.0);
    assert_eq!(view.palette, 0);
    assert_eq!(view.account, None);
    save_preferences(&file, &View { cursor: 50, ..view }).unwrap();
    assert_eq!(load_preferences(&file).cursor, 0);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    reset_preferences(&file).unwrap();
    reset_preferences(&file).unwrap();
    assert!(!file.exists());
}
