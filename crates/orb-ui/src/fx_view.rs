//! An effect plugin's editor (task-351, docs/plugin.md section 14): one effect's section of the
//! panel (the PCF, the delay, the distortion or the compressor) as the modern skin draws it, on
//! the standalone's desk, under a menu bar with Help > About (and the plugin's options, as the
//! compressor's Options > Stereo Link).
//!
//! The window is resizable as the instrument's (task-351, the user's request of 2026-12-02):
//! the section is letterboxed in whatever size the window has, and a grip on its bottom right
//! corner (the instrument's, `embed::paint_grip`) asks for the exact fit of the scale the drag
//! gives ([`FxView::fit_size`]), at least [`FxView::min_size`]. The minimum is small (the user's
//! check of 2026-12-02: REAPER's FX window crops a view held larger than its own area, so a
//! minimum the host does not keep to puts the section off to the side and cuts it off); the
//! section is then drawn small, with less desk around it. While the size changes, the parts are
//! drawn from their textures at the old size until it settles ([`ResizeTrack`], the
//! instrument's), so a resize does not rasterize every part at every step.
//!
//! The section is the panel's own: its rows of `assets/ui/layout.tsv` moved to the origin
//! ([`section_table`]) make a skin of their own, drawn by the same renderer
//! ([`SvgSkin`]); the panel model ([`Panel`]) holds the controls' values, and the input is the
//! main window's controller ([`control_input`]), so a knob, a fader, a switch and an arrow
//! behave as on the instrument's panel. The caller (orb-plugin's editor) gives the values its
//! host parameters hold and sets the parameters the user changes.

use egui::{CursorIcon, Id, Rect, Sense, Ui, Vec2};

use crate::app::{ResizeTrack, View, flush_part_textures};
use crate::art::PartSet;
use crate::controller::{Aux, control_input};
use crate::embed::{Lit, MENU_H, corner_rect, paint_grip};
use crate::model::{Event, Panel};
use crate::skin::svg::SvgSkin;
use crate::skin::{Frame, Skin};

/// The effect sections: the layout's section names.
pub const SECTIONS: [&str; 4] = ["pcf", "delay", "dist", "comp"];

/// The desk left around the section, at least, in points.
pub const MARGIN: f32 = 16.0;

/// The smallest scale the grip asks for.
pub const MIN_SCALE: f32 = 0.5;
/// The window's smallest size, in points: the menu bar's items fit across it (the section, at
/// half the panel's size at least, under it).
pub const MIN_W: f32 = 120.0;
pub const MIN_H: f32 = 120.0;
/// The default size's floor: the About window (450 x 206 points of content in egui's frame and
/// title bar) fits under the menu bar.
pub const DEFAULT_MIN_W: f32 = 480.0;
pub const DEFAULT_MIN_H: f32 = 280.0;

/// The desk around the section in a window whose area under the menu bar is `area`: [`MARGIN`],
/// less in a small window (6% of its smaller side).
pub fn margin(area: Vec2) -> f32 {
    MARGIN.min(0.06 * area.x.min(area.y)).max(0.0)
}

/// An item of the Options menu: a switch the plugin keeps (a host parameter).
#[derive(Clone, Debug)]
pub struct FxOption {
    /// The id the caller knows it by.
    pub id: String,
    pub label: String,
    pub tooltip: String,
    pub on: bool,
}

/// The layout table of one section of the panel (`assets/ui/layout.tsv`): the header, a panel
/// row of the section's size and the section's rows (its background, its controls, its art
/// over them) moved so that the section's top left corner is the origin. `None` for a name
/// that is no section of the table.
pub fn section_table(table: &str, section: &str) -> Option<String> {
    let mut lines = table.lines();
    let header = lines.next()?;
    let rows: Vec<Vec<&str>> = lines
        .map(|l| l.split('\t').collect::<Vec<_>>())
        .filter(|r| r.len() >= 8 && r[1] == section)
        .collect();
    let bg = rows.iter().find(|r| r[2] == "bg")?;
    let num = |s: &str| s.parse::<f32>().ok();
    let (ox, oy, w, h) = (num(bg[4])?, num(bg[5])?, num(bg[6])?, num(bg[7])?);
    let mut out = format!("{header}\npanel\t-\tpanel\t-\t0\t0\t{w}\t{h}\n");
    for r in &rows {
        let mut r = r.clone();
        let x = format!("{}", num(r[4])? - ox);
        let y = format!("{}", num(r[5])? - oy);
        r[4] = &x;
        r[5] = &y;
        out.push_str(&r.join("\t"));
        out.push('\n');
    }
    Some(out)
}

/// One open editor of an effect plugin.
pub struct FxView {
    /// The plugin's name ("OpenRB-338 PCF"), the About window's.
    name: String,
    skin: SvgSkin,
    panel: Panel,
    about_open: bool,
    about_serial: u32,
    options: Vec<FxOption>,
    /// The grip's drag: the window's size and the section's scale when it began.
    drag_from: Option<(Vec2, f32)>,
    /// The size last asked for in this drag, and a size to ask for that the caller takes.
    asked: Option<Vec2>,
    resize: Option<Vec2>,
    /// The resize in progress (the parts drawn from their old textures until it settles).
    track: ResizeTrack,
}

impl FxView {
    /// The editor of the effect `section` ([`SECTIONS`]) of the plugin `name`.
    pub fn new(section: &str, name: &str) -> Result<Self, String> {
        let table = section_table(crate::layout::LAYOUT_TSV, section)
            .ok_or_else(|| format!("no section {section} in the layout"))?;
        let skin = SvgSkin::new(&table, PartSet::embedded().clone())?;
        Ok(FxView {
            name: name.to_string(),
            skin,
            panel: Panel::new(),
            about_open: false,
            about_serial: 0,
            options: Vec::new(),
            drag_from: None,
            asked: None,
            resize: None,
            track: ResizeTrack::default(),
        })
    }

    /// Adds a switch to the Options menu (the menu is shown when there is one).
    pub fn add_option(&mut self, id: &str, label: &str, tooltip: &str) {
        self.options.push(FxOption {
            id: id.into(),
            label: label.into(),
            tooltip: tooltip.into(),
            on: false,
        });
    }

    /// The Options menu's switches.
    pub fn options(&self) -> &[FxOption] {
        &self.options
    }

    /// The window's size (points) in which the section fits exactly at the scale `k` (at
    /// least [`MIN_SCALE`]): the section at `k` with [`MARGIN`] around it and the menu bar
    /// above, at least [`FxView::min_size`].
    pub fn fit_size(&self, k: f32) -> Vec2 {
        let s = self.section_size() * k.max(MIN_SCALE);
        let min = self.min_size();
        Vec2::new(
            (s.x + 2.0 * MARGIN).round().max(min.x),
            (s.y + 2.0 * MARGIN + MENU_H).round().max(min.y),
        )
    }

    /// The smallest window: [`MIN_W`] x [`MIN_H`].
    pub fn min_size(&self) -> Vec2 {
        Vec2::new(MIN_W, MIN_H)
    }

    /// The default window: the exact fit at the scale `k`, at least [`DEFAULT_MIN_W`] x
    /// [`DEFAULT_MIN_H`] (narrower sections are letterboxed in it).
    pub fn default_size(&self, k: f32) -> Vec2 {
        self.fit_size(k)
            .max(Vec2::new(DEFAULT_MIN_W, DEFAULT_MIN_H))
    }

    /// The size the grip asked for in the last frame, once: the caller asks the host for it
    /// (or resizes the window itself).
    pub fn take_resize(&mut self) -> Option<Vec2> {
        self.resize.take()
    }

    /// The section's size in panel pixels.
    pub fn section_size(&self) -> Vec2 {
        self.skin.layout().size
    }

    /// The controls' layout ids (the section's), in the layout's order.
    pub fn control_ids(&self) -> Vec<String> {
        self.skin
            .layout()
            .controls
            .iter()
            .map(|c| c.id.clone())
            .collect()
    }

    /// The section's rectangle on screen in a window of `content` (the menu bar on top, the
    /// section as large as fits with [`MARGIN`] of desk around it).
    pub fn view(&self, content: Rect, ppp: f32) -> View {
        let mut area = content;
        area.min.y += MENU_H;
        View::fit_size(area.shrink(margin(area.size())), ppp, self.section_size())
    }

    /// Whether the About window is open.
    pub fn about_is_open(&self) -> bool {
        self.about_open
    }

    /// Help > About.
    pub fn show_about(&mut self) {
        if !self.about_open {
            self.about_serial += 1;
        }
        self.about_open = true;
    }

    /// The panel model (for tests).
    pub fn panel(&self) -> &Panel {
        &self.panel
    }

    /// One frame: the menu bar, the desk and the section with the controls at `values` (layout
    /// id and value, what the host's parameters hold: a control being dragged keeps its
    /// position), the header's meter byte `meter` and, for the compressor, its gain byte `gr`.
    /// `knob_default` is a knob's value on a double click. Returns the controls the user
    /// changed in this frame, in order (layout id, value).
    pub fn show(
        &mut self,
        ui: &mut Ui,
        values: &[(&str, i32)],
        meter: u8,
        gr: u8,
        knob_default: &dyn Fn(&str) -> Option<u8>,
    ) -> Vec<(String, i32)> {
        let ctx = ui.ctx().clone();
        if ctx.options(|o| o.theme_preference) != egui::ThemePreference::Dark {
            ctx.set_theme(egui::ThemePreference::Dark);
        }
        for o in &mut self.options {
            if let Some(&(_, v)) = values.iter().find(|(id, _)| *id == o.id) {
                o.on = v != 0;
            }
        }
        let mut changed: Vec<(String, i32)> = Vec::new();
        egui::Panel::top("orb_fx_menu")
            .exact_size(MENU_H)
            .show(ui, |ui| {
                egui::MenuBar::new().ui(ui, |ui| {
                    if !self.options.is_empty() {
                        ui.menu_button("Options", |ui| {
                            for o in &mut self.options {
                                let r = ui.checkbox(&mut o.on, o.label.as_str());
                                if r.on_hover_text(o.tooltip.as_str()).changed() {
                                    changed.push((o.id.clone(), i32::from(o.on)));
                                }
                            }
                        });
                    }
                    ui.menu_button("Help", |ui| {
                        if ui.button(format!("About {}...", self.name)).clicked() {
                            self.show_about();
                            ui.close();
                        }
                    });
                });
            });
        let content = ctx.content_rect();
        let ppp = ctx.pixels_per_point();
        let view = self.view(content, ppp);
        let size = self.section_size();
        let mut avail = content;
        avail.min.y += MENU_H;
        crate::backdrop::paint_section(ui, avail, view.rect(0.0, 0.0, size.x, size.y));
        for &(id, v) in values {
            if !self.options.iter().any(|o| o.id == id) {
                self.panel.adopt(id, v);
            }
        }
        let section = self
            .skin
            .layout()
            .controls
            .first()
            .map(|c| c.section.clone());
        if let Some(s) = section {
            self.panel.meters.insert(format!("{s}.meter"), meter);
        }
        self.panel.gr_byte = gr;
        self.panel.held = None;
        let now = ui.input(|i| i.time);
        // the section's pixels per panel pixel: a change of it is a resize in progress
        let shown = view.rect(0.0, 0.0, size.x, size.y);
        self.track
            .frame(&ctx, shown.width() / size.x * ppp, now, false);
        let key_held = |_: &str| false;
        let aux = Aux {
            key_held: &key_held,
            knob_default,
        };
        let layout = self.skin.layout().clone();
        let mut pressed = vec![false; layout.controls.len()];
        // the About window takes the clicks under it
        if !self.about_open {
            for (n, c) in layout.controls.iter().enumerate() {
                pressed[n] = control_input(&mut self.panel, ui, &view, c, n, now, &aux).0;
            }
        }
        let lit = Lit::default();
        let hidden = |_: &str| false;
        let frame = Frame {
            panel: &self.panel,
            pressed: &pressed,
            now,
            lit: &lit,
            plugin: true,
            hidden: &hidden,
            logo_t: None,
            mod_name: "",
            splash: None,
        };
        self.skin.paint(ui, &view, &frame);
        self.resize_corner(ui, &view);
        if self.about_open {
            let id = crate::about::about_window_id(self.about_serial);
            let escape = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
            if escape || !crate::about::window(&ctx, id, &self.name, None) {
                self.about_open = false;
            }
        }
        // the parts the frame drew as placeholders, rasterized before the frame is shown
        flush_part_textures(&ctx);
        changed.extend(self.panel.events.drain(..).filter_map(|e| match e {
            Event::Set { id, value } => Some((id, value)),
            _ => None,
        }));
        changed
    }

    /// The grip on the section's bottom right corner (the instrument's, [`corner_rect`]): a
    /// drag scales the section by the larger of the drag's ratios across and down from where
    /// it began, and asks for that scale's exact fit ([`FxView::fit_size`]).
    fn resize_corner(&mut self, ui: &mut Ui, view: &View) {
        let win = ui.ctx().content_rect().size();
        let size = self.section_size();
        let shown = view.rect(0.0, 0.0, size.x, size.y);
        let r = corner_rect(shown);
        let resp = ui.interact(r, Id::unique("orb fx resize corner"), Sense::drag());
        let active = resp.hovered() || resp.dragged();
        if active {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeNwSe);
        }
        paint_grip(ui, r, active);
        if resp.dragged() {
            let k0 = shown.width() / size.x;
            let (_, k0) = *self.drag_from.get_or_insert((win, k0));
            if let Some(d) = resp.total_drag_delta() {
                let s0 = size * k0;
                let k = k0 * ((s0.x + d.x) / s0.x).max((s0.y + d.y) / s0.y);
                let want = self.fit_size(k);
                if (want - win).length() >= 1.0 && self.asked != Some(want) {
                    self.asked = Some(want);
                    self.resize = Some(want);
                }
            }
        } else {
            self.drag_from = None;
            self.asked = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each effect's section is a skin of its own at the origin: its background at 0,0 of the
    /// section's size, its controls inside it, every part in the embedded set.
    #[test]
    fn each_section_is_a_skin_of_its_own() {
        for s in SECTIONS {
            let v = FxView::new(s, "x").unwrap();
            let size = v.section_size();
            assert!(size.x > 50.0 && size.y > 50.0, "{s}: {size:?}");
            let l = v.skin.layout();
            assert!(!l.controls.is_empty(), "{s}");
            for c in &l.controls {
                assert_eq!(c.section, s);
                assert!(c.x >= 0.0 && c.y >= 0.0, "{}", c.id);
                assert!(
                    c.x + c.w <= size.x + 0.5 && c.y + c.h <= size.y + 0.5,
                    "{}",
                    c.id
                );
                assert!(v.skin.parts().part(&c.part).is_some() || c.kind != "toggle");
            }
        }
        assert!(section_table(crate::layout::LAYOUT_TSV, "nope").is_none());
    }
}
