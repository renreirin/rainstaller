use gpui_kit::{App, KeyBinding};
use rainstaller_core::Game;

use super::WorkspaceView;

gpui_kit::actions!(
    rainstaller,
    [
        RefreshCatalog,
        OpenSettings,
        FocusSearch,
        QuickSearch,
        DismissOverlay,
        ToggleSidebar,
        OpenHome,
        PlayActiveGame,
        SelectGame1,
        SelectGame2,
        SelectGame3,
        SelectGame4,
        SelectGame5,
        SelectGame6,
        SelectGame7,
        SelectGame8,
        SelectGame9,
        ModListUp,
        ModListDown,
        ModListToggle,
        ModListInspect,
    ]
);

pub const APP_KEY_CONTEXT: &str = "Rainstaller";

/// Register application-scoped keyboard shortcuts.
pub fn bind_app_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-r", RefreshCatalog, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("cmd-r", RefreshCatalog, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("ctrl-,", OpenSettings, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("cmd-,", OpenSettings, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("ctrl-f", FocusSearch, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("cmd-f", FocusSearch, Some(APP_KEY_CONTEXT)),
        KeyBinding::new(
            "/",
            QuickSearch,
            Some("Rainstaller && !Input && !FlyoutMenu"),
        ),
        KeyBinding::new("escape", DismissOverlay, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("ctrl-b", ToggleSidebar, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("cmd-b", ToggleSidebar, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("ctrl-0", OpenHome, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("cmd-0", OpenHome, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("ctrl-1", SelectGame1, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("cmd-1", SelectGame1, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("ctrl-2", SelectGame2, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("cmd-2", SelectGame2, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("ctrl-3", SelectGame3, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("cmd-3", SelectGame3, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("ctrl-4", SelectGame4, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("cmd-4", SelectGame4, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("ctrl-5", SelectGame5, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("cmd-5", SelectGame5, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("ctrl-6", SelectGame6, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("cmd-6", SelectGame6, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("ctrl-7", SelectGame7, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("cmd-7", SelectGame7, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("ctrl-8", SelectGame8, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("cmd-8", SelectGame8, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("ctrl-9", SelectGame9, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("cmd-9", SelectGame9, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("f5", PlayActiveGame, Some(APP_KEY_CONTEXT)),
        KeyBinding::new(
            "up",
            ModListUp,
            Some("Rainstaller && !Input && !FlyoutMenu"),
        ),
        KeyBinding::new(
            "down",
            ModListDown,
            Some("Rainstaller && !Input && !FlyoutMenu"),
        ),
        KeyBinding::new(
            "space",
            ModListToggle,
            Some("Rainstaller && !Input && !FlyoutMenu"),
        ),
        KeyBinding::new(
            "enter",
            ModListInspect,
            Some("Rainstaller && !Input && !FlyoutMenu"),
        ),
    ]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlobalShortcutInput {
    SlashSearch,
    CtrlZero,
    CtrlDigit(usize),
    PlayGame,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GlobalShortcutAction {
    FocusSearch,
    OpenHome,
    SelectGame(String),
    PlayGame(String),
}

pub fn resolve_global_shortcut(
    input: GlobalShortcutInput,
    active_view: WorkspaceView,
    search_focused: bool,
    dialog_open: bool,
    games: &[Game],
    active_game_id: Option<&str>,
    can_play_active: bool,
) -> Option<GlobalShortcutAction> {
    if dialog_open {
        return None;
    }
    match input {
        GlobalShortcutInput::SlashSearch => {
            if active_view == WorkspaceView::Game && !search_focused {
                Some(GlobalShortcutAction::FocusSearch)
            } else {
                None
            }
        }
        GlobalShortcutInput::CtrlZero => Some(GlobalShortcutAction::OpenHome),
        GlobalShortcutInput::CtrlDigit(digit) => {
            if digit == 0 {
                return None;
            }
            games
                .get(digit - 1)
                .map(|g| GlobalShortcutAction::SelectGame(g.id.clone()))
        }
        GlobalShortcutInput::PlayGame => {
            if active_view == WorkspaceView::Game && can_play_active {
                active_game_id.map(|id| GlobalShortcutAction::PlayGame(id.to_string()))
            } else {
                None
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModRowKeyInput {
    Up,
    Down,
    Space,
    Enter,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModRowKeyAction {
    MoveFocus { mod_id: String, index: usize },
    ToggleOrInstall(String),
    Inspect(String),
}

pub fn step_focused_mod(
    visible_ids: &[String],
    current: Option<&str>,
    delta: isize,
) -> Option<String> {
    if visible_ids.is_empty() {
        return None;
    }
    let last = visible_ids.len() - 1;
    let next_ix = match current.and_then(|id| visible_ids.iter().position(|v| v == id)) {
        Some(ix) => (ix as isize + delta).clamp(0, last as isize) as usize,
        None if delta < 0 => last,
        None => 0,
    };
    visible_ids.get(next_ix).cloned()
}

pub fn sync_focused_mod(visible_ids: &[String], current: Option<&str>) -> Option<String> {
    let id = current?;
    visible_ids.iter().find(|v| v.as_str() == id).cloned()
}

pub fn mod_row_keys_blocked(
    dialog_open: bool,
    inspector_open: bool,
    inspector_overlay: bool,
) -> bool {
    dialog_open || (inspector_open && inspector_overlay)
}

pub fn resolve_mod_row_key(
    input: ModRowKeyInput,
    active_view: WorkspaceView,
    text_input_focused: bool,
    overlay_blocking: bool,
    keyboard_nav_active: bool,
    visible_ids: &[String],
    current_focused: Option<&str>,
) -> Option<ModRowKeyAction> {
    if active_view != WorkspaceView::Game || text_input_focused || overlay_blocking {
        return None;
    }
    match input {
        ModRowKeyInput::Up | ModRowKeyInput::Down => {
            let delta = if input == ModRowKeyInput::Up { -1 } else { 1 };
            let mod_id = step_focused_mod(visible_ids, current_focused, delta)?;
            let index = visible_ids.iter().position(|id| id == &mod_id)?;
            Some(ModRowKeyAction::MoveFocus { mod_id, index })
        }
        ModRowKeyInput::Space => {
            if !keyboard_nav_active {
                return None;
            }
            let mod_id = sync_focused_mod(visible_ids, current_focused)?;
            Some(ModRowKeyAction::ToggleOrInstall(mod_id))
        }
        ModRowKeyInput::Enter => {
            if !keyboard_nav_active {
                return None;
            }
            let mod_id = sync_focused_mod(visible_ids, current_focused)?;
            Some(ModRowKeyAction::Inspect(mod_id))
        }
    }
}
