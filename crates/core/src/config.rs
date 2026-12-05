//! Configuration types, loaded from
//! `$XDG_CONFIG_HOME/waverunner/config.toml` (default `~/.config/...`).
//!
//! Every field has a default so a missing or partial file always yields a
//! usable configuration. Unknown keys are rejected to catch typos early.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Errors that can occur while loading the configuration file.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// The file exists but could not be read.
    #[error("failed to read {path}: {source}")]
    Io {
        /// Path of the offending file.
        path: PathBuf,
        /// Underlying I/O error.
        source: std::io::Error,
    },
    /// The file was read but is not valid TOML / does not match the schema.
    #[error("failed to parse {path}: {source}")]
    Parse {
        /// Path of the offending file.
        path: PathBuf,
        /// Underlying TOML error.
        source: toml::de::Error,
    },
}

/// Top-level configuration.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Popup geometry.
    pub window: WindowConfig,
    /// Animation curves and timings.
    pub animation: AnimationConfig,
    /// Colors and shapes.
    pub theme: ThemeConfig,
    /// Pointer/gesture behavior.
    pub input: InputConfig,
    /// Application launch behavior.
    pub launch: LaunchConfig,
    /// The "OPTIONS" topbar — a reserved strip at the top of the screen.
    pub options: OptionsConfig,
    /// The desktop: `~/Desktop` drawn as icons behind the windows.
    pub desktop: DesktopConfig,
    /// Accessibility intents (reduce motion / reduce transparency).
    pub accessibility: AccessibilityConfig,
}

/// The desktop: a layer-shell surface under the windows (above the
/// wallpaper) showing the files in `~/Desktop` as icons, the way macOS and
/// Windows do. Read-only for now: a click opens the file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DesktopConfig {
    /// Whether the desktop surface is created at all.
    pub enabled: bool,
    /// Integer supersampling factor, matching [`WindowConfig::render_scale`]
    /// (the fallback when the compositor offers no fractional scale).
    pub render_scale: u32,
}

impl Default for DesktopConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            render_scale: 2,
        }
    }
}

/// Accessibility intents. One system-wide setting writes these alongside
/// its compositor and app counterparts (see the Golem repo,
/// `accessibility-research.md` §4: one intent, four consumers) — the
/// daemon only reads and honours its own share.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AccessibilityConfig {
    /// Snap every shell animation straight to its end state: opens, closes,
    /// slides, springs and the AGUA water all settle instantly. Progress
    /// indicators (install rings, the battery alarm) still display — they
    /// are information, not ornament.
    pub reduce_motion: bool,
    /// Draw the shell's glass surfaces opaque: the card/dock background,
    /// the open box panels and the OPTIONS bar drop their translucency so
    /// text always sits on solid ground. (The compositor's own blur and
    /// window opacity are its consumers of the same intent, not ours.)
    pub reduce_transparency: bool,
}

/// Application launch behavior.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LaunchConfig {
    /// Command prefix used to run `Terminal=true` apps inside a terminal
    /// emulator. The app's command line is appended as `sh -c '<exec>'`,
    /// which suits terminals that accept a trailing command directly
    /// (foot, kitty, wezterm); terminals that need a flag include it
    /// here, e.g. `terminal = "alacritty -e"`.
    pub terminal: String,
}

impl Default for LaunchConfig {
    fn default() -> Self {
        Self {
            terminal: "foot".to_owned(),
        }
    }
}

/// The "OPTIONS" topbar: a second layer-shell surface anchored to the top
/// edge, reserving its own strip (exclusive zone) so windows and the dock
/// lay out beneath it. This is the foundation for glanceable status and
/// quick-setting modules; for now it is just a glass bar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OptionsConfig {
    /// Whether the topbar is created at all.
    pub enabled: bool,
    /// Height of the reserved strip, in logical pixels.
    pub height: u32,
    /// Integer supersampling factor, matching [`WindowConfig::render_scale`]
    /// so text and icons stay crisp on HiDPI/fractional outputs.
    pub render_scale: u32,
    /// Opt-in: enrich copied links by fetching their page metadata over the
    /// network (OpenGraph `og:title`/`og:description`/`og:image`, with an
    /// oEmbed fast-path for known providers). **Off by default** — enabling it
    /// makes the daemon issue an outbound request to every URL you copy.
    pub link_unfurl: bool,
}

impl Default for OptionsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            height: 28,
            render_scale: 2,
            link_unfurl: false,
        }
    }
}

impl Config {
    /// Compute the config file path from `XDG_CONFIG_HOME`, falling back
    /// to `~/.config`.
    pub fn default_path() -> PathBuf {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("waverunner").join("config.toml")
    }

    /// Load configuration from [`Config::default_path`].
    ///
    /// A missing file is not an error: defaults are returned. A present
    /// but malformed file *is* an error — silently ignoring a broken
    /// config confuses users more than failing loudly.
    pub fn load() -> Result<Self, ConfigError> {
        Self::load_from(Self::default_path())
    }

    /// Load configuration from an explicit path (missing file ⇒ defaults).
    pub fn load_from(path: PathBuf) -> Result<Self, ConfigError> {
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(source) => return Err(ConfigError::Io { path, source }),
        };
        toml::from_str(&text).map_err(|source| ConfigError::Parse { path, source })
    }
}

/// Card geometry, in logical pixels (scale factor applied by the daemon).
///
/// The UI is one fixed-size rounded card that slides up from below the
/// bottom screen edge. Docked, only its top `input_bar_height` pixels
/// peek above the edge; open, the whole card floats `bottom_margin`
/// pixels above it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WindowConfig {
    /// Width of the card.
    pub width: u32,
    /// Full height of the card (input bar + result list).
    pub height: u32,
    /// Height of the card's top sliver shown in the docked state.
    pub input_bar_height: u32,
    /// Gap between the fully risen card and the bottom screen edge.
    pub bottom_margin: u32,
    /// Integer supersampling factor: the daemon renders its buffer at
    /// `logical × render_scale` physical pixels and lets the compositor
    /// downscale to the (possibly fractional) output scale. `2` keeps
    /// icons and text crisp on HiDPI/fractional displays; `1` renders at
    /// logical resolution (sharp only on scale-1 outputs).
    pub render_scale: u32,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            width: 720,
            // Tall enough for the three popup sections: the 6×3 app
            // grid plus the single-row Install and Files strips.
            height: 680,
            // 46 wraps the 40px dock icons with matching ~3px breathing
            // room above AND below (the icon baseline floats 2px off the
            // slot bottom — see content's DOCK_BASELINE_PAD); at 42 the
            // icons sat flush on the bar's bottom edge.
            input_bar_height: 46,
            bottom_margin: 8,
            render_scale: 2,
        }
    }
}

/// Animation configuration for the open and close transitions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AnimationConfig {
    /// Curve for the box growing (Dock -> Open, or straight to Open).
    pub open: CurveConfig,
    /// Curve for the box shrinking (Open -> Dock/Hidden).
    pub close: CurveConfig,
    /// Curve for the autohide dock sliding up (Hidden -> Dock).
    pub dock_reveal: CurveConfig,
    /// Curve for the autohide dock sliding down (Dock -> Hidden).
    pub dock_hide: CurveConfig,
    /// Duration in milliseconds of the app-box open/close grow (eased);
    /// deliberately slow so the box is seen expanding to fill the grid.
    pub group_expand_ms: u32,
}

/// The shape of a single animation curve.
///
/// `kind` selects the curve; `duration_ms` applies to the eased kinds,
/// while the `spring_*` fields apply to `kind = "spring"`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CurveConfig {
    /// One of: `spring`, `ease-out-quart`, `ease-out-cubic`, `ease-in-cubic`.
    pub kind: CurveKind,
    /// Duration in milliseconds (eased kinds only).
    pub duration_ms: u32,
    /// Spring stiffness (spring kind only).
    pub spring_stiffness: f32,
    /// Spring damping (spring kind only).
    pub spring_damping: f32,
    /// Spring mass (spring kind only).
    pub spring_mass: f32,
}

impl Default for CurveConfig {
    fn default() -> Self {
        Self {
            kind: CurveKind::Spring,
            duration_ms: 220,
            // Box open: lightly underdamped (ζ≈0.85) so it overshoots the
            // top a touch and settles back — a subtle bounce. Tuned live
            // to ~480ms so the content ride reads without dragging.
            spring_stiffness: 622.0,
            spring_damping: 42.0,
            spring_mass: 1.0,
        }
    }
}

impl CurveConfig {
    /// Default close curve: a lightly-underdamped spring so the box dips
    /// a touch past the dock rest before settling — a subtle bounce.
    pub fn default_close() -> Self {
        Self {
            // Box close: critically damped and fast (ζ≈1, near-instant) —
            // the card snaps onto the dock rest and stops. No dip.
            kind: CurveKind::Spring,
            spring_stiffness: 5000.0,
            spring_damping: 141.0,
            spring_mass: 1.0,
            ..Self::default()
        }
    }
}

impl Default for AnimationConfig {
    fn default() -> Self {
        Self {
            open: CurveConfig::default(),
            close: CurveConfig::default_close(),
            // Dock autohide slide, tuned independently of the box: a
            // crisp spring up (small settle), a quick ease down. Same
            // feel as the earlier 30/9 · 1800ms tuning, at real speed.
            dock_reveal: CurveConfig {
                // Calling the dock is a plain eased rise — no spring, so it
                // can never overshoot or bounce; the bar just slides up and
                // stops. An eased curve also reports zero velocity, so the
                // AGUA icon water stays flat on a summon (only the box
                // open/close spring sloshes it).
                kind: CurveKind::EaseOutCubic,
                duration_ms: 200,
                ..CurveConfig::default()
            },
            dock_hide: CurveConfig {
                kind: CurveKind::EaseInCubic,
                duration_ms: 95,
                ..CurveConfig::default()
            },
            group_expand_ms: 190,
        }
    }
}

/// Enumeration of supported curve kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CurveKind {
    /// Damped spring (slight settle, no big overshoot).
    Spring,
    /// Ease-out quartic.
    EaseOutQuart,
    /// Ease-out cubic.
    EaseOutCubic,
    /// Ease-in cubic.
    EaseInCubic,
}

/// Pointer/gesture behavior.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct InputConfig {
    /// Natural (content-follows-fingers) scroll direction for the dock
    /// expand/collapse gesture: scrolling *down* on the dock opens the
    /// popup, scrolling *up* collapses it. Set to `false` for classic
    /// wheel direction (up opens).
    pub natural_scroll: bool,
    /// Reveal the dock when the pointer touches the bottom screen edge
    /// (within the dock's horizontal span). While hidden, a thin
    /// `edge_reveal_px` strip stays pointer-sensitive.
    pub edge_reveal: bool,
    /// Height of the edge-reveal strip, in logical pixels. Keep a few px
    /// of margin: some pointer stacks (e.g. VM tablet integration) clamp
    /// the cursor short of the true last screen row.
    pub edge_reveal_px: u32,
    /// Hide the dock again when the pointer leaves it.
    pub autohide: bool,
    /// Grace period before auto-hiding, in milliseconds. Re-entering
    /// within this window cancels the hide.
    pub autohide_delay_ms: u32,
    /// Keep the dock visible while no window overlaps its zone and only
    /// hide when one does (macOS dodge-windows). Needs Hyprland IPC;
    /// silently falls back to always-auto-hide elsewhere.
    pub intellihide: bool,
}

impl Default for InputConfig {
    fn default() -> Self {
        Self {
            natural_scroll: true,
            edge_reveal: true,
            edge_reveal_px: 5,
            autohide: true,
            autohide_delay_ms: 300,
            intellihide: true,
        }
    }
}

/// Colors and shape parameters. Colors are `#rrggbb` or `#rrggbbaa` hex.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ThemeConfig {
    /// Card background color. Its alpha is THE STANDARD's `glass-bar` (.50,
    /// D9; the daemon floors it there and makes it solid under Reduce
    /// transparency); a denser one (Golem's light tier) keeps its own.
    pub background: String,
    /// NOT READ since THE STANDARD (D1, 2026-12-05): the dock's card, docked
    /// and open, takes the windows' curve (the daemon's
    /// `tokens::RADIUS_WINDOW`). Kept so an older config.toml still parses.
    pub corner_radius: f32,
    /// Primary text color (app names).
    pub text: String,
    /// Hover-highlight fill behind dock icons and list rows.
    pub highlight: String,
    /// Icon theme name for `freedesktop-icons` lookup (falls back to
    /// `hicolor` automatically).
    pub icon_theme: String,
    /// Frosted squircle plate behind every icon: trims each icon to its
    /// content, scales it to a uniform size and centers it on an identical
    /// translucent rounded tile, so a mix of circular and square theme
    /// icons reads as one cohesive dock (macOS/iOS style). Baked once per
    /// icon (cached), so there is no per-frame cost.
    pub icon_plate: bool,
    /// Superellipse corner-mask exponent, used only when `icon_plate` is
    /// off: ~5 ≈ Apple corners, lower is rounder (2 ≈ circle), higher is
    /// squarer. `0` disables it. It only trims a tile's extreme corners,
    /// so it rounds full-bleed square icons but leaves circular or padded
    /// ones unchanged — hence plates are the default for real cohesion.
    pub icon_squircle: f32,
    /// Opacity of every OPEN box — the menubox (Apps / Install / Files and
    /// the settings panel on it), the dock's group boxes and the OPTIONS
    /// boxes (clipboard, notifications, …) — `0.0..=1.0`. Unset: each keeps
    /// its own glass as before (the background's alpha; OPTIONS boxes 80%).
    /// Golem's light effects tier (no compositor blur) sets it denser, so
    /// what sits behind an open box does not read straight through it (ASUS
    /// X550LC, 2026-10-02; Max picked 95%). The resting dock and FAST
    /// LAUNCH keep their lighter glass.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open_opacity: Option<f32>,
}

impl Default for ThemeConfig {
    fn default() -> Self {
        Self {
            background: "#05070980".to_owned(),
            corner_radius: 16.0,
            text: "#ffffffff".to_owned(),
            highlight: "#05070920".to_owned(),
            icon_theme: "hicolor".to_owned(),
            icon_plate: true,
            icon_squircle: 0.0,
            open_opacity: None,
        }
    }
}

impl ThemeConfig {
    /// Parse [`ThemeConfig::background`] into linear-ish RGBA floats in
    /// `0.0..=1.0`. Invalid values fall back to an opaque dark grey rather
    /// than erroring per frame.
    /// An open box's alpha: [`ThemeConfig::open_opacity`] when set, else
    /// that box's own `fallback`.
    pub fn open_alpha(&self, fallback: f32) -> f32 {
        self.open_opacity.map_or(fallback, |a| a.clamp(0.0, 1.0))
    }

    pub fn background_rgba(&self) -> [f32; 4] {
        parse_hex_rgba(&self.background).unwrap_or([0.02, 0.027, 0.035, 0.502])
    }

    /// Parse [`ThemeConfig::text`], falling back to white.
    pub fn text_rgba(&self) -> [f32; 4] {
        parse_hex_rgba(&self.text).unwrap_or([1.0, 1.0, 1.0, 1.0])
    }

    /// Parse [`ThemeConfig::highlight`], falling back to a faint dark tint.
    pub fn highlight_rgba(&self) -> [f32; 4] {
        parse_hex_rgba(&self.highlight).unwrap_or([0.02, 0.027, 0.035, 0.125])
    }

    /// Reduce-transparency support: force the card background to full
    /// alpha, so every surface built from it (the card, the dock, the box
    /// panels, the dock label pills) draws solid. Hover/emphasis tints are
    /// left alone — they read *on* the now-opaque ground.
    pub fn force_opaque_background(&mut self) {
        let hex = self.background.trim_start_matches('#');
        if hex.len() == 8 {
            if let Some(rgb) = hex.get(..6) {
                self.background = format!("#{rgb}ff");
            }
        }
    }
}

/// Parse `#rrggbb` or `#rrggbbaa` into RGBA floats.
fn parse_hex_rgba(s: &str) -> Option<[f32; 4]> {
    let hex = s.strip_prefix('#')?;
    let byte = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
    match hex.len() {
        6 => Some([
            byte(0)? as f32 / 255.0,
            byte(2)? as f32 / 255.0,
            byte(4)? as f32 / 255.0,
            1.0,
        ]),
        8 => Some([
            byte(0)? as f32 / 255.0,
            byte(2)? as f32 / 255.0,
            byte(4)? as f32 / 255.0,
            byte(6)? as f32 / 255.0,
        ]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn theme_open_opacity_is_optional() {
        let t: ThemeConfig = toml::from_str("background = \"#050709e6\"").unwrap();
        assert_eq!(t.open_opacity, None, "unset keeps the background's own alpha");
        let t: ThemeConfig = toml::from_str("open_opacity = 0.96").unwrap();
        assert_eq!(t.open_opacity, Some(0.96));
    }

    use super::*;

    #[test]
    fn defaults_are_sane() {
        let c = Config::default();
        assert!(c.window.input_bar_height < c.window.height);
        // Box close is a lightly-underdamped spring (subtle settle bounce)
        // by design — see CurveConfig::default_close.
        assert_eq!(c.animation.close.kind, CurveKind::Spring);
    }

    #[test]
    fn partial_toml_fills_defaults() {
        let c: Config = toml::from_str("[window]\nwidth = 800\n").unwrap();
        assert_eq!(c.window.width, 800);
        assert_eq!(c.window.height, WindowConfig::default().height);
    }

    #[test]
    fn unknown_keys_are_rejected() {
        assert!(toml::from_str::<Config>("[window]\nwdith = 800\n").is_err());
    }

    #[test]
    fn desktop_defaults_on_and_parses() {
        let c = Config::default();
        assert!(c.desktop.enabled);
        let c: Config = toml::from_str("[desktop]\nenabled = false\n").unwrap();
        assert!(!c.desktop.enabled);
        assert_eq!(c.desktop.render_scale, DesktopConfig::default().render_scale);
    }

    #[test]
    fn accessibility_defaults_off_and_parses() {
        let c = Config::default();
        assert!(!c.accessibility.reduce_motion);
        assert!(!c.accessibility.reduce_transparency);
        let c: Config =
            toml::from_str("[accessibility]\nreduce_motion = true\nreduce_transparency = true\n")
                .unwrap();
        assert!(c.accessibility.reduce_motion);
        assert!(c.accessibility.reduce_transparency);
    }

    #[test]
    fn force_opaque_background_strips_alpha_only() {
        let mut t = ThemeConfig::default();
        t.force_opaque_background();
        assert_eq!(t.background, "#050709ff");
        assert_eq!(t.background_rgba()[3], 1.0);
        // A 6-digit colour is already opaque and stays untouched.
        t.background = "#112233".to_owned();
        t.force_opaque_background();
        assert_eq!(t.background, "#112233");
    }

    #[test]
    fn hex_colors_parse() {
        assert_eq!(parse_hex_rgba("#ff0000"), Some([1.0, 0.0, 0.0, 1.0]));
        assert_eq!(parse_hex_rgba("#00000000"), Some([0.0, 0.0, 0.0, 0.0]));
        assert_eq!(parse_hex_rgba("nope"), None);
    }
}
