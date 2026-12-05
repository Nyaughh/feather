//! Each eligible widget reports its actual egui response. Resolve once per
//! pass so a click supersedes a simultaneous hover and a dismissal wins both.
use crate::sound::Cue;
use eframe::egui::{Context, Id, Response};

#[derive(Clone, Default)]
struct State {
    previous: Option<Id>,
    hovered: Option<Id>,
    action: Option<Cue>,
}

fn key() -> Id {
    Id::unique("theme_ui_cues")
}

pub fn begin(ctx: &Context, enabled: bool) {
    ctx.data_mut(|d| {
        if enabled {
            let state = d
                .get_temp_mut_or_default::<Option<State>>(key())
                .get_or_insert_with(State::default);
            state.hovered = None;
            state.action = None;
        } else {
            d.remove::<Option<State>>(key());
        }
    });
}

pub fn widget(response: &Response) {
    let hovered = response.hovered();
    let clicked = response.clicked();
    if !response.enabled() || !(hovered || clicked) {
        return;
    }
    response.ctx.data_mut(|d| {
        if let Some(state) = d.get_temp_mut_or_default::<Option<State>>(key()).as_mut() {
            if hovered {
                state.hovered = Some(response.id);
            }
            if clicked && state.action.is_none() {
                state.action = Some(Cue::Activate);
            }
        }
    });
}

pub fn action(ctx: &Context, cue: Cue) {
    ctx.data_mut(|d| {
        if let Some(state) = d.get_temp_mut_or_default::<Option<State>>(key()).as_mut() {
            state.action = Some(cue);
        }
    });
}

pub fn finish(ctx: &Context) -> Option<Cue> {
    ctx.data_mut(|d| {
        let state = d.get_temp_mut_or_default::<Option<State>>(key()).as_mut()?;
        let entered = state.hovered.is_some() && state.previous != state.hovered;
        state.previous = state.hovered;
        state.action.take().or(entered.then_some(Cue::Hover))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::widgets::command_item;
    use eframe::egui::{self, Event, Modifiers, PointerButton, pos2};

    fn press(pos: egui::Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn reports_only_new_enabled_rows_and_activations() {
        let ctx = Context::default();
        crate::theme::install_fonts(&ctx);
        let mut row = egui::Pos2::ZERO;
        let mut disabled = row;
        let mut frame = |events, enabled| {
            let mut event = None;
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                begin(&ctx, enabled);
                row = ui.next_widget_position() + egui::vec2(12.0, 12.0);
                command_item(ui, "Open", None, true, "");
                disabled = ui.next_widget_position() + egui::vec2(12.0, 12.0);
                command_item(ui, "Save", None, false, "");
                event = finish(&ctx);
            });
            output.textures_delta.clear();
            (event, row, disabled)
        };
        let (_, row, disabled) = frame(vec![], true);
        assert_eq!(
            frame(vec![Event::PointerMoved(row)], true).0,
            Some(Cue::Hover)
        );
        assert_eq!(frame(vec![], true).0, None);
        assert_eq!(frame(vec![press(row, true)], true).0, None);
        assert_eq!(frame(vec![press(row, false)], true).0, Some(Cue::Activate));
        assert_eq!(frame(vec![Event::PointerMoved(disabled)], true).0, None);
        assert_eq!(frame(vec![Event::Text("abc".into())], true).0, None);
        assert_eq!(
            frame(vec![Event::PointerMoved(row)], true).0,
            Some(Cue::Hover)
        );
        assert_eq!(
            frame(vec![press(row, true), press(row, false)], false).0,
            None
        );
    }

    // Exercises the real window layout and popup handling in memory. Run
    // with a scratch FEATHER_DATA_DIR; snapshots are optional.
    #[test]
    #[ignore]
    fn persona_home_and_file_menu_render() {
        use crate::{
            app::{App, Startup},
            offscreen::Renderer,
            paths, theme, theme_files,
        };
        assert!(std::env::var_os(paths::DATA_DIR_VAR).is_some());
        let ctx = Context::default();
        let mut app = App::new(
            &eframe::CreationContext::_new_kittest(ctx.clone()),
            Startup {
                target: None,
                new_window: true,
                user_launch: false,
                error: None,
                owns_window_state: false,
            },
        );
        app.settings.auto_update = false;
        app.settings.theme_name = theme_files::BUNDLED_ID.into();
        app.settings.recent = ["Projects/Moonlight", "Projects/Harbour"]
            .map(Into::into)
            .into();
        let mut renderer = Renderer::default();
        let mut draw = |events| {
            let mut cue = None;
            let mut first_recent = None;
            let shot = renderer.frame_with(&ctx, 800, 560, egui::Color32::BLACK, events, |ui| {
                theme::apply(&ctx, &app.settings, &app.themes);
                app.backdrop
                    .prepare(&ctx, app.themes.find(&app.settings.theme_name), false);
                begin(&ctx, true);
                crate::ui::root(&mut app, ui, &mut Vec::new());
                cue = finish(&ctx);
                app.backdrop.back_text(&ctx, ui.layer_id());
                first_recent = ctx.graphics(|g| {
                    g.get(ui.layer_id())?.all_entries().find_map(|entry| {
                        if let egui::Shape::Text(text) = &entry.shape
                            && text.galley.text() == "MOONLIGHT"
                        {
                            Some(text.pos + text.galley.size() / 2.0)
                        } else {
                            None
                        }
                    })
                });
            });
            (cue, first_recent, shot)
        };
        draw(vec![]);
        let (_, first, _) = draw(vec![]);
        let first = first.expect("recent folder label");
        let (cue, after, home) = draw(vec![Event::PointerMoved(first)]);
        assert_eq!(cue, Some(Cue::Hover));
        assert_eq!(after, Some(first));
        home.snapshot("persona-home-hover");
        let fill = [0x00, 0x00, 0xc6];
        assert!(home.pixels.iter().filter(|p| **p == fill).count() > 6000);
        assert_eq!(draw(vec![]).0, None);

        let file = ctx.read_response(Id::unique("file_menu")).unwrap().rect;
        let pos = file.center();
        draw(vec![Event::PointerMoved(pos)]);
        draw(vec![press(pos, true)]);
        assert_eq!(draw(vec![press(pos, false)]).0, Some(Cue::Activate));
        let row = pos2(file.left() + 70.0, file.bottom() + 24.0);
        for _ in 0..12 {
            draw(vec![Event::PointerMoved(row)]);
        }
        let (_, _, menu) = draw(vec![]);
        menu.snapshot("persona-file-hover");
        // The full-width bar remains visible on either side of the lettering.
        let y = (file.bottom() + 28.0) as usize;
        assert_eq!(menu.at(file.left() as usize + 9, y), fill);
        assert_eq!(menu.at(file.left() as usize + 245, y), fill);
        let escape = || Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        assert_eq!(draw(vec![escape()]).0, Some(Cue::Back));
        assert_eq!(draw(vec![escape()]).0, None);
    }
}
