//! GPUI tests: the path bar: typed paths, suggestions, its menu and commands.

use super::*;
use crate::settings::SettingsStore;

/// Whether a path is being typed: the address bar holds a text field in place of the folder's
/// levels, as a screen reader finds it.
pub(super) fn editing_path(cx: &mut VisualTestContext) -> bool {
    screen::connect(cx);
    let screen = screen::Screen::read(cx);
    let address = t!("a11y.address");
    screen
        .with_role("Toolbar")
        .filter(|bar| bar.label() == address)
        .any(|bar| bar.descendants().iter().any(|n| n.role() == "TextInput"))
}

/// The folder levels the address bar shows, left to right, as a screen reader reads them (the
/// links in it; the levels folded into "…" aren't among them).
pub(super) fn crumbs(cx: &mut VisualTestContext) -> Vec<String> {
    screen::connect(cx);
    let screen = screen::Screen::read(cx);
    let address = t!("a11y.address");
    screen
        .in_order()
        .into_iter()
        .filter(|bar| bar.role() == "Toolbar" && bar.label() == address)
        .flat_map(|bar| bar.descendants())
        .filter(|n| n.role() == "Link")
        .map(|n| n.label().to_owned())
        .collect()
}

#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn path_bar_expands_environment_variables(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_many(r"C:\home", 1);
    fs.insert_many(r"C:\home\Desktop", 4);
    let (view, cx) = setup(cx, fs, Arc::default(), r"C:\");
    cx.dispatch_action(FocusPathBar);
    cx.simulate_input(r"%HOME%\Desktop");
    cx.simulate_keystrokes("enter");
    wait_until(
        cx,
        &view,
        "path with environment variable",
        loaded(r"C:\home\Desktop"),
    );
}

/// Arrows fill in a folder and select its untyped suffix while keeping the same list of matches.
/// Tab continues to its children, and Enter opens it.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn path_bar_suggests_folders(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_dir(
        r"C:\p",
        vec![
            dir("Docs"),
            dir("Downloads"),
            dir("music"),
            file("dossier.txt", 1),
        ],
    );
    fs.insert_many(r"C:\p\Docs", 1);
    let (view, cx) = setup(cx, fs, Arc::default(), r"C:\p");
    wait_until(cx, &view, "load", loaded(r"C:\p"));
    cx.simulate_keystrokes("ctrl-l");
    assert!(super::path_bar::editing_path(cx));
    assert_eq!(view.update(cx, |v, cx| v.path_text(cx)), "C:/p");
    cx.simulate_input(r"C:\p\do");
    wait_until(cx, &view, "suggestions", |v| {
        v.suggestion_names() == ["Docs", "dossier.txt", "Downloads"]
    });
    let input = view.update(cx, |v, _| v.path_input_for_test());
    let selected =
        |cx: &mut VisualTestContext| input.read_with(cx, |i, _| i.text()[i.selection()].to_owned());
    assert_eq!(selected(cx), "cs");
    cx.simulate_keystrokes("up");
    assert_eq!(view.update(cx, |v, cx| v.path_text(cx)), "C:/p/downloads");
    assert_eq!(selected(cx), "wnloads");
    cx.simulate_keystrokes("down");
    assert_eq!(view.update(cx, |v, cx| v.path_text(cx)), "C:/p/docs");
    assert_eq!(selected(cx), "cs");
    assert_eq!(
        view.update(cx, |v, _| v.suggestion_names()),
        ["Docs", "dossier.txt", "Downloads"]
    );
    assert!(view.update(cx, |v, _| loaded(r"C:\p")(v)));
    cx.simulate_keystrokes("tab");
    assert_eq!(view.update(cx, |v, cx| v.path_text(cx)), "C:/p/Docs/");
    cx.simulate_keystrokes("enter");
    wait_until(cx, &view, "go", loaded(r"C:\p\Docs"));
    assert!(!super::path_bar::editing_path(cx));
}

#[gpui::test]
fn path_bar_completes_a_drive_and_can_still_type_a_relative_name(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_many(r"C:\work", 0);
    fs.insert_many(r"D:\Software", 0);
    fs.insert_many(r"D:\Source", 0);
    let (view, cx) = setup(cx, fs, Arc::default(), r"C:\work");
    wait_until(cx, &view, "load", loaded(r"C:\work"));
    cx.simulate_keystrokes("ctrl-l");
    let input = view.update(cx, |v, _| v.path_input_for_test());
    let text = |cx: &mut VisualTestContext| input.read_with(cx, |i, _| i.text().to_owned());
    cx.simulate_input("d");
    assert_eq!(text(cx), "d:/");
    assert_eq!(input.read_with(cx, |i, _| i.selection()), 1..3);
    cx.simulate_input("o");
    assert_eq!(text(cx), "do");
    cx.simulate_keystrokes("backspace");
    assert_eq!(text(cx), "d");
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input("D");
    cx.simulate_input(":");
    assert_eq!(input.read_with(cx, |i, _| i.selection()), 2..3);
    wait_until(cx, &view, "drive folders", |v| {
        v.suggestion_names() == ["Software", "Source"]
    });
    assert_eq!(text(cx), "D:/");
    cx.simulate_keystrokes("right");
    cx.simulate_input("s");
    cx.simulate_keystrokes("down");
    assert_eq!(text(cx), "D:/source");
    assert_eq!(input.read_with(cx, |i, _| i.selection()), 4..9);
    cx.simulate_keystrokes("ctrl-z");
    assert_eq!(text(cx), "D:/s");
    cx.simulate_keystrokes("up enter");
    wait_until(cx, &view, "opened highlighted folder", loaded(r"D:\Source"));
    cx.simulate_keystrokes("ctrl-l");
    cx.simulate_input("D");
    cx.simulate_keystrokes("enter");
    wait_until(cx, &view, "opened drive root", loaded(r"D:\"));
}

#[gpui::test]
fn path_bar_previews_unicode_and_substring_matches(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler as _;

    let fs = FakeFs::new();
    fs.insert_dir(r"C:\work", vec![dir("资料库"), dir("甲资料")]);
    let (view, cx) = setup(cx, fs, Arc::default(), r"C:\work");
    wait_until(cx, &view, "load", loaded(r"C:\work"));
    cx.simulate_keystrokes("ctrl-l");
    let input = view.update(cx, |v, _| v.path_input_for_test());
    let selection =
        |cx: &mut VisualTestContext| input.read_with(cx, |i, _| i.text()[i.selection()].to_owned());
    // A phonetic letter belongs to the IME until it commits the folder prefix.
    cx.update(|window, cx| {
        input.update(cx, |i, cx| {
            i.replace_and_mark_text_in_range(None, "z", None, window, cx);
        });
    });
    assert_eq!(view.update(cx, |v, cx| v.path_text(cx)), "z");
    assert!(view.update(cx, |v, _| v.suggestion_names().is_empty()));
    cx.update(|window, cx| {
        input.update(cx, |i, cx| {
            i.replace_text_in_range(None, "资", window, cx);
        });
    });
    wait_until(cx, &view, "matching folders", |v| {
        v.suggestion_names() == ["资料库", "甲资料"]
    });
    assert_eq!(selection(cx), "料库");
    cx.simulate_keystrokes("down");
    assert_eq!(selection(cx), "甲资料");
    cx.simulate_input("产");
    assert_eq!(view.update(cx, |v, cx| v.path_text(cx)), "资产");
    cx.simulate_keystrokes("escape");
    assert!(view.update(cx, |v, _| loaded(r"C:\work")(v)));
}

#[gpui::test]
fn path_bar_previews_the_first_match_and_accepts_both_separators(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    for name in ["Soft", "Software", "Source"] {
        fs.insert_many(Path::new(r"D:\").join(name), 0);
    }
    fs.insert_dir(r"D:\Software", vec![file("README.md", 1)]);
    let shell = Arc::new(FakeShell::default());
    let (view, cx) = setup(cx, fs, Arc::clone(&shell), r"D:\");
    wait_until(cx, &view, "load", loaded(r"D:\"));
    let input = view.update(cx, |v, _| v.path_input_for_test());
    let text = |cx: &mut VisualTestContext| input.read_with(cx, |i, _| i.text().to_owned());
    let selected =
        |cx: &mut VisualTestContext| input.read_with(cx, |i, _| i.text()[i.selection()].to_owned());
    for slash in ["/", "\\"] {
        cx.simulate_keystrokes("ctrl-l");
        cx.simulate_input("D:/So");
        wait_until(cx, &view, "all three matches", |v| {
            v.suggestion_names() == ["Soft", "Software", "Source"]
        });
        assert_eq!(text(cx), "D:/Soft");
        assert_eq!(selected(cx), "ft");
        cx.simulate_input("f");
        assert_eq!(selected(cx), "t");
        cx.simulate_input("t");
        assert_eq!(selected(cx), "");
        assert_eq!(
            view.update(cx, |v, _| v.suggestion_names()),
            ["Soft", "Software"]
        );
        cx.simulate_keystrokes("down");
        assert_eq!(selected(cx), "ware");
        cx.simulate_input(slash);
        assert_eq!(text(cx), "D:/Software/");
        assert_eq!(selected(cx), "");
        wait_until(cx, &view, "child file", |v| {
            v.suggestion_names() == ["README.md"]
        });
        assert_eq!(text(cx), "D:/Software/");
        cx.simulate_input("R");
        assert_eq!(selected(cx), "EADME.md");
        cx.simulate_input(slash);
        assert_eq!(text(cx), "D:/Software/README.md/");
        assert_eq!(selected(cx), "");
        cx.simulate_keystrokes("enter");
        wait_until(cx, &view, "located the file", |v| {
            loaded(r"D:\Software")(v) && selected_name(v).as_deref() == Some("README.md")
        });
        assert!(shell.opened.lock().is_empty());
    }
}

#[gpui::test]
fn clicking_a_path_suggestion_fills_the_editor_and_keeps_typing_focus(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\work", vec![dir("Soft"), dir("Software")]);
    fs.insert_dir(r"C:\work\Software", vec![file("readme.txt", 1)]);
    let shell = Arc::new(FakeShell::default());
    let (view, cx) = setup(cx, fs, Arc::clone(&shell), r"C:\work");
    wait_until(cx, &view, "load", loaded(r"C:\work"));
    cx.simulate_keystrokes("ctrl-l");
    cx.simulate_input("Sof");
    wait_until(cx, &view, "two matching folders", |v| {
        v.suggestion_names() == ["Soft", "Software"]
    });
    let row = cx.debug_bounds("path-suggestion-1").unwrap();
    let bar = cx.debug_bounds("path-bar").unwrap();
    assert!(row.right() >= bar.right() - gpui::px(12.));
    cx.simulate_click(
        gpui::point(row.right() - gpui::px(3.), row.center().y),
        gpui::Modifiers::none(),
    );
    wait_until(cx, &view, "clicked folder's children", |v| {
        v.suggestion_names() == ["readme.txt"]
    });
    assert_eq!(
        view.update(cx, |v, cx| v.path_text(cx)),
        "C:/work/Software/"
    );
    assert!(view.update(cx, |v, _| loaded(r"C:\work")(v)));
    cx.simulate_input("rea");
    click_drawn(cx, "path-suggestion-0");
    let input = view.update(cx, |v, _| v.path_input_for_test());
    input.read_with(cx, |i, _| {
        assert_eq!(i.text(), "C:/work/Software/readme.txt");
        assert_eq!(i.selection(), i.text().len()..i.text().len());
    });
    assert!(editing_path(cx));
    assert!(shell.opened.lock().is_empty());
    cx.simulate_keystrokes("enter");
    wait_until(cx, &view, "Enter locates the clicked file", |v| {
        loaded(r"C:\work\Software")(v) && selected_name(v).as_deref() == Some("readme.txt")
    });
    assert!(shell.opened.lock().is_empty());
}

#[gpui::test]
fn path_bar_can_reach_matches_beyond_the_first_page(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    let files = (0..200)
        .map(|i| file(&format!("report{i}.txt"), 1))
        .collect();
    fs.insert_dir(r"C:\work", files);
    let (view, cx) = setup(cx, fs, Arc::default(), r"C:\work");
    wait_until(cx, &view, "load", loaded(r"C:\work"));
    cx.simulate_keystrokes("ctrl-l");
    cx.simulate_input("report");
    wait_until(cx, &view, "entire listing", |v| {
        v.suggestion_names().len() == 200
    });
    cx.simulate_keystrokes("up");
    assert_eq!(
        view.update(cx, |v, cx| v.path_text(cx)),
        "C:/work/report199.txt"
    );
    screen::connect(cx);
    let tree = screen::Screen::read(cx);
    assert!(
        tree.with_role("MenuItem")
            .any(|r| r.label() == "report199.txt")
    );
    assert!(
        tree.with_role("MenuItem").count() < 200,
        "only visible rows are drawn"
    );
}

/// Ctrl+Shift+C copies selected paths quoted, one per line, or the current folder if nothing is
/// selected (network locations start with `//`). The path bar menu has copy address (unquoted), copy
/// as path, edit address and clear history.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "UNC paths")]
fn copy_as_path_and_the_path_bar_menu(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_dir(r"\\nas\share", vec![file("a.txt", 1), file("b.txt", 1)]);
    let shell = Arc::new(FakeShell::default());
    let (view, cx) = setup(cx, fs, Arc::clone(&shell), r"\\nas\share");
    wait_until(cx, &view, "load", loaded(r"\\nas\share"));
    let copied = |shell: &FakeShell| shell.clipboard_text.lock().clone();

    // Nothing selected: the current folder.
    cx.simulate_keystrokes("ctrl-shift-c");
    wait_shell("copy", || copied(&shell).is_some());
    assert_eq!(copied(&shell).as_deref(), Some(r#""//nas/share""#));
    *shell.clipboard_text.lock() = None;
    click_drawn_with(cx, "sel-copy-path", gpui::Modifiers::none());
    wait_shell("copy folder from the pane bar", || copied(&shell).is_some());
    assert_eq!(copied(&shell).as_deref(), Some(r#""//nas/share""#));

    // Two selected: one per line.
    *shell.clipboard_text.lock() = None;
    cx.simulate_keystrokes("down shift-down ctrl-shift-c");
    wait_shell("copy selection", || copied(&shell).is_some());
    let from_keys = copied(&shell);
    *shell.clipboard_text.lock() = None;
    click_drawn_with(cx, "sel-copy-path", gpui::Modifiers::none());
    wait_shell("copy selection from the pane bar", || {
        copied(&shell).is_some()
    });
    assert_eq!(copied(&shell), from_keys);
    assert_eq!(
        copied(&shell).as_deref(),
        Some(concat!(
            r#""//nas/share/a.txt""#,
            "\r\n",
            r#""//nas/share/b.txt""#
        ))
    );

    // Path bar context menu.
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.open_path_menu(gpui::point(gpui::px(300.), gpui::px(20.)), window, cx);
        });
    });
    cx.run_until_parked();
    assert_eq!(
        menu_labels(&view, cx).unwrap(),
        [
            t!("menu.copy_address"),
            t!("menu.copy_as_path"),
            t!("menu.edit_address"),
            "—".into(),
            t!("menu.clear_history"),
        ]
    );
    *shell.clipboard_text.lock() = None;
    run_command(&view, cx, MenuCommand::CopyAddress);
    wait_shell("copy address", || copied(&shell).is_some());
    assert_eq!(
        copied(&shell).as_deref(),
        Some("//nas/share"),
        "address should not be quoted"
    );

    cx.update(|_, cx| {
        SettingsStore::global(cx).update(cx, |s, cx| {
            s.update(|st| st.recent = vec![PathBuf::from(r"C:\x")], cx);
        });
    });
    let open_menu = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.open_path_menu(gpui::point(gpui::px(300.), gpui::px(20.)), window, cx);
            });
        });
    };
    open_menu(cx);
    run_command(&view, cx, MenuCommand::ClearHistory);
    cx.update(|_, cx| {
        assert!(
            SettingsStore::global(cx)
                .read(cx)
                .settings
                .recent
                .is_empty()
        );
    });
    open_menu(cx);
    run_command(&view, cx, MenuCommand::EditAddress);
    assert!(super::path_bar::editing_path(cx));
    assert_eq!(view.update(cx, |v, cx| v.path_text(cx)), "//nas/share");
}

/// Commands like cmd, powershell or `code .` typed in the path bar run in the current folder (like
/// Explorer). A name matching a subfolder navigates into it instead.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn typing_a_command_in_the_path_bar_runs_it_here(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\p", vec![dir("docs"), file("a.txt", 1)]);
    fs.insert_dir(r"C:\p\docs", vec![]);
    let shell = Arc::new(FakeShell::default());
    let (view, cx) = setup(cx, fs, Arc::clone(&shell), r"C:\p");
    wait_until(cx, &view, "load", loaded(r"C:\p"));
    let ran = |shell: &FakeShell| shell.ran.lock().clone();

    cx.dispatch_action(FocusPathBar);
    cx.simulate_input("cmd");
    cx.simulate_keystrokes("enter");
    wait_shell("run cmd", || !ran(&shell).is_empty());
    assert_eq!(ran(&shell), [("cmd".to_string(), PathBuf::from(r"C:\p"))]);
    assert!(!super::path_bar::editing_path(cx));

    cx.dispatch_action(FocusPathBar);
    cx.simulate_input("code .");
    cx.simulate_keystrokes("enter");
    wait_shell("run code", || ran(&shell).len() == 2);
    assert_eq!(ran(&shell)[1].0, "code .");

    // A folder name navigates in instead of running.
    cx.dispatch_action(FocusPathBar);
    cx.simulate_input("docs");
    cx.simulate_keystrokes("enter");
    wait_until(cx, &view, "enter docs", loaded(r"C:\p\docs"));
    assert_eq!(ran(&shell).len(), 2);
}

/// #504: a place only File Explorer shows (a Control Panel page typed as Explorer shows it, a
/// `shell:` folder, a `::{CLSID}` object) is handed to File Explorer as typed; the folder stays.
/// Names that are in this folder never ask the shell.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn shell_places_typed_in_the_path_bar_open_in_file_explorer(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\p", vec![dir("docs")]);
    fs.insert_dir(r"C:\p\docs", vec![]);
    let shell = Arc::new(FakeShell::default());
    let panel = r"Control Panel\Network and Internet\Network Connections";
    shell.namespace_paths.lock().push(panel.to_owned());
    let (view, cx) = setup(cx, fs, Arc::clone(&shell), r"C:\p");
    wait_until(cx, &view, "load", loaded(r"C:\p"));
    let opened = |shell: &FakeShell| shell.namespace_opened.lock().clone();

    cx.dispatch_action(FocusPathBar);
    cx.simulate_input(panel);
    cx.simulate_keystrokes("enter");
    wait_shell("control panel page", || opened(&shell).len() == 1);
    assert_eq!(opened(&shell), [panel]);
    assert!(!super::path_bar::editing_path(cx));

    let games = "shell:::{ED228FDF-9EA8-4870-83B1-96B02CFE0D52}";
    cx.dispatch_action(FocusPathBar);
    cx.simulate_input(games);
    cx.simulate_keystrokes("enter");
    wait_shell("shell object", || opened(&shell).len() == 2);
    assert_eq!(opened(&shell)[1], games);

    // The bare object, as Explorer's address bar takes it, is opened as `shell:` + it.
    cx.dispatch_action(FocusPathBar);
    cx.simulate_input("::{ED228FDF-9EA8-4870-83B1-96B02CFE0D52}");
    cx.simulate_keystrokes("enter");
    wait_shell("bare object", || opened(&shell).len() == 3);
    assert_eq!(opened(&shell)[2], games);

    // A folder here is still opened here, and the shell is not asked.
    cx.dispatch_action(FocusPathBar);
    cx.simulate_input("docs");
    cx.simulate_keystrokes("enter");
    wait_until(cx, &view, "enter docs", loaded(r"C:\p\docs"));
    assert_eq!(opened(&shell).len(), 3);
}

/// The path bar's list of recent locations: Alt+Down in the box (or the button at the bar's end)
/// opens the folders visited or typed lately, newest first and each once, the keyboard on the
/// list; Enter on one goes there; its last row forgets them all.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "Windows folder names ignore case")]
fn the_path_bar_lists_recent_locations(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    for dir in [r"C:\a", r"C:\b", r"C:\c"] {
        fs.insert_many(dir, 1);
    }
    let (view, cx) = setup(cx, fs, Arc::default(), r"C:\a");
    wait_until(cx, &view, "load", loaded(r"C:\a"));
    // The settings keep spellings apart; the list shows a place once.
    cx.update(|_, cx| {
        SettingsStore::global(cx).update(cx, |s, cx| {
            s.update(
                |st| {
                    st.recent = [r"C:\c", r"C:\b", r"c:\B\", r"C:\a"]
                        .map(PathBuf::from)
                        .to_vec();
                },
                cx,
            );
        });
    });
    let rows = |view: &Entity<Explorer>, cx: &mut VisualTestContext| {
        view.update(cx, |v, _| v.path_popup_rows_for_test())
            .map(|rows| rows.into_iter().map(|row| row.0).collect::<Vec<_>>())
    };

    cx.dispatch_action(FocusPathBar);
    cx.simulate_keystrokes("alt-down");
    cx.run_until_parked();
    assert_eq!(
        rows(&view, cx),
        Some(vec![
            "C:/c".to_owned(),
            "C:/b".to_owned(),
            "C:/a".to_owned(),
            t!("menu.clear_history").into_owned(),
        ])
    );
    assert!(
        !super::path_bar::editing_path(cx),
        "the list takes the keyboard from the box"
    );

    // Down to the second row, Enter: there.
    cx.simulate_keystrokes("down down enter");
    wait_until(cx, &view, "a recent folder", loaded(r"C:\b"));
    assert_eq!(rows(&view, cx), None, "the list closed");

    // F4 opens it too; the last row forgets the locations.
    cx.dispatch_action(FocusPathBar);
    cx.simulate_keystrokes("f4");
    cx.run_until_parked();
    assert_eq!(rows(&view, cx).map(|r| r.len()), Some(4));
    cx.simulate_keystrokes("up enter");
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert!(
            SettingsStore::global(cx)
                .read(cx)
                .settings
                .recent
                .is_empty()
        );
    });
    cx.dispatch_action(FocusPathBar);
    cx.simulate_keystrokes("alt-down");
    cx.run_until_parked();
    assert_eq!(rows(&view, cx), Some(Vec::new()), "nothing to list");
}

/// #479: Home has the path bar too, reading "Home". Ctrl+L there edits it with an empty box and
/// Home stays; Esc gives the keyboard back to Home with nothing changed; a click on the bar's
/// blank end edits it as on a folder; a path typed there and Enter opens it in this tab, Home
/// giving way, and Back comes back to Home.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn home_has_the_path_bar(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_many(r"C:\t", 1);
    fs.insert_many(r"C:\Work\Reports", 2);
    let (ws, cx) = setup_workspace(cx, fs, r"C:\t");
    let view = ws.update(cx, |ws, _| ws.active_view().clone());
    wait_until(cx, &view, "load", loaded(r"C:\t"));
    let refresh = |cx: &mut VisualTestContext| {
        for _ in 0..3 {
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
        }
    };
    let page = shown_page;
    let stop = super::sidebar_keys::keyboard_stop;
    let editing = editing_path;
    let home = Some(t!("home.title").into_owned());

    open_home(cx, false);
    refresh(cx);
    assert_eq!(page(cx), home);
    assert!(
        cx.debug_bounds("home-path-row").is_some(),
        "Home has the row"
    );
    assert!(
        cx.debug_bounds("crumb-home").is_some(),
        "the bar reads Home"
    );
    assert_eq!(stop(cx), "list0", "the page has the keyboard");

    // Ctrl+L: an empty box with the keyboard in it, Home still shown.
    cx.simulate_keystrokes("ctrl-l");
    refresh(cx);
    assert!(editing(cx));
    assert_eq!(view.update(cx, |v, cx| v.path_text(cx)), "");
    assert_eq!(stop(cx), "path");
    assert_eq!(page(cx), home, "Home stays");

    // Esc: back to Home with the keyboard, nothing opened.
    cx.simulate_input(r"C:\Wo");
    cx.simulate_keystrokes("escape");
    refresh(cx);
    assert!(!editing(cx));
    assert_eq!(page(cx), home);
    assert_eq!(stop(cx), "list0", "the keyboard is back on Home");
    assert_eq!(
        view.update(cx, |v, _| v.current_path().map(Path::to_path_buf)),
        Some(PathBuf::from(r"C:\t")),
        "the folder under Home is as it was"
    );

    // A click on the blank end edits it, as on a folder page.
    let blank = cx
        .debug_bounds("path-blank")
        .expect("the blank end is drawn");
    cx.simulate_click(blank.center(), gpui::Modifiers::none());
    refresh(cx);
    assert!(editing(cx), "a click edits the path");
    cx.simulate_keystrokes("escape");
    refresh(cx);
    assert!(!editing(cx));
    assert_eq!(page(cx), home);

    // A path typed and Enter: the folder opens in this tab and Home gives way.
    cx.simulate_keystrokes("ctrl-l");
    cx.simulate_input(r"C:\Work\Reports");
    cx.simulate_keystrokes("enter");
    wait_until(cx, &view, "the typed folder", loaded(r"C:\Work\Reports"));
    refresh(cx);
    assert_eq!(page(cx), None, "Home gave way");
    assert_eq!(
        ws.update(cx, |ws, _| ws.tab_views().count()),
        1,
        "the same tab"
    );
    assert!(!editing(cx));
    assert!(cx.debug_bounds("home-path-row").is_none());

    // Back: Home again, as from a folder picked on it.
    cx.simulate_keystrokes("alt-left");
    refresh(cx);
    assert_eq!(page(cx), home, "back from the typed folder shows Home");
}

/// A full path to a file typed or pasted in the path bar (with the quotes "Copy as path" adds)
/// selects the file in its folder.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn path_bar_file_path_selects_it_without_launching(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_many(r"C:\home", 1);
    let name = "Quarterly Review — 11月專案.docx";
    fs.insert_dir(
        r"C:\team\報告\Monthly\202611",
        vec![file("other.txt", 1), file(name, 10)],
    );
    let shell = Arc::new(FakeShell::default());
    let (view, cx) = setup(cx, fs, Arc::clone(&shell), r"C:\home");
    wait_until(cx, &view, "start folder", loaded(r"C:\home"));
    let target = PathBuf::from(r"C:\team\報告\Monthly\202611").join(name);
    cx.dispatch_action(FocusPathBar);
    cx.run_until_parked();
    cx.simulate_input(&format!("\"{}\"", target.display()));
    cx.simulate_keystrokes("enter");
    wait_until(
        cx,
        &view,
        "the file's folder",
        loaded(r"C:\team\報告\Monthly\202611"),
    );
    wait_until(cx, &view, "the file selected", |v| {
        selected_name(v).as_deref() == Some(name)
    });
    assert!(shell.opened.lock().is_empty());
    view.update(cx, |v, _| {
        assert!(v.error.is_none() && v.failed.is_none(), "not an error");
        assert!(
            shell.ran.lock().is_empty(),
            "a quoted path is not a command"
        );
        assert_eq!(
            v.history
                .back_target()
                .and_then(arke_core::Location::as_folder),
            Some(Path::new(r"C:\home"))
        );
    });
}

#[gpui::test]
fn path_bar_locates_an_executable_before_suggestions_arrive(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    let name = "DOpus13.20-Licensed-Setup.exe";
    fs.insert_dir(
        r"D:\dopus_test\out",
        vec![file(name, 1), file("other.txt", 1)],
    );
    fs.insert_many(r"C:\home", 0);
    let shell = Arc::new(FakeShell::default());
    let (view, cx) = setup(cx, fs, Arc::clone(&shell), r"C:\home");
    wait_until(cx, &view, "home folder", loaded(r"C:\home"));
    // Set the editor text without populating suggestions, just as for an immediate paste + Enter.
    let submit = |cx: &mut VisualTestContext, text: &str| {
        cx.dispatch_action(FocusPathBar);
        let input = view.update(cx, |v, _| v.path_input_for_test());
        input.update(cx, |i, cx| i.set_text(text.to_owned(), cx));
        cx.simulate_keystrokes("enter");
    };
    submit(cx, &format!(r#""D:\dopus_test\out\{name}""#));
    wait_until(cx, &view, "selected executable", |v| {
        loaded(r"D:\dopus_test\out")(v) && selected_names(v) == [name]
    });
    cx.simulate_keystrokes("end");
    assert_eq!(view.update(cx, |v, _| selected_names(v)), ["other.txt"]);
    submit(cx, name);
    wait_until(cx, &view, "selected by filename", |v| {
        selected_names(v) == [name]
    });
    assert!(shell.opened.lock().is_empty());
    assert!(shell.ran.lock().is_empty());
}

#[gpui::test]
fn home_path_bar_locates_a_file_in_the_same_tab(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_many(r"C:\start", 0);
    fs.insert_dir(r"D:\out", vec![file("setup.exe", 1)]);
    let shell = Arc::new(FakeShell::default());
    let (ws, cx) = setup_workspace_with(cx, fs, Arc::clone(&shell), r"C:\start");
    let view = ws.update(cx, |ws, _| ws.active_view().clone());
    wait_until(cx, &view, "start folder", loaded(r"C:\start"));
    open_home(cx, false);
    cx.simulate_keystrokes("ctrl-l");
    cx.simulate_input(r"D:\out\setup.exe");
    cx.simulate_keystrokes("enter");
    wait_until(cx, &view, "file located from Home", |v| {
        loaded(r"D:\out")(v) && selected_names(v) == ["setup.exe"]
    });
    assert!(shown_page(cx).is_none());
    assert!(shell.opened.lock().is_empty());
}

#[gpui::test]
fn a_file_opened_at_startup_still_launches(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\work", vec![file("readme.txt", 1)]);
    let shell = Arc::new(FakeShell::default());
    let path = r"C:\work\readme.txt";
    let (view, cx) = setup(cx, fs, Arc::clone(&shell), path);
    wait_until(cx, &view, "file located on startup", |v| {
        loaded(r"C:\work")(v) && selected_names(v) == ["readme.txt"]
    });
    wait_shell("file opened on startup", || !shell.opened.lock().is_empty());
    assert_eq!(shell.opened.lock().as_slice(), [PathBuf::from(path)]);
}
