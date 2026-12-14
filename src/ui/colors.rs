//! The custom theme section in Settings. Only explicit edits go into settings.
use crate::app::App;
use crate::model::Action;
use crate::theme::layout::{Layout, Tone};
use crate::theme::{self, Icon, Palette};
use egui::{Align, Frame, Margin, Stroke, Ui, vec2};

fn name(area: Layout) -> &'static str {
    match area {
        Layout::Sidebar => "Library sidebar",
        Layout::Player => "Player bar",
        Layout::Home => "Home",
        Layout::Search => "Search",
        Layout::Library => "Library pages",
        Layout::Playlist => "Playlists",
        Layout::Album => "Albums",
        Layout::Artist => "Artists",
        Layout::Shows => "Podcast shows",
        Layout::Radio => "Radio",
        Layout::Queue => "Queue",
        Layout::Lyrics => "Lyrics panel",
        Layout::Fullscreen => "Fullscreen lyrics",
        Layout::Friends => "Friends",
        Layout::Settings => "Settings",
    }
}

fn tones(area: Layout) -> &'static [(Tone, &'static str)] {
    use Tone::*;
    match area {
        Layout::Fullscreen => &[
            (Background, "Backdrop"),
            (Accent, "Current line"),
            (Detail, "Other lines"),
            (Text, "Song title"),
            (Secondary, "Artist"),
        ],
        Layout::Player => &[
            (Background, "Background"),
            (Accent, "Accent"),
            (Text, "Text and controls"),
            (Secondary, "Secondary text"),
            (Detail, "Muted text"),
            (Divider, "Dividers"),
        ],
        _ => &[
            (Background, "Background"),
            (Accent, "Accent"),
            (Text, "Text"),
            (Secondary, "Secondary text"),
            (Surface, "Surfaces"),
            (Hover, "Hover"),
            (Selection, "Selected items"),
            (Divider, "Dividers"),
            (Detail, "Muted text"),
            (OnAccent, "Text on accent"),
        ],
    }
}

pub fn matches(needle: &str) -> bool {
    "custom theme colors colours picker layouts palette hex transparency transparent opacity"
        .contains(needle)
        || Layout::ALL.iter().any(|&area| {
            name(area).to_lowercase().contains(needle)
                || tones(area)
                    .iter()
                    .any(|(_, label)| label.to_lowercase().contains(needle))
        })
}

pub fn editor(app: &mut App, ui: &mut Ui) {
    let id = egui::Id::unique("layout-colour-editor");
    let mut area = ui
        .data(|d| d.get_temp::<Layout>(id))
        .unwrap_or(Layout::Sidebar);
    let palette = app.palette;
    let colors = &app.settings.layout_colors;
    let transparency = &app.settings.layout_transparency;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        theme::text(ui, "Layout", theme::semibold(14.0), palette.text);
        egui::ComboBox::from_id_salt("custom-theme-layout")
            .selected_text(name(area))
            .width(ui.available_width().min(205.0))
            .height(360.0)
            .show_ui(ui, |ui| {
                for &candidate in Layout::ALL {
                    ui.selectable_value(&mut area, candidate, name(candidate));
                }
            });
        if (colors.customized(area) || transparency.get(area).is_some())
            && theme::soft_button(ui, &palette, Some(Icon::Refresh), "Reset layout", false)
                .clicked()
        {
            app.actions.push(Action::ResetLayoutColors(area));
        }
    });
    ui.data_mut(|d| d.insert_temp(id, area));
    ui.add_space(3.0);
    ui.label(
        egui::RichText::new(
            "Choose a swatch or enter a hex code. Changes save automatically for this layout.",
        )
        .font(theme::regular(13.0))
        .color(palette.secondary),
    );
    ui.add_space(8.0);

    // Settings itself can be customised. Base every preview on the original
    // palette, never on an override belonging to a different layout.
    let base = app
        .settings
        .cached_palette(palette.dark)
        .unwrap_or_else(|| {
            if palette.dark {
                Palette::dark()
            } else {
                Palette::light()
            }
        });
    let resolved = colors.resolve(area, base);
    let inherited =
        if !area.panel() && area != Layout::Fullscreen && app.settings.wallpaper.is_some() {
            app.settings.wallpaper_opacity.min(100)
        } else {
            0
        };
    let mut percent = transparency.get(area).unwrap_or(inherited);
    preview(ui, area, resolved, percent);
    ui.add_space(8.0);
    ui.push_id(("transparency", area), |ui| {
        ui.horizontal_wrapped(|ui| {
            theme::text(ui, "Transparency", theme::medium(14.0), palette.text);
            ui.spacing_mut().slider_width = (ui.available_width() - 108.0).clamp(88.0, 240.0);
            if super::settings::setting_slider(
                ui,
                &palette,
                &mut percent,
                0..=100,
                |slider| slider.step_by(1.0),
                |value| value.suffix("%"),
            )
            .changed()
            {
                app.actions
                    .push(Action::SetLayoutTransparency(area, Some(percent)));
            }
            if transparency.get(area).is_some()
                && theme::icon_button(
                    ui,
                    Icon::Refresh,
                    14.0,
                    palette.secondary,
                    palette.text,
                    "Reset transparency",
                )
                .clicked()
            {
                app.actions.push(Action::SetLayoutTransparency(area, None));
            }
        });
    });
    theme::subtle(
        ui,
        &palette,
        "Higher values reveal more of the backdrop. Text and controls stay solid.",
    );
    ui.add_space(10.0);
    let cols = if ui.available_width() >= 640.0 {
        3
    } else if ui.available_width() >= 416.0 {
        2
    } else {
        1
    };
    for row in tones(area).chunks(cols) {
        ui.columns(cols, |columns| {
            for (ui, &(tone, label)) in columns.iter_mut().zip(row) {
                ui.push_id((area, tone), |ui| {
                    theme::text(ui, label, theme::medium(13.0), palette.text);
                    ui.horizontal(|ui| {
                        let mut current = tone.value(area, resolved);
                        let width = (ui.available_width() - 36.0).max(96.0);
                        let picker = ui
                            .allocate_ui(vec2(width, 30.0), |ui| {
                                ui.add(
                                    fastframe_ui::ColorPicker::new(&mut current)
                                        .id_salt((area, tone))
                                        .field()
                                        .label(label)
                                        .no_alpha(),
                                )
                            })
                            .inner;
                        if picker.changed() {
                            app.actions
                                .push(Action::SetLayoutColor(area, tone, Some(current)));
                        }
                        if colors.has(area, tone)
                            && theme::icon_button(
                                ui,
                                Icon::Refresh,
                                14.0,
                                palette.secondary,
                                palette.text,
                                &format!("Reset {}", label.to_lowercase()),
                            )
                            .clicked()
                        {
                            app.actions.push(Action::SetLayoutColor(area, tone, None));
                        }
                    });
                });
            }
        });
        ui.add_space(6.0);
    }
    ui.add_space(4.0);
}

fn preview(ui: &mut Ui, area: Layout, p: Palette, percent: u8) {
    let background = Tone::Background.value(area, p);
    Frame::new()
        .fill(background.gamma_multiply(f32::from(100 - percent) / 100.0))
        .stroke(Stroke::new(1.0, p.outline))
        .corner_radius(10)
        .inner_margin(Margin::symmetric(16, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                let (art, _) = ui.allocate_exact_size(vec2(48.0, 48.0), egui::Sense::hover());
                ui.painter().rect_filled(art, 10, p.accent);
                for (i, height) in [9.0, 18.0, 27.0, 15.0, 8.0].iter().enumerate() {
                    let center = art.center() + vec2((i as f32 - 2.0) * 5.5, 0.0);
                    ui.painter().rect_filled(
                        egui::Rect::from_center_size(center, vec2(3.0, *height)),
                        2,
                        p.on_accent,
                    );
                }
                let width = ui.available_width();
                ui.allocate_ui(
                    vec2(if width > 340.0 { width * 0.55 } else { width }, 44.0),
                    |ui| {
                        ui.with_layout(egui::Layout::top_down(Align::Min), |ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            theme::text(ui, name(area), theme::bold(17.0), p.text);
                            theme::text(ui, "Live preview", theme::regular(13.0), p.secondary);
                        });
                    },
                );
                if width > 340.0 {
                    if area == Layout::Fullscreen {
                        ui.vertical(|ui| {
                            theme::text(ui, "Current line", theme::bold(16.0), p.accent);
                            theme::text(ui, "Next line", theme::medium(13.0), p.dim);
                        });
                    } else {
                        let (space, _) = ui.allocate_exact_size(
                            vec2(ui.available_width(), 48.0),
                            egui::Sense::hover(),
                        );
                        let bar = egui::Rect::from_center_size(
                            space.center(),
                            vec2(space.width() - 12.0, 5.0),
                        );
                        let played = bar.with_max_x(bar.left() + bar.width() * 0.58);
                        ui.painter().rect_filled(bar, 3, p.surface_active);
                        ui.painter().rect_filled(played, 3, p.accent);
                        ui.painter()
                            .circle_filled(played.right_center(), 6.0, p.accent);
                    }
                }
            });
        });
}
