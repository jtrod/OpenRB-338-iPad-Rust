//! ReBirth 1.x's panel in the classic skin (task-368, docs/ui_spec.md section 27): a mod whose
//! INFO name starts with "(1.x)" is drawn with 1.x's layout (`assets/ui/classic_1x.tsv`, read
//! from ReBirth 1.5's exe), every other kit with 2.0's.
//! - The 1.x table is 2.0's less the 909, the compressor, the shuffle, the distortion's SHAPE and
//!   the fourth row, with only the places the 1.5 exe gives differently changed.
//! - 1.5's sequence views cut a frame at the control's cell, whatever the bitmap's size.
//! - A 2.0 mod of the same files keeps 2.0's panel.
//!
//! Everything uses the embedded standard mod repacked under another name; the user's 1.x mods
//! are composed by `classic.rs`'s gated `every_thirdparty_mod_composes`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use eframe::egui::{Color32, pos2};
use orb_cli::mods::Kit;
use orb_ui::model::Panel;
use orb_ui::skin::Skin;
use orb_ui::skin::bitmaps::Op;
use orb_ui::skin::classic::{CLASSIC_1X_TSV, CLASSIC_TSV, ClassicSkin, is_1x};
use orb_ui::skin::table;

/// The embedded standard mod repacked with the INFO name `name`.
fn repacked(dir: &Path, name: &str) -> PathBuf {
    let r = rbm::Rbm::parse(rbm::standard::EMBEDDED.to_vec()).unwrap();
    let t = rbm::KeyTable::embedded(&r).unwrap();
    let mut u = rbm::pack::unpack(&r, &t).unwrap();
    u.manifest.info.name = name.into();
    let bytes = rbm::pack::pack(&u.manifest, &u.files).unwrap();
    let path = dir.join(format!("{name}.rbm"));
    std::fs::write(&path, bytes).unwrap();
    path
}

fn rows(tsv: &str) -> HashMap<String, table::Ctl> {
    table::parse(tsv)
        .unwrap()
        .into_iter()
        .map(|c| (format!("{}/{}", c.id, c.kind), c))
        .collect()
}

#[test]
fn the_prefix_names_a_1x_mod() {
    assert!(is_1x("(1.x) Alien Birth"));
    assert!(is_1x("(1.x) Standard ReBirth"));
    assert!(!is_1x("Standard ReBirth"));
    assert!(!is_1x(" (1.x) X"));
    assert!(!is_1x("(1.X) X"));
}

/// The 1.x table has 2.0's rows less what 1.x lacks; a row both have is at 2.0's place unless
/// the 1.5 exe places it elsewhere (docs/ui_spec.md section 27).
#[test]
fn the_1x_table_is_2_0s_less_what_1x_lacks() {
    let two = rows(CLASSIC_TSV);
    let one = rows(CLASSIC_1X_TSV);
    let lacks = |id: &str| {
        let sec = id.split('.').next().unwrap();
        matches!(sec, "tr909" | "comp" | "mixer4" | "pattern4")
            || id.ends_with(".shuffle")
            || id.ends_with(".comp")
            || id == "dist.shape"
    };
    for (k, c) in &two {
        assert_eq!(one.contains_key(k), !lacks(&c.id), "{k}");
    }
    assert!(one.keys().all(|k| two.contains_key(k)), "a row 2.0 has not");
    let moved = [
        "panel",
        "wood_left.bg",
        "wood_right.bg",
        "master.bg",
        "pcf.bg",
        "delay.bg",
        "dist.bg",
    ];
    let mut changed: Vec<&str> = one
        .iter()
        .filter(|(k, c)| {
            let t = &two[*k];
            (c.x, c.y, c.w, c.h) != (t.x, t.y, t.w, t.h)
        })
        .map(|(_, c)| c.id.as_str())
        .collect();
    changed.sort_unstable();
    for id in &changed {
        let sec = id.split('.').next().unwrap();
        let expected = moved.contains(id)
            || matches!(sec, "pcf" | "delay" | "dist")
            || id.starts_with("transport.")
                && (id.ends_with("_led")
                    || ["play", "stop", "rewind", "ff", "record", "loop"]
                        .iter()
                        .any(|b| *id == format!("transport.{b}")))
            || id.starts_with("pattern") && id.contains(".steps")
            || id.starts_with("mixer")
                && (id.ends_with(".dist") || id.ends_with(".pcf") || id.ends_with(".delay"))
            || *id == "tr808.strip";
        assert!(expected, "{id} moved");
    }
    // the 303s, the 808's controls, the pattern grids, the master's meters and fader and the
    // mixer's level, pan, mute and meter are at 2.0's places
    for id in [
        "tb303_1.tune",
        "tr808.selector",
        "pattern3.grid",
        "master.fader",
        "mixer3.level",
    ] {
        assert!(!changed.contains(&id), "{id}");
    }
}

/// The places read in the 1.5 exe (REBIRTH sub_40A0B0 and the sections' layout methods).
#[test]
fn the_1x_places_are_the_1_5_exes() {
    let one = rows(CLASSIC_1X_TSV);
    let at = |k: &str| {
        let c = &one[k];
        (c.x, c.y, c.w, c.h)
    };
    assert_eq!(at("panel/panel"), (0.0, 0.0, 624.0, 395.0));
    assert_eq!(at("wood_right.bg/bg"), (608.0, 0.0, 16.0, 395.0));
    assert_eq!(at("master.bg/bg"), (526.0, 50.0, 82.0, 83.0));
    assert_eq!(at("pcf.bg/bg"), (526.0, 133.0, 82.0, 104.0));
    assert_eq!(at("delay.bg/bg"), (526.0, 237.0, 82.0, 93.0));
    assert_eq!(at("dist.bg/bg"), (526.0, 330.0, 82.0, 65.0));
    assert_eq!(at("transport.midi_led/led"), (19.0, 10.0, 11.0, 11.0));
    assert_eq!(at("transport.sync_led/bg"), (19.0, 31.0, 11.0, 11.0));
    assert_eq!(at("pcf.freq/fader"), (530.0, 184.0, 16.0, 43.0));
    assert_eq!(at("pcf.dec/fader"), (587.0, 184.0, 16.0, 43.0));
    assert_eq!(at("pcf.pattern/display"), (536.0, 155.0, 18.0, 16.0));
    assert_eq!(at("delay.feedback/knob"), (579.0, 295.0, 18.0, 19.0));
    assert_eq!(at("dist.amount/knob"), (557.0, 357.0, 18.0, 19.0));
    assert_eq!(at("mixer2.pcf/radio"), (498.0, 209.0, 24.0, 11.0));
    assert_eq!(at("pattern3.steps/display"), (52.0, 374.0, 19.0, 16.0));
    assert_eq!(at("tr808.strip/strip"), (106.0, 371.0, 256.0, 24.0));
    // the PCF's faders: 43 high, so a travel of 32
    let f = one["pcf.q/fader"].fader();
    assert_eq!((f.track, f.handle), (43, 11));
}

/// A mod named "(1.x) ..." gets 1.x's panel, the same files under a 2.0 name keep 2.0's; the
/// bitmaps are the mod's, unscaled.
#[test]
fn a_1x_mod_is_drawn_with_1xs_panel() {
    let dir = tempfile::tempdir().unwrap();
    let one = ClassicSkin::of_kit(&Kit::Mod(repacked(dir.path(), "(1.x) Test")));
    let two = ClassicSkin::of_kit(&Kit::Mod(repacked(dir.path(), "Test")));
    assert!(one.is_1x());
    assert!(!two.is_1x());
    assert_eq!(one.layout().size, eframe::egui::vec2(624.0, 395.0));
    assert_eq!(two.layout().size, eframe::egui::vec2(624.0, 510.0));
    assert_eq!(one.bitmaps().name.as_deref(), Some("(1.x) Test"));
    for id in [12061, 12062, 12507] {
        assert_eq!(
            one.bitmaps().get(id).unwrap().size,
            two.bitmaps().get(id).unwrap().size
        );
    }
    let p = Panel::new();
    let img = one.compose_panel(&p, 0.0);
    assert_eq!(img.size, [624, 395]);
    // the right wood is drawn to the panel's bottom
    assert_ne!(img.pixels[394 * 624 + 615], Color32::BLACK);
    // the 2.0 panel is the built-in one's, unchanged
    assert!(
        two.compose_panel(&p, 0.0).pixels == ClassicSkin::builtin().compose_panel(&p, 0.0).pixels
    );
    // the built-in kit and a mod that is no recrypted mod keep 2.0's panel
    assert!(!ClassicSkin::of_kit(&Kit::Standard).is_1x());
    let junk = dir.path().join("(1.x) junk.rbm");
    std::fs::write(&junk, b"nope").unwrap();
    assert!(!ClassicSkin::of_kit(&Kit::Mod(junk)).is_1x());
}

/// What 1.x lacks is not drawn and takes no clicks: the controls' state stays in the model.
#[test]
fn what_1x_lacks_has_no_place() {
    let dir = tempfile::tempdir().unwrap();
    let skin = ClassicSkin::of_kit(&Kit::Mod(repacked(dir.path(), "(1.x) Test")));
    let l = skin.layout();
    for id in [
        "tr909.bd_level",
        "comp.on",
        "mixer4.level",
        "mixer1.comp",
        "master.comp",
        "transport.shuffle",
        "pattern1.shuffle",
        "dist.shape",
        "pattern4.on",
    ] {
        assert!(l.control(id).is_none(), "{id}");
    }
    assert!(l.selects.iter().all(|s| s.section == "tr808"));
    assert!(l.strips.iter().all(|s| s.section == "tr808"));
    assert_eq!(l.rows.len(), 3);
    // nothing is under 2.0's SHAPE knob, and the AMOUNT knob is where 1.5 puts it
    let under = |x: f32, y: f32| l.controls.iter().find(|c| c.contains(pos2(x, y)));
    assert!(under(588.0, 389.0).is_none());
    assert_eq!(
        under(566.0, 366.0).map(|c| c.id.as_str()),
        Some("dist.amount")
    );
    // the model keeps the 909 and the compressor whatever the skin shows
    let mut p = Panel::new();
    p.set_knob("tr909.bd_level", 123);
    let ops = skin.compose_panel(&p, 0.0);
    assert_eq!(p.knob("tr909.bd_level"), 123);
    assert_eq!(ops.size, [624, 395]);
}

/// 1.5's sequence views (`PICT_SEQ_CONTROL` draw `sub_426F90`, `sub_429B60`, `sub_429C00`): the
/// frame k of a horizontal strip starts at `k * (w + 1)` and of a vertical one at
/// `k * (h + 16)`, and is drawn `w` x `h`, whatever the bitmap's size; 2.0's cell is the
/// bitmap's size over the frame count.
#[test]
fn fixed_cells_are_the_controls() {
    let knob = Op {
        fixed: true,
        ..Op::h(12507, 54, 3, 0, 0, 30, 30)
    };
    // a 1705 x 30 strip of 54 frames: 2.0 cuts cells of 31 (1706 / 54), 1.5 cells of 31 too
    assert_eq!(knob.source([1705, 30]), (93, 0));
    // a 1760 x 34 strip: 2.0 cuts cells of 32, 1.5 keeps 31, and draws 30 x 30
    assert_eq!(knob.source([1760, 34]), (93, 0));
    assert_eq!(knob.size([1760, 34]), (30, 30));
    let two = Op::h(12507, 54, 3, 0, 0, 30, 30);
    assert_eq!(two.source([1760, 34]), (96, 0));
    assert_eq!(two.size([1760, 34]), (31, 34));
    let meter = Op {
        fixed: true,
        ..Op::v(12557, 11, 2, 0, 0, 15, 56)
    };
    // a 15 x 776 meter strip: 2.0's cell 70, 1.5's 72
    assert_eq!(meter.source([15, 776]), (0, 144));
    assert_eq!(
        Op::v(12557, 11, 2, 0, 0, 15, 56).source([15, 776]),
        (0, 140)
    );
}

/// The 1.x table marks 1.5's sequence views, switches and displays `fixed=1`, and nothing of
/// 2.0's table.
#[test]
fn the_1x_tables_sequence_views_are_fixed() {
    for c in table::parse(CLASSIC_1X_TSV).unwrap() {
        let seq = matches!(
            c.kind.as_str(),
            "knob" | "meter" | "display" | "vswitch" | "steps" | "pick"
        ) || c.part == "12041";
        assert_eq!(c.param("fixed") == Some("1"), seq, "{}", c.id);
    }
    assert!(
        table::parse(CLASSIC_TSV)
            .unwrap()
            .iter()
            .all(|c| c.param("fixed").is_none())
    );
}

/// The crossfade between View > Modern and Classic with a 1.x mod (the user's review of
/// task-368): the panels differ in size, so each view fades whole, desk included. The classic
/// view's desk, a mesh over the whole window, is drawn at the fade's opacity on top of the
/// modern view's; at the ends there is one view. A 2.0 kit's fade stays the panel's overlay.
#[test]
fn a_1x_fade_fades_the_whole_window() {
    use eframe::egui::{self, Event, Modifiers, RawInput, Rect, Shape, Vec2};
    use orb_ui::layout::{PANEL_H, PANEL_W};
    use orb_ui::menu::Cmd;
    use orb_ui::settings::{Settings, Theme};

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("ui.toml");
    let ctx = egui::Context::default();
    egui_extras::install_image_loaders(&ctx);
    let mut app = orb_ui::app::App::new(Panel::new(), None);
    app.settings = Settings::load_from(&file);
    app.doc.kit = Kit::Mod(repacked(dir.path(), "(1.x) Test"));
    let mut time = 0.0;
    // one frame; the number of partly transparent meshes that cover the whole window
    let mut frame = |app: &mut orb_ui::app::App| -> usize {
        time += 0.016;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(PANEL_W, PANEL_H),
            )),
            time: Some(time),
            events: vec![Event::ModifiersChanged(Modifiers::NONE)],
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| app.show(ui));
        out.textures_delta.clear();
        out.shapes
            .iter()
            .filter(|s| match &s.shape {
                Shape::Mesh(m) => {
                    let pts: Vec<_> = m.vertices.iter().map(|v| v.pos).collect();
                    let r = Rect::from_points(&pts);
                    r.width() >= PANEL_W - 1.0
                        && r.height() > PANEL_H / 2.0
                        && m.vertices
                            .iter()
                            .any(|v| v.color.a() > 0 && v.color.a() < 250)
                }
                _ => false,
            })
            .count()
    };
    frame(&mut app);
    for to in [Theme::Classic, Theme::Modern] {
        app.command(Cmd::SetTheme(to));
        let mut seen = 0;
        for _ in 0..200 {
            let faded = frame(&mut app);
            match app.fading() {
                Some(a) => {
                    assert!(app.fade_whole_views());
                    if a > 0.05 && a < 0.95 {
                        assert!(faded > 0, "the classic view's desk fades at {a}");
                        seen += 1;
                    }
                }
                None => break,
            }
        }
        assert!(seen > 3, "{to:?}");
        assert_eq!(app.fading(), None);
        assert!(!app.fade_whole_views());
    }
    // a 2.0 kit: the panels have one size and the fade is the panel's overlay, as before
    app.doc.kit = Kit::Standard;
    app.command(Cmd::SetTheme(Theme::Classic));
    frame(&mut app);
    frame(&mut app);
    assert!(app.fading().is_some());
    assert_eq!(app.skin().layout().size.y, 510.0);
    assert!(!app.fade_whole_views());
    for _ in 0..200 {
        frame(&mut app);
        if app.fading().is_none() {
            break;
        }
    }
    // in Classic, a mod change between a 2.0 and a 1.x mod switches at once, as between two
    // 2.0 mods: no fade, the new panel from the next frame (task-376)
    for (kit, h) in [
        (Kit::Mod(repacked(dir.path(), "(1.x) Test")), 395.0),
        (Kit::Standard, 510.0),
        (Kit::Mod(repacked(dir.path(), "(1.x) Test")), 395.0),
        (Kit::Mod(repacked(dir.path(), "Test")), 510.0),
    ] {
        app.doc.kit = kit;
        frame(&mut app);
        assert_eq!(app.skin().layout().size.y, h);
        assert_eq!(app.fading(), None);
        assert!(!app.fade_whole_views());
    }
}
