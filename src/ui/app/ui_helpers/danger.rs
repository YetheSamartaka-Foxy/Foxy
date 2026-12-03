use egui::{
    Button, Color32, CornerRadius, Frame, Label, Margin, Response, RichText, Sense, Stroke, Ui,
};

use crate::ui::app::Foxy;
use crate::ui::palette;

impl Foxy {
    pub(crate) fn danger_modal_chrome(&self, ctx: &egui::Context) -> Frame {
        self.modal_window_chrome(ctx)
            .stroke(Stroke::new(2.0, self.color_error()))
    }

    pub(crate) fn danger_modal_title(&self, title: String) -> RichText {
        RichText::new(title).color(self.color_error()).strong()
    }

    pub(crate) fn success_modal_chrome(&self, ctx: &egui::Context) -> Frame {
        self.modal_window_chrome(ctx)
            .stroke(Stroke::new(2.0, self.color_success()))
    }

    pub(crate) fn render_danger_callout(&self, ui: &mut Ui, message: String) {
        self.render_prompt_callout(ui, message, self.color_error(), Self::paint_danger_glyph);
    }

    pub(crate) fn render_update_callout(&self, ui: &mut Ui, message: String) {
        self.render_prompt_callout(ui, message, self.color_success(), Self::paint_update_glyph);
    }

    fn render_prompt_callout(
        &self,
        ui: &mut Ui,
        message: String,
        accent: Color32,
        paint_glyph: fn(&mut Ui, f32, Color32),
    ) {
        let glyph_size = egui::TextStyle::Body.resolve(ui.style()).size * 2.4;
        Frame::new()
            .fill(Self::blend_color(self.color_card_bg(), accent, 0.14))
            .stroke(Stroke::new(1.0, accent))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let row_layout = if crate::ui::i18n::is_rtl() {
                    egui::Layout::right_to_left(egui::Align::TOP)
                } else {
                    egui::Layout::left_to_right(egui::Align::TOP)
                };
                ui.with_layout(row_layout, |ui| {
                    paint_glyph(ui, glyph_size, accent);
                    ui.add_space(10.0);
                    ui.vertical(|ui| {
                        ui.add(
                            Label::new(
                                RichText::new(message)
                                    .color(self.color_text_normal())
                                    .strong(),
                            )
                            .wrap(),
                        );
                    });
                });
            });
    }

    /// The recommended action receives keyboard focus so Enter confirms it.
    pub(crate) fn add_success_primary_button(
        &self,
        ui: &mut Ui,
        label: String,
        enabled: bool,
    ) -> Response {
        self.add_prompt_primary_button(
            ui,
            label,
            enabled,
            self.color_success_muted(),
            self.color_success(),
        )
    }

    fn add_prompt_primary_button(
        &self,
        ui: &mut Ui,
        label: String,
        enabled: bool,
        fill: Color32,
        stroke: Color32,
    ) -> Response {
        let body_size = egui::TextStyle::Body.resolve(ui.style()).size;
        let response = ui
            .vertical_centered_justified(|ui| {
                ui.add_enabled(
                    enabled,
                    Button::new(
                        RichText::new(label)
                            .strong()
                            .color(palette::contrast_text_on(fill)),
                    )
                    .fill(fill)
                    .stroke(Stroke::new(1.0, stroke))
                    .corner_radius(CornerRadius::same(6))
                    .min_size(egui::vec2(
                        0.0,
                        Self::adaptive_button_height(body_size, 40.0),
                    )),
                )
            })
            .inner;
        if enabled && ui.ctx().memory(|memory| memory.focused().is_none()) {
            response.request_focus();
        }
        if enabled && response.hovered() {
            ui.ctx().output_mut(Foxy::set_pointing_cursor_output);
        }
        response
    }

    pub(crate) fn add_secondary_prompt_button(&self, ui: &mut Ui, label: String) -> Response {
        let response =
            ui.add(Button::new(RichText::new(label).color(self.color_text_dim())).frame(false));
        Self::focus_outline(ui, &response);
        if response.hovered() {
            ui.ctx().output_mut(Foxy::set_pointing_cursor_output);
        }
        response
    }

    fn paint_danger_glyph(ui: &mut Ui, size: f32, color: Color32) {
        let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(size), Sense::hover());
        let painter = ui.painter();
        painter.add(egui::Shape::convex_polygon(
            vec![rect.center_top(), rect.right_bottom(), rect.left_bottom()],
            color,
            Stroke::NONE,
        ));
        painter.text(
            rect.center_bottom() - egui::vec2(0.0, size * 0.08),
            egui::Align2::CENTER_BOTTOM,
            "!",
            egui::FontId::proportional(size * 0.62),
            palette::contrast_text_on(color),
        );
    }

    pub(crate) fn paint_update_glyph(ui: &mut Ui, size: f32, color: Color32) {
        let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(size), Sense::hover());
        let painter = ui.painter();
        let center = rect.center();
        let radius = size / 2.0;
        painter.circle_filled(center, radius, color);
        let ink = Stroke::new((size * 0.09).max(1.5), palette::contrast_text_on(color));
        let tip = center - egui::vec2(0.0, radius * 0.5);
        painter.line_segment([center + egui::vec2(0.0, radius * 0.5), tip], ink);
        painter.add(egui::Shape::line(
            vec![
                center + egui::vec2(-radius * 0.38, -radius * 0.08),
                tip,
                center + egui::vec2(radius * 0.38, -radius * 0.08),
            ],
            ink,
        ));
    }
}
