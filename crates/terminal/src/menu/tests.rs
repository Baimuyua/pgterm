use super::*;

fn menu(wider: bool, count: usize) -> CompletionMenu {
    let mut menu = CompletionMenu::new(
        Modes::default(),
        &Settings {
            wider_completion_menu: wider,
            ..Settings::default()
        },
    );
    let values = (0..count)
        .map(|index| Suggestion {
            value: format!("表{index:02}"),
            description: Some("table".to_owned()),
            ..Suggestion::default()
        })
        .collect::<Vec<_>>();
    menu.replace_values(values.into());
    menu
}

#[test]
fn wide_menu_uses_column_major_order_and_selected_metadata() {
    let mut menu = menu(true, 9);
    menu.cursor = (3, 0);
    menu.resize(26, 12);
    assert_eq!(menu.menu_required_lines(26), 4);
    let text = menu.menu_string(12, false);
    let rows = text.lines().collect::<Vec<_>>();
    assert_eq!(rows.len(), 3);
    assert!(rows[0].contains("表00  表03  表06"));
    assert!(rows[2].contains("表02  表05  表08"));
    assert!(rows.iter().all(|row| row.width() <= 26));
    assert!(!menu.has_selection());
    menu.menu_event(MenuEvent::NextElement);
    assert_eq!(menu.selected, Some(0));
    menu.menu_event(MenuEvent::MoveLeft);
    assert_eq!(menu.selected, Some(0));
    menu.menu_event(MenuEvent::MoveRight);
    assert_eq!(menu.selected, Some(3));
    menu.menu_event(MenuEvent::MoveLeft);
    assert_eq!(menu.selected, Some(0));
    let text = menu.menu_string(12, false);
    assert_eq!(text.lines().last().unwrap().trim(), "table");
    assert!(menu.menu_string(12, true).contains("\x1b["));
}

#[test]
fn wide_menu_scrolls_to_selection_and_fits_short_terminals() {
    let mut menu = menu(true, 40);
    menu.resize(14, 4);
    assert!(menu.menu_string(4, false).contains('>'));
    menu.menu_event(MenuEvent::PreviousElement);
    let text = menu.menu_string(4, false);
    assert!(text.contains("表39"));
    assert!(text.contains('<'));
    assert!(!text.contains('>'));
    for width in [0, 1, 4, 5, 14, 100] {
        for height in [0, 1, 2, 4] {
            menu.resize(width, height);
            let text = menu.menu_string(height, false);
            assert!(text.lines().count() <= height as usize);
            assert!(text.lines().all(|line| line.width() <= width));
        }
    }
}

#[test]
fn normal_menu_keeps_one_entry_per_line_and_its_description() {
    let mut menu = menu(false, 5);
    menu.resize(64, 10);
    assert_eq!(menu.menu_required_lines(64), 5);
    let text = menu.menu_string(10, false);
    let lines = text.lines().collect::<Vec<_>>();
    assert_eq!(lines.len(), 5);
    assert!(lines[0].contains("表00") && !lines[0].contains("表01"));
    assert!(lines.iter().all(|line| line.contains("table")));
}

#[test]
fn a_large_menu_reserve_allows_more_rows_but_obeys_the_terminal_height() {
    let mut configured = CompletionMenu::new(
        Modes::default(),
        &Settings {
            min_num_menu_lines: 24,
            ..Settings::default()
        },
    );
    configured.replace_values(menu(false, 30).values);
    configured.resize(80, 28);
    assert_eq!(configured.menu_required_lines(80), 24);
    configured.resize(80, 9);
    assert_eq!(configured.menu_required_lines(80), 9);
}
