//! WHAT A MOUSE BUTTON CAN DO (Controls → Mouse → Buttons): a CLOSED LIST,
//! never a command typed by hand — each one Golem's own way of doing it, the
//! same as its key binds (`system/home/hypr/standard/binds/*.lua`): the
//! compositor's calls, the dock's own verbs, a key sent to the window.
//!
//! Stored by its id in `settings.json`; an id this build does not know is
//! the button's own job (an older or newer dock never runs a guess).

use crate::i18n::tr;

/// How an action is done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Way {
    /// Not diverted: what the mouse does with it as made.
    Own,
    /// Diverted, and nothing done (the button is quiet).
    Nothing,
    /// Remapped on the mouse itself to another of its controls (a click):
    /// works in every app with no dock in between.
    Remap(u16),
    /// Lua the compositor runs (`hypr::eval`).
    Lua(&'static str),
    /// A key combination sent to the window in front.
    Keys(&'static str, &'static str),
    /// A program the compositor starts (its session's environment).
    Run(&'static str),
    /// One of the dock's own verbs (`waverunner-ctl <verb>`).
    Dock(&'static str),
    /// Held and moved: the four ways and a click (the gesture button).
    Gestures,
    /// The desk beside this one on this screen (+1 / -1).
    Desk(i8),
}

/// The controls a remap may point at (REPROG_CONTROLS_V4's ids).
pub(crate) const CID_LEFT: u16 = 0x50;
pub(crate) const CID_RIGHT: u16 = 0x51;
pub(crate) const CID_MIDDLE: u16 = 0x52;
pub(crate) const CID_BACK: u16 = 0x53;
pub(crate) const CID_FORWARD: u16 = 0x56;

/// Which family an action is shown in (the page's words, in this order).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Family {
    Mouse,
    Windows,
    Golem,
    Keys,
    Media,
}

pub(crate) const FAMILIES: [(Family, &str); 5] = [
    (Family::Mouse, "Mouse"),
    // (Not "Windows": that is the other system's name in the catalogues.)
    (Family::Windows, "Windows and desks"),
    (Family::Golem, "Golem"),
    (Family::Keys, "Keys"),
    (Family::Media, "Sound and music"),
];

pub(crate) struct Action {
    pub id: &'static str,
    /// Its words (English: `tr` where it is drawn).
    pub name: &'static str,
    pub family: Family,
    pub way: Way,
}

const fn a(id: &'static str, name: &'static str, family: Family, way: Way) -> Action {
    Action { id, name, family, way }
}

/// The next desk on the pointer's screen: the same block of desks a screen
/// owns (`standard/screens.lua`: 100 a screen, 18 desks), one step, never
/// past its ends — a swipe's step.
const DESK_LUA: &str = "local m = hl.get_active_monitor(); \
if m and m.active_workspace and m.active_workspace.id >= 1 then \
local id = m.active_workspace.id; local base = math.floor((id - 1) / 100) * 100; \
local to = id + STEP; \
if to > base and to <= base + 18 then hl.dispatch(hl.dsp.focus({ workspace = to })) end end";

pub(crate) const ACTIONS: &[Action] = &[
    a("default", "As made", Family::Mouse, Way::Own),
    a("nothing", "Nothing", Family::Mouse, Way::Nothing),
    a("gestures", "Gestures", Family::Mouse, Way::Gestures),
    a("click-left", "Left click", Family::Mouse, Way::Remap(CID_LEFT)),
    a("click-right", "Right click", Family::Mouse, Way::Remap(CID_RIGHT)),
    a("click-middle", "Middle click", Family::Mouse, Way::Remap(CID_MIDDLE)),
    a("click-back", "Back", Family::Mouse, Way::Remap(CID_BACK)),
    a("click-forward", "Forward", Family::Mouse, Way::Remap(CID_FORWARD)),
    // The windows and the desks.
    a("overview", "Overview", Family::Windows, Way::Lua("if hl.plugin and hl.plugin.waveview then hl.plugin.waveview.toggle() end")),
    a("desk-next", "Next desk", Family::Windows, Way::Desk(1)),
    a("desk-prev", "Previous desk", Family::Windows, Way::Desk(-1)),
    a("window-next", "Next window", Family::Windows, Way::Dock("focus-next")),
    a("window-close", "Close window", Family::Windows, Way::Lua("hl.dispatch(hl.dsp.window.close())")),
    a("window-full", "Full screen", Family::Windows, Way::Lua("hl.dispatch(hl.dsp.window.fullscreen({ action = \"toggle\" }))")),
    a("window-float", "Float window", Family::Windows, Way::Lua("hl.dispatch(hl.dsp.window.float({ action = \"toggle\" }))")),
    a("stage", "Stage", Family::Windows, Way::Dock("stage-toggle")),
    // Golem's own.
    a("launcher", "Launcher", Family::Golem, Way::Dock("toggle")),
    a("controls", "Quick controls", Family::Golem, Way::Dock("fast-controls")),
    a("ask", "Ask Golem", Family::Golem, Way::Dock("ask")),
    a("clipboard", "Clipboard", Family::Golem, Way::Dock("card at clipboard")),
    a("emoji", "Emoji", Family::Golem, Way::Dock("card at emoji")),
    a("screenshot", "Screenshot", Family::Golem, Way::Dock("capture shot")),
    a("capture", "Capture tool", Family::Golem, Way::Dock("capture")),
    a("lock", "Lock screen", Family::Golem, Way::Run("lock")),
    // Keys to the window in front.
    a("copy", "Copy", Family::Keys, Way::Keys("CTRL", "c")),
    a("paste", "Paste", Family::Keys, Way::Keys("CTRL", "v")),
    a("cut", "Cut", Family::Keys, Way::Keys("CTRL", "x")),
    a("undo", "Undo", Family::Keys, Way::Keys("CTRL", "z")),
    a("redo", "Redo", Family::Keys, Way::Keys("CTRL SHIFT", "z")),
    a("tab-next", "Next tab", Family::Keys, Way::Keys("CTRL", "Tab")),
    a("tab-prev", "Previous tab", Family::Keys, Way::Keys("CTRL SHIFT", "Tab")),
    a("tab-close", "Close tab", Family::Keys, Way::Keys("CTRL", "w")),
    a("zoom-in", "Zoom in", Family::Keys, Way::Keys("CTRL", "equal")),
    a("zoom-out", "Zoom out", Family::Keys, Way::Keys("CTRL", "minus")),
    a("enter", "Enter", Family::Keys, Way::Keys("", "Return")),
    // Sound and music: Golem's media keys' own commands.
    a("play", "Play or pause", Family::Media, Way::Run("playerctl play-pause")),
    a("track-next", "Next track", Family::Media, Way::Run("playerctl next")),
    a("track-prev", "Previous track", Family::Media, Way::Run("playerctl previous")),
    a("volume-up", "Volume up", Family::Media, Way::Run("wpctl set-volume -l 1 @DEFAULT_AUDIO_SINK@ 5%+")),
    a("volume-down", "Volume down", Family::Media, Way::Run("wpctl set-volume @DEFAULT_AUDIO_SINK@ 5%-")),
    a("mute", "Mute", Family::Media, Way::Run("wpctl set-mute @DEFAULT_AUDIO_SINK@ toggle")),
    a("mic", "Microphone off", Family::Media, Way::Run("wpctl set-mute @DEFAULT_AUDIO_SOURCE@ toggle")),
];

/// An action by its id.
pub(crate) fn by_id(id: &str) -> Option<&'static Action> {
    ACTIONS.iter().find(|a| a.id == id)
}

/// The volume's commands say the level on the gear afterwards, as the
/// keys' binds do (`then_say`): a click on a button is a key too.
fn said_after(command: &str) -> Option<&'static str> {
    if command.starts_with("wpctl set-volume") || command.contains("@DEFAULT_AUDIO_SINK@ toggle") {
        Some("volume")
    } else if command.contains("@DEFAULT_AUDIO_SOURCE@") {
        Some("mic")
    } else {
        None
    }
}

fn lua_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// What the dock does for an action (run on the loop: `Dock` verbs are the
/// loop's own commands).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Deed {
    /// Lua for the compositor.
    Lua(String),
    /// A verb of the dock's own.
    Dock(&'static str),
    /// Nothing to do here (the mouse does it, or nothing is wanted).
    None,
}

/// The deed for an action. `ctl` is the dock's own `waverunner-ctl` (for a
/// level said after a volume change).
pub(crate) fn deed(action: &Action, ctl: Option<&str>) -> Deed {
    match action.way {
        Way::Own | Way::Nothing | Way::Remap(_) | Way::Gestures => Deed::None,
        Way::Lua(lua) => Deed::Lua(lua.to_owned()),
        Way::Desk(step) => Deed::Lua(DESK_LUA.replace("STEP", &step.to_string())),
        Way::Keys(mods, key) => {
            Deed::Lua(format!("hl.dispatch(hl.dsp.send_shortcut({{ mods = {}, key = {} }}))", lua_string(mods), lua_string(key)))
        }
        Way::Run(command) => {
            let line = match (said_after(command), ctl) {
                (Some(what), Some(ctl)) => format!("sh -c '{command} && {ctl} level {what}'"),
                _ => command.to_owned(),
            };
            Deed::Lua(format!("hl.dispatch(hl.dsp.exec_cmd({}))", lua_string(&line)))
        }
        Way::Dock(verb) => Deed::Dock(verb),
    }
}

/// The words of an action (translated).
pub(crate) fn words(id: &str) -> String {
    tr(by_id(id).map_or("As made", |a| a.name)).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_action_has_its_own_id() {
        let mut ids: Vec<_> = ACTIONS.iter().map(|a| a.id).collect();
        ids.sort_unstable();
        let n = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), n);
        assert!(by_id("default").is_some_and(|a| a.way == Way::Own));
        assert!(by_id("rm -rf").is_none());
    }

    #[test]
    fn every_dock_verb_is_one_the_dock_knows() {
        for a in ACTIONS {
            if let Way::Dock(verb) = a.way {
                assert!(verb.parse::<waverunner_proto::Command>().is_ok(), "{verb}");
            }
        }
    }

    #[test]
    fn keys_and_programs_become_the_compositors_calls() {
        let copy = by_id("copy").unwrap();
        assert_eq!(deed(copy, None), Deed::Lua("hl.dispatch(hl.dsp.send_shortcut({ mods = \"CTRL\", key = \"c\" }))".into()));
        let up = by_id("volume-up").unwrap();
        let Deed::Lua(lua) = deed(up, Some("/x/waverunner-ctl")) else { panic!() };
        assert!(lua.contains("&& /x/waverunner-ctl level volume"), "{lua}");
        let Deed::Lua(desk) = deed(by_id("desk-prev").unwrap(), None) else { panic!() };
        assert!(desk.contains("id + -1") && !desk.contains("STEP"), "{desk}");
        assert_eq!(deed(by_id("click-back").unwrap(), None), Deed::None);
    }
}
