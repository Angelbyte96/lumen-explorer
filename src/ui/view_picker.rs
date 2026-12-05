//! The view button at the right of the status bar: the
//! view's icon, name and percent; a click opens a panel above it with the
//! six views beside a vertical slider.

use eframe::egui::{self, Color32, Rect, Stroke, pos2, vec2};

use crate::i18n::tr;
use crate::ui::view_size::{Layout, STOPS, ViewSize, shown};

/// The slider's rail, bottom (0%) to top (100%), in points.
const RAIL: f32 = 230.0;
/// Room for the names left of the slider.
const NAMES: f32 = 150.0;
/// Room for the knob right of the names.
const KNOB_ZONE: f32 = 32.0;
const KNOB_RADIUS: f32 = 9.0;

fn popup_id() -> egui::Id {
    egui::Id::new("lumen_view_picker")
}

fn panel_rect_id() -> egui::Id {
    popup_id().with("rect")
}

/// Draws the button: icon, name and percent, left to right. The panel opens
/// on hover or click and closes once the pointer leaves the button and the
/// panel (not while the knob is held), or on a click outside. Returns the
/// position picked this frame.
pub fn show(ui: &mut egui::Ui, size: ViewSize) -> Option<ViewSize> {
    let mut picked = None;
    let ctx = ui.ctx().clone();
    let icon_side = ui.text_style_height(&egui::TextStyle::Body);
    let (icon_rect, icon) = ui.allocate_exact_size(vec2(icon_side, icon_side), egui::Sense::click());
    paint_icon(ui.painter(), icon_rect, size.layout(), ui.visuals().text_color());
    let name = ui.add(egui::Button::new(shown(size.name())).frame(false)).on_hover_text(tr!("View (Ctrl+wheel)"));
    let percent = percent_box(ui, size);
    let anchor = name.rect.union(icon.rect).union(percent.rect);
    let open = egui::Popup::is_id_open(&ctx, popup_id());
    let over_anchor = name.hovered() || icon.hovered() || percent.hovered();
    if !open && (over_anchor || name.clicked() || icon.clicked() || percent.clicked()) {
        egui::Popup::open_id(&ctx, popup_id());
    } else if open && !over_anchor {
        // The panel and the gap up to it, from the last frame.
        let panel = ctx.data(|d| d.get_temp::<Rect>(panel_rect_id())).map_or(anchor, |p| p.union(anchor));
        let pointer = ctx.input(|i| i.pointer.latest_pos());
        let held = ctx.input(|i| i.pointer.any_down());
        if !held && pointer.is_none_or(|p| !panel.expand(4.0).contains(p)) {
            egui::Popup::close_id(&ctx, popup_id());
        }
    }
    let shown = egui::Popup::new(popup_id(), ctx.clone(), anchor, ui.layer_id())
        .open_memory(None)
        .align(egui::RectAlign::TOP_END)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| picked = panel(ui, size));
    match shown {
        Some(inner) => {
            ctx.data_mut(|d| d.insert_temp(panel_rect_id(), inner.response.rect));
        }
        None => {
            ctx.data_mut(|d| d.remove::<Rect>(panel_rect_id()));
        }
    }
    picked
}

/// "0%" in a small box whose lit part (`lit_fill`) grows with the slider;
/// the digits in the strong colour read on both parts.
fn percent_box(ui: &mut egui::Ui, size: ViewSize) -> egui::Response {
    let text = format!("{}%", size.percent());
    let galley = ui.painter().layout_no_wrap(text, egui::TextStyle::Body.resolve(ui.style()), crate::ui::theme::on_picked(ui.visuals()));
    let box_size = vec2(galley.size().x.max(30.0) + 12.0, galley.size().y + 4.0);
    let (rect, response) = ui.allocate_exact_size(box_size, egui::Sense::click());
    let painter = ui.painter();
    painter.rect_filled(rect, 3.0, ui.visuals().extreme_bg_color);
    let filled = Rect::from_min_size(rect.min, vec2(rect.width() * f32::from(size.percent()) / 100.0, rect.height()));
    painter.rect_filled(filled, 3.0, crate::ui::theme::lit_fill(ui.visuals()));
    painter.rect_stroke(rect, 3.0, ui.visuals().widgets.inactive.bg_stroke, egui::StrokeKind::Inside);
    painter.galley(rect.center() - galley.size() / 2.0, galley, Color32::PLACEHOLDER);
    response.on_hover_text(tr!("View size"))
}

/// The open panel: each view's name at its height on the slider, the slider
/// right of them. A click on a name jumps there; the knob drags.
fn panel(ui: &mut egui::Ui, size: ViewSize) -> Option<ViewSize> {
    let row = ui.text_style_height(&egui::TextStyle::Body) + 6.0;
    let (rect, _) = ui.allocate_exact_size(vec2(NAMES + KNOB_ZONE, RAIL + row), egui::Sense::hover());
    // The rail spans the rows' centres: half a row of air above and below.
    let rail = egui::Rangef::new(rect.top() + row / 2.0, rect.bottom() - row / 2.0);
    let mut picked = None;
    for (percent, name, layout) in STOPS {
        let y = height_of(percent, rail);
        let row_rect = Rect::from_center_size(pos2(rect.left() + NAMES / 2.0, y), vec2(NAMES, row - 2.0));
        let response = ui.interact(row_rect, popup_id().with(name), egui::Sense::click());
        let current = size.name() == name;
        let visuals = ui.visuals();
        let (fill, text) = if current {
            (crate::ui::theme::lit_fill(visuals), crate::ui::theme::on_picked(visuals))
        } else if response.hovered() {
            (visuals.widgets.hovered.weak_bg_fill, visuals.strong_text_color())
        } else {
            (Color32::TRANSPARENT, visuals.text_color())
        };
        let painter = ui.painter();
        painter.rect_filled(row_rect, 3.0, fill);
        let side = row - 8.0;
        let icon = Rect::from_center_size(pos2(row_rect.left() + 6.0 + side / 2.0, y), vec2(side, side));
        paint_icon(painter, icon, layout, text);
        let font = egui::TextStyle::Body.resolve(ui.style());
        painter.text(pos2(icon.right() + 8.0, y), egui::Align2::LEFT_CENTER, shown(name), font, text);
        if response.clicked() {
            picked = Some(ViewSize::new(percent));
        }
    }
    let x = rect.right() - KNOB_ZONE / 2.0;
    let track = Rect::from_x_y_ranges(egui::Rangef::new(x - KNOB_ZONE / 2.0, x + KNOB_ZONE / 2.0), rail.expand(KNOB_RADIUS));
    let drag = ui.interact(track, popup_id().with("knob"), egui::Sense::click_and_drag());
    if (drag.dragged() || drag.clicked())
        && let Some(pointer) = drag.interact_pointer_pos()
    {
        let moved = ViewSize::new(percent_at(pointer.y, rail));
        if moved != size {
            picked = Some(moved);
        }
    }
    let shown = picked.unwrap_or(size);
    let painter = ui.painter();
    let knob = height_of(shown.percent(), rail);
    let width = 6.0;
    let rail_rect = Rect::from_x_y_ranges(egui::Rangef::new(x - width / 2.0, x + width / 2.0), rail);
    painter.rect_filled(rail_rect, width / 2.0, ui.visuals().widgets.inactive.bg_fill);
    let fill = Rect::from_x_y_ranges(rail_rect.x_range(), egui::Rangef::new(knob, rail.max));
    painter.rect_filled(fill, width / 2.0, ui.visuals().selection.bg_fill);
    painter.circle_filled(pos2(x, knob), KNOB_RADIUS, ui.visuals().selection.bg_fill);
    picked
}

/// The rail's height for `percent`: 0 at the bottom, 100 at the top.
pub fn height_of(percent: u8, rail: egui::Rangef) -> f32 {
    rail.max - rail.span() * f32::from(percent.min(100)) / 100.0
}

/// The percent under the pointer's height `y`, held to the rail's ends.
pub fn percent_at(y: f32, rail: egui::Rangef) -> u8 {
    ((rail.max - y) / rail.span() * 100.0).round().clamp(0.0, 100.0) as u8
}

/// A small mark for each view, drawn in `color`.
pub fn paint_icon(painter: &egui::Painter, rect: Rect, layout: Layout, color: Color32) {
    let stroke = Stroke::new((rect.height() * 0.1).max(1.0), color);
    let (l, r, t, h) = (rect.left(), rect.right(), rect.top(), rect.height());
    let line = |y: f32, from: f32, to: f32| painter.line_segment([pos2(from, y), pos2(to, y)], stroke);
    let rows = [0.25, 0.5, 0.75].map(|f| t + h * f);
    match layout {
        Layout::Details => {
            for y in rows {
                painter.circle_filled(pos2(l + h * 0.12, y), h * 0.07, color);
                line(y, l + h * 0.3, r - h * 0.05);
            }
        }
        Layout::Tree => {
            line(rows[0], l + h * 0.05, r - h * 0.05);
            line(rows[1], l + h * 0.4, r - h * 0.05);
            line(rows[2], l + h * 0.4, r - h * 0.05);
            painter.line_segment([pos2(l + h * 0.15, rows[0]), pos2(l + h * 0.15, rows[2])], stroke);
            line(rows[1], l + h * 0.15, l + h * 0.3);
            line(rows[2], l + h * 0.15, l + h * 0.3);
        }
        Layout::List => {
            let mid = rect.center().x;
            for y in rows {
                line(y, l + h * 0.05, mid - h * 0.08);
                line(y, mid + h * 0.08, r - h * 0.05);
            }
        }
        Layout::Icons => {
            let frame = rect.shrink(h * 0.1);
            painter.rect_stroke(frame, h * 0.1, stroke, egui::StrokeKind::Middle);
            painter.circle_filled(pos2(frame.left() + h * 0.25, frame.top() + h * 0.25), h * 0.08, color);
            painter.line_segment([pos2(frame.left(), frame.bottom() - h * 0.1), pos2(frame.center().x, frame.center().y)], stroke);
            painter.line_segment([pos2(frame.center().x, frame.center().y), pos2(frame.right(), frame.bottom() - h * 0.25)], stroke);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rail_runs_from_0_at_the_bottom_to_100_at_the_top_and_holds_its_ends() {
        let rail = egui::Rangef::new(100.0, 300.0);
        assert_eq!(height_of(0, rail), 300.0);
        assert_eq!(height_of(100, rail), 100.0);
        assert_eq!(height_of(65, rail), 170.0);
        assert_eq!(percent_at(170.0, rail), 65);
        assert_eq!(percent_at(50.0, rail), 100, "above the rail");
        assert_eq!(percent_at(400.0, rail), 0, "below the rail");
    }

    /// One frame of the picker's bar and its panel.
    struct Drawn {
        picked: Option<ViewSize>,
        texts: Vec<(String, Rect)>,
        /// The knob's centre, while the panel is open.
        knob: Option<egui::Pos2>,
        shapes: Vec<egui::epaint::ClippedShape>,
    }

    /// Runs the bar's view button a few frames with `events` in the last one;
    /// returns what it picked and the texts painted.
    fn run(ctx: &egui::Context, size: ViewSize, events: Vec<egui::Event>) -> (Option<ViewSize>, Vec<(String, Rect)>) {
        let drawn = run_shapes(ctx, size, events);
        (drawn.picked, drawn.texts)
    }

    /// `run`, plus the knob's centre when the panel is open and the shapes.
    fn run_shapes(ctx: &egui::Context, size: ViewSize, events: Vec<egui::Event>) -> Drawn {
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0));
        let mut picked = None;
        // A second per frame: the popup's fade-in is over once it shows.
        let time = ctx.input(|i| i.time) + 1.0;
        let input = egui::RawInput { screen_rect: Some(screen), events, time: Some(time), ..Default::default() };
        let mut output = ctx.run_ui(input, |ui| {
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Max), |ui| {
                ui.horizontal(|ui| picked = show(ui, size));
            });
        });
        output.textures_delta.clear();
        let shapes = output.shapes;
        let texts = shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.galley.rect.translate(t.pos.to_vec2()))),
                _ => None,
            })
            .collect();
        let knob = shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Circle(c) if c.radius == KNOB_RADIUS => Some(c.center),
            _ => None,
        });
        Drawn { picked, texts, knob, shapes }
    }

    fn click(pos: egui::Pos2) -> Vec<egui::Event> {
        let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        vec![egui::Event::PointerMoved(pos), button(true), button(false)]
    }

    /// Where `text` was painted; the highest one when the button shows it too.
    fn find(texts: &[(String, Rect)], text: &str) -> Rect {
        let found = texts.iter().filter(|(t, _)| t == text).map(|(_, r)| *r);
        found.min_by(|a, b| a.top().total_cmp(&b.top())).unwrap_or_else(|| panic!("{text:?} painted in {texts:?}"))
    }

    #[test]
    fn the_button_shows_the_views_icon_name_and_percent_and_a_click_opens_the_six_views() {
        let ctx = egui::Context::default();
        let size = ViewSize::new(65);
        let (_, texts) = run(&ctx, size, vec![]);
        let name = find(&texts, "L Icons");
        find(&texts, "65%");
        assert!(!texts.iter().any(|(t, _)| t == "Tree"), "panel closed");
        let (picked, _) = run(&ctx, size, click(name.center()));
        assert_eq!(picked, None, "opening picks nothing");
        let (_, texts) = run(&ctx, size, vec![]);
        // Bottom to top as in STOPS: Details lowest, XL highest, the icon sizes far apart.
        let heights: Vec<f32> = STOPS.iter().map(|s| find(&texts, s.1).center().y).collect();
        assert!(heights.windows(2).all(|w| w[0] > w[1]), "Details at the bottom: {heights:?}");
        assert!(heights[4] - heights[5] > 2.0 * (heights[0] - heights[1]), "XL far above L: {heights:?}");
        assert!(heights.iter().all(|y| *y < name.top()), "above the button");
    }

    /// Light digits on the solid accent read at 2.27 in Gentleman (1.64 in
    /// Eridanus): the lit part is `lit_fill`, the digits strong.
    #[test]
    fn the_zoom_box_fills_with_lit_fill_and_its_digits_read_on_it() {
        let ctx = egui::Context::default();
        ctx.set_visuals(crate::ui::theme::Scheme::Gentleman.visuals(egui::Theme::Dark));
        let v = ctx.global_style().visuals.clone();
        let mut boxed = Rect::NOTHING;
        let (_, shapes) = crate::ui::testing::run(&ctx, vec![], |ui| boxed = percent_box(ui, ViewSize::new(65)).rect);
        let fills: Vec<(Color32, Rect)> = shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Rect(r) => Some((r.fill, r.rect)),
            _ => None,
        }).collect();
        assert!(!fills.iter().any(|(c, _)| *c == crate::ui::theme::accent(&v)), "no solid accent: {fills:?}");
        let lit = fills.iter().find(|(c, _)| *c == crate::ui::theme::lit_fill(&v)).expect("the lit part").1;
        assert!((lit.width() - boxed.width() * 0.65).abs() < 0.5, "65% lit: {lit:?} of {boxed:?}");
        let digits = shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == "65%" => Some(crate::ui::testing::shown_colour(t)),
            _ => None,
        });
        assert_eq!(digits, Some(crate::ui::theme::on_picked(&v)));
    }

    /// The view the picker is at is lit like a picked row, in `lit_fill`, and
    /// its icon and name take `on_picked`: dark on Gentleman's solid pink read
    /// at 3.22.
    #[test]
    fn the_view_the_picker_is_at_is_lit_with_lit_fill_and_named_in_the_strong_colour() {
        let ctx = egui::Context::default();
        ctx.set_visuals(crate::ui::theme::Scheme::Gentleman.visuals(egui::Theme::Dark));
        let size = ViewSize::new(0);
        // Hovering the button opens the panel.
        let (_, texts) = run(&ctx, size, vec![]);
        let name = find(&texts, "Details");
        run(&ctx, size, vec![egui::Event::PointerMoved(name.center())]);
        // The popup fades in: a few frames for its colours to show in full.
        for _ in 0..3 {
            run(&ctx, size, vec![]);
        }
        let drawn = run_shapes(&ctx, size, vec![]);
        let v = ctx.global_style().visuals.clone();
        let rows: Vec<Rect> = drawn.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Rect(r) if r.fill == crate::ui::theme::lit_fill(&v) && r.rect.width() > 1.0 => Some(r.rect),
            _ => None,
        }).collect();
        assert_eq!(rows.len(), 1, "one row lit, the view it is at: {rows:?}");
        let picked = find(&drawn.texts, "Details");
        assert!(rows[0].contains(picked.center()), "the row of the view it is at: {rows:?} for {picked:?}");
        let names: Vec<egui::Color32> = drawn.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == "Details" && rows[0].contains(t.galley.rect.translate(t.pos.to_vec2()).center()) => {
                Some(crate::ui::testing::shown_colour(t))
            }
            _ => None,
        }).collect();
        assert_eq!(names, [crate::ui::theme::on_picked(&v)], "the name on it");
    }

    #[test]
    fn hovering_the_button_opens_the_panel_and_leaving_both_closes_it() {
        let ctx = egui::Context::default();
        let size = ViewSize::new(0);
        let (_, texts) = run(&ctx, size, vec![]);
        let name = find(&texts, "Details");
        let shown = |texts: &[(String, Rect)]| texts.iter().any(|(t, _)| t == "XL Icons");
        run(&ctx, size, vec![egui::Event::PointerMoved(name.center())]);
        let (_, texts) = run(&ctx, size, vec![]);
        assert!(shown(&texts), "open on hover");
        // Up through the gap into the panel: it stays open.
        let xl = find(&texts, "XL Icons");
        run(&ctx, size, vec![egui::Event::PointerMoved(pos2(xl.center().x, name.top() - 3.0))]);
        run(&ctx, size, vec![egui::Event::PointerMoved(xl.center())]);
        let (_, texts) = run(&ctx, size, vec![]);
        assert!(shown(&texts), "still open over the panel");
        run(&ctx, size, vec![egui::Event::PointerMoved(pos2(5.0, 5.0))]);
        let (_, texts) = run(&ctx, size, vec![]);
        assert!(!shown(&texts), "closed once the pointer left both");
    }

    #[test]
    fn a_click_on_a_name_picks_that_view_and_a_drag_on_the_slider_picks_its_height() {
        let ctx = egui::Context::default();
        let size = ViewSize::new(0);
        let (_, texts) = run(&ctx, size, vec![]);
        run(&ctx, size, click(find(&texts, "Details").center()));
        let (_, texts) = run(&ctx, size, vec![]);
        let list = find(&texts, "List");
        let (picked, _) = run(&ctx, size, click(list.center()));
        assert_eq!(picked, Some(ViewSize::new(20)));

        let drawn = run_shapes(&ctx, size, vec![]);
        let (xl, details) = (find(&drawn.texts, "XL Icons"), find(&drawn.texts, "Details"));
        let knob = drawn.knob.expect("knob painted");
        assert!((knob.y - details.center().y).abs() < 1.0, "the knob sits at Details");
        let at = |y: f32| pos2(knob.x, y);
        let press = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        run(&ctx, size, vec![egui::Event::PointerMoved(at(details.center().y)), press(at(details.center().y), true)]);
        let (picked, _) = run(&ctx, size, vec![egui::Event::PointerMoved(at(xl.center().y))]);
        assert_eq!(picked, Some(ViewSize::new(100)), "dragged to the top");
        let middle = (xl.center().y + details.center().y) / 2.0;
        let (picked, _) = run(&ctx, size, vec![egui::Event::PointerMoved(at(middle))]);
        assert_eq!(picked, Some(ViewSize::new(50)), "half way up");
        run(&ctx, size, vec![press(at(middle), false)]);
    }
}
