use egui::{Align, Button, Color32, CursorIcon, Layout, RichText, TextStyle, Ui, Vec2, Visuals};

use crate::ui::app::{CachedPaletteColor32, Foxy};
use crate::ui::i18n::tr;
use crate::ui::palette;

impl Foxy {
    pub(in crate::ui::app) fn base_visuals(dark_mode: bool) -> Visuals {
        let mut visuals = if dark_mode {
            Visuals::dark()
        } else {
            Visuals::light()
        };
        let widgets = &mut visuals.widgets;
        widgets.noninteractive.corner_radius = egui::CornerRadius::same(2);
        widgets.inactive.corner_radius = egui::CornerRadius::same(2);
        widgets.hovered.corner_radius = egui::CornerRadius::same(3);
        widgets.active.corner_radius = egui::CornerRadius::same(2);
        widgets.open.corner_radius = egui::CornerRadius::same(2);
        visuals
    }

    fn ensure_color32_cache(&mut self) {
        let palette = &self.settings_view_state.palette_colors;
        if self
            .last_applied_palette
            .as_ref()
            .is_some_and(|last| last == palette)
        {
            return;
        }

        let primary_accent = palette.primary_accent.to_color32();
        let widget_bg = palette.widget_bg.to_color32();

        self.cached_color32 = Some(CachedPaletteColor32 {
            primary_accent,
            primary_accent_hover: Self::blend_color(primary_accent, widget_bg, 0.22),
            primary_accent_active: Self::blend_color(primary_accent, widget_bg, 0.36),
            widget_bg,
            main_bg: palette.main_bg.to_color32(),
            card_bg: palette.card_bg.to_color32(),
            server_offline_bg: palette.server_offline_bg.to_color32(),
            server_selected_bg: Self::blend_color(
                primary_accent,
                palette.card_bg.to_color32(),
                0.80,
            ),
            server_selected_bg_hover: Self::blend_color(
                primary_accent,
                palette.card_bg.to_color32(),
                0.72,
            ),
            server_selected_stroke: primary_accent,
            text_normal: palette.text_normal.to_color32(),
            text_gray: palette.text_gray.to_color32(),
            text_dim: palette.text_dim.to_color32(),
            text_error: palette.text_error.to_color32(),
            error: palette.error.to_color32(),
            warn: palette.warn.to_color32(),
            debug: palette.debug.to_color32(),
            success: palette.success.to_color32(),
            success_muted: palette.success_muted.to_color32(),
            action_info: palette.action_info.to_color32(),
            action_destructive: palette.action_destructive.to_color32(),
            widget_bg_hover: Self::blend_color(primary_accent, widget_bg, 0.72),
            widget_bg_active: Self::blend_color(primary_accent, widget_bg, 0.58),
        });
        self.last_applied_palette = Some(palette.clone());
    }

    fn color_cache(&self) -> &CachedPaletteColor32 {
        self.cached_color32
            .as_ref()
            .expect("color32 cache must be initialized before rendering")
    }

    pub fn color_primary_accent(&self) -> Color32 {
        self.color_cache().primary_accent
    }

    pub fn color_primary_accent_hover(&self) -> Color32 {
        self.color_cache().primary_accent_hover
    }

    pub fn color_primary_accent_active(&self) -> Color32 {
        self.color_cache().primary_accent_active
    }

    pub fn color_widget_bg(&self) -> Color32 {
        self.color_cache().widget_bg
    }

    pub fn color_main_bg(&self) -> Color32 {
        self.color_cache().main_bg
    }

    pub fn color_card_bg(&self) -> Color32 {
        self.color_cache().card_bg
    }

    pub fn color_server_offline_bg(&self) -> Color32 {
        self.color_cache().server_offline_bg
    }

    pub fn color_server_selected_bg(&self) -> Color32 {
        self.color_cache().server_selected_bg
    }

    pub fn color_server_selected_bg_hover(&self) -> Color32 {
        self.color_cache().server_selected_bg_hover
    }

    pub fn color_server_selected_stroke(&self) -> Color32 {
        self.color_cache().server_selected_stroke
    }

    pub fn color_text_normal(&self) -> Color32 {
        self.color_cache().text_normal
    }

    pub fn color_text_gray(&self) -> Color32 {
        self.color_cache().text_gray
    }

    pub fn color_text_dim(&self) -> Color32 {
        self.color_cache().text_dim
    }

    pub fn color_text_error(&self) -> Color32 {
        self.color_cache().text_error
    }

    pub fn color_error(&self) -> Color32 {
        self.color_cache().error
    }

    pub fn color_warn(&self) -> Color32 {
        self.color_cache().warn
    }

    pub fn color_debug(&self) -> Color32 {
        self.color_cache().debug
    }

    pub fn color_success(&self) -> Color32 {
        self.color_cache().success
    }

    pub fn color_success_muted(&self) -> Color32 {
        self.color_cache().success_muted
    }

    pub fn color_action_info(&self) -> Color32 {
        self.color_cache().action_info
    }

    pub fn color_action_destructive(&self) -> Color32 {
        self.color_cache().action_destructive
    }

    pub(in crate::ui) fn color_text_on(&self, background: Color32) -> Color32 {
        palette::contrast_text_on(background)
    }

    pub(in crate::ui) fn focus_outline(ui: &Ui, response: &egui::Response) {
        Self::focus_outline_color(ui, response, ui.visuals().selection.stroke.color);
    }

    pub(in crate::ui) fn focus_outline_color(ui: &Ui, response: &egui::Response, color: Color32) {
        if response.has_focus() {
            ui.painter().rect_stroke(
                response.rect,
                2.0,
                egui::Stroke::new(2.0, color),
                egui::StrokeKind::Inside,
            );
        }
    }

    pub(in crate::ui) fn blend_color(start: Color32, end: Color32, factor: f32) -> Color32 {
        let factor = factor.clamp(0.0, 1.0);
        let blend = |a: u8, b: u8| -> u8 {
            (a as f32 + (b as f32 - a as f32) * factor)
                .round()
                .clamp(0.0, 255.0) as u8
        };

        Color32::from_rgba_unmultiplied(
            blend(start.r(), end.r()),
            blend(start.g(), end.g()),
            blend(start.b(), end.b()),
            blend(start.a(), end.a()),
        )
    }

    pub(in crate::ui::app) fn color_with_alpha(color: Color32, alpha_factor: f32) -> Color32 {
        let alpha = (color.a() as f32 * alpha_factor.clamp(0.0, 1.0))
            .round()
            .clamp(0.0, 255.0) as u8;
        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
    }

    pub fn color_widget_bg_active(&self) -> Color32 {
        self.color_cache().widget_bg_active
    }

    pub fn set_pointing_cursor_output(output: &mut egui::PlatformOutput) {
        output.cursor_icon = CursorIcon::PointingHand;
    }

    pub fn add_sized_primary_button(
        &self,
        ui: &mut Ui,
        size: Vec2,
        button: Button<'_>,
        enabled: bool,
    ) -> egui::Response {
        let accent = self.color_primary_accent();
        let hover = self.color_primary_accent_hover();
        let active = self.color_primary_accent_active();
        let ink = self.color_text_on(accent);
        ui.scope(|ui| {
            let visuals = &mut ui.style_mut().visuals.widgets;
            visuals.inactive.bg_fill = accent;
            visuals.inactive.fg_stroke.color = ink;
            visuals.hovered.bg_fill = hover;
            visuals.hovered.weak_bg_fill = hover;
            visuals.hovered.fg_stroke.color = self.color_text_on(hover);
            visuals.active.bg_fill = active;
            visuals.active.weak_bg_fill = active;
            visuals.active.fg_stroke.color = self.color_text_on(active);
            ui.add_enabled(enabled, button.fill(accent).min_size(size))
        })
        .inner
    }

    pub fn color_checkbox_enabled(&self) -> Color32 {
        palette::CHECKBOX_ENABLED
    }

    pub fn color_addon_row_enabled_bg(&self) -> Color32 {
        addon_row_colors(
            self.color_widget_bg(),
            self.color_card_bg(),
            self.color_text_normal(),
        )
        .0
    }

    pub fn color_addon_row_disabled_bg(&self) -> Color32 {
        addon_row_colors(
            self.color_widget_bg(),
            self.color_card_bg(),
            self.color_text_normal(),
        )
        .1
    }

    pub fn square_icon_button_size(icon_size: f32, min_edge: f32) -> Vec2 {
        Vec2::splat((icon_size + 10.0).max(min_edge))
    }

    pub fn header_control_button_size(&self) -> Vec2 {
        Self::square_icon_button_size(
            self.settings_view_state
                .font_sizes
                .main_view
                .window_control_icons as f32,
            28.0,
        )
    }

    pub fn modal_icon_button_size(icon_size: f32) -> Vec2 {
        Self::square_icon_button_size(icon_size, 30.0)
    }

    /// Reuse one frame for body and title bar so both follow Foxy's palette.
    pub fn modal_window_chrome(&self, ctx: &egui::Context) -> egui::Frame {
        egui::Frame::window(&ctx.global_style())
            .fill(self.color_card_bg())
            .stroke(egui::Stroke::new(1.0, self.color_text_normal()))
            .corner_radius(egui::CornerRadius::same(10))
    }

    pub fn toolbar_icon_button_size(icon_size: f32) -> Vec2 {
        Self::square_icon_button_size(icon_size, 30.0)
    }

    pub fn activity_log_toggle_button_size(&self) -> Vec2 {
        Self::square_icon_button_size(
            self.settings_view_state
                .font_sizes
                .main_view
                .activity_log_toggle_icon as f32,
            18.0,
        )
    }

    pub fn adaptive_button_height(font_size: f32, min_height: f32) -> f32 {
        (font_size + 22.0).max(min_height)
    }

    pub fn render_adaptive_tab_bar(
        &self,
        ui: &mut Ui,
        tabs: &[&str],
        selected_index: usize,
    ) -> Option<usize> {
        let tab_count = tabs.len();
        if tab_count == 0 {
            return None;
        }

        let mut clicked: Option<usize> = None;

        ui.scope(|ui| {
            let tab_spacing = ui.spacing().item_spacing.x;
            let available = ui.available_width().min(ui.clip_rect().width());
            let total_tab_spacing = tab_spacing * (tab_count.saturating_sub(1) as f32);
            let available_for_tabs = (available - total_tab_spacing).max(0.0);
            let labels: Vec<String> = tabs.iter().map(|label| tr(label)).collect();
            let tab_widths = adaptive_tab_widths(ui, &labels, available_for_tabs);
            let average_tab_width = available_for_tabs / tab_count as f32;
            let default_padding_x = ui.spacing().button_padding.x;
            let tight_width = 80.0;
            let relaxed_width = 140.0;
            let padding_blend =
                ((average_tab_width - tight_width) / (relaxed_width - tight_width)).clamp(0.0, 1.0);

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.spacing_mut().button_padding.x = default_padding_x * padding_blend;

                for (index, label) in labels.iter().enumerate() {
                    let is_selected = index == selected_index;
                    let color = if is_selected {
                        self.color_primary_accent()
                    } else {
                        self.color_main_bg()
                    };

                    let tab_button = ui
                        .add_sized(
                            Vec2::new(tab_widths[index], 30.0),
                            Button::new(
                                RichText::new(label.as_str()).color(self.color_text_on(color)),
                            )
                            .selected(is_selected)
                            .truncate()
                            .min_size(Vec2::new(0.0, 30.0))
                            .fill(color),
                        )
                        .on_hover_text(label.as_str());
                    if tab_button.hovered() {
                        ui.ctx().output_mut(Foxy::set_pointing_cursor_output);
                    }
                    if tab_button.clicked() {
                        clicked = Some(index);
                    }
                    if index + 1 < tab_count {
                        ui.add_space(tab_spacing);
                    }
                }
            });
        });

        clicked
    }

    /// Render tabs with stable semantic IDs and concise descriptions for help and assistive technology.
    pub fn render_adaptive_tab_bar_described(
        &self,
        ui: &mut Ui,
        tabs: &[(&str, &str, &str)],
        selected_index: usize,
        id_salt: impl std::hash::Hash + std::fmt::Debug,
        subordinate: bool,
    ) -> Option<usize> {
        if tabs.is_empty() {
            return None;
        }

        let mut clicked = None;
        ui.push_id(id_salt, |ui| {
            let available = ui.available_width().min(ui.clip_rect().width());
            let spacing = ui.spacing().item_spacing.x;
            let labels = tabs
                .iter()
                .map(|(label, _, _)| tr(label))
                .collect::<Vec<_>>();
            let text_widths = tab_text_widths(ui, &labels);
            let average_text = text_widths.iter().sum::<f32>() / tabs.len() as f32;
            let preferred = (average_text + 2.0 * ui.spacing().button_padding.x + 8.0).max(84.0);
            let columns = (((available + spacing) / (preferred + spacing)) as usize).max(1);
            let rows = tabs.len().div_ceil(columns);
            let per_row = tabs.len().div_ceil(rows);
            let mut responses = Vec::with_capacity(tabs.len());
            let mut focused = None;
            let rtl = crate::ui::i18n::is_rtl();
            let layout = if rtl {
                Layout::right_to_left(Align::Center)
            } else {
                Layout::left_to_right(Align::Center)
            };
            let tab_height = if subordinate { 28.0 } else { 30.0 };
            let bar_id = ui.scope_id();
            for (row, row_labels) in labels.chunks(per_row).enumerate() {
                let first = row * per_row;
                let widths = scaled_tab_widths(
                    ui,
                    &text_widths[first..first + row_labels.len()],
                    (available - spacing * row_labels.len().saturating_sub(1) as f32 - 1.0)
                        .max(0.0),
                );
                ui.allocate_ui_with_layout(Vec2::new(available, tab_height), layout, |ui| {
                    ui.spacing_mut().item_spacing.x = spacing;
                    for (column, (label, width)) in row_labels.iter().zip(widths).enumerate() {
                        let index = first + column;
                        let (_, semantic_id, description) = tabs[index];
                        let selected = index == selected_index;
                        let fill = if selected {
                            if subordinate {
                                self.color_widget_bg_active()
                            } else {
                                self.color_primary_accent()
                            }
                        } else {
                            self.color_main_bg()
                        };
                        let response = ui
                            .scope_builder(
                                egui::UiBuilder::new().scope_id(bar_id.with(semantic_id)),
                                |ui| {
                                    ui.add_sized(
                                        Vec2::new(width, tab_height),
                                        Button::new(
                                            RichText::new(label.as_str())
                                                .color(self.color_text_on(fill)),
                                        )
                                        .selected(selected)
                                        .truncate()
                                        .min_size(Vec2::new(0.0, tab_height))
                                        .fill(fill),
                                    )
                                },
                            )
                            .inner
                            .on_hover_text(format!("{label}\n{description}"))
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        ui.ctx().accesskit_node_builder(response.id, |node| {
                            node.set_role(egui::accesskit::Role::Tab);
                            node.set_label(label.as_str());
                            node.set_description(description);
                            node.set_selected(selected);
                        });
                        Foxy::focus_outline(ui, &response);
                        if response.clicked() {
                            clicked = Some(index);
                            response.request_focus();
                        }
                        if ui.memory(|memory| memory.has_focus(response.id)) {
                            focused = Some(index);
                            ui.memory_mut(|memory| {
                                memory.set_focus_lock_filter(
                                    response.id,
                                    egui::EventFilter {
                                        horizontal_arrows: true,
                                        ..Default::default()
                                    },
                                )
                            });
                        }
                        responses.push(response);
                    }
                });
            }
            if let Some(index) = focused {
                let step = ui.input_mut(|input| {
                    if input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight) {
                        1
                    } else if input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft) {
                        -1
                    } else {
                        0
                    }
                });
                if step != 0 {
                    let next = (index as isize + if rtl { -step } else { step })
                        .clamp(0, tabs.len() as isize - 1) as usize;
                    ui.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
                    responses[next].request_focus();
                    clicked = Some(next);
                    ui.ctx().request_repaint();
                }
            }
        });
        clicked
    }

    pub fn header_bar_height(&self) -> f32 {
        (self.header_control_button_size().y + 12.0).max(40.0)
    }

    pub fn footer_bar_height(&self) -> f32 {
        (self.activity_log_toggle_button_size().y + 6.0).max(20.0)
    }

    pub fn ui_state_checkbox(
        ui: &mut Ui,
        checked: &mut bool,
        text: impl Into<String>,
    ) -> egui::Response {
        if !*checked {
            return ui.add(egui::Checkbox::new(checked, text.into()));
        }

        let is_dark = ui.visuals().dark_mode;
        let (base_fill, hover_fill, active_fill, border_color, label_color) = if is_dark {
            (
                palette::CHECKBOX_ENABLED,
                palette::CHECKBOX_ENABLED_HOVER,
                palette::CHECKBOX_ENABLED_ACTIVE,
                palette::CHECKBOX_ENABLED_BORDER,
                palette::CHECKBOX_ENABLED_LABEL,
            )
        } else {
            (
                palette::CHECKBOX_ENABLED_LIGHT,
                palette::CHECKBOX_ENABLED_HOVER_LIGHT,
                palette::CHECKBOX_ENABLED_ACTIVE_LIGHT,
                palette::CHECKBOX_ENABLED_BORDER_LIGHT,
                palette::CHECKBOX_ENABLED_LABEL_LIGHT,
            )
        };
        let check_color = palette::contrast_text_on(base_fill);
        let focus_stroke = egui::Stroke::new(2.0, ui.visuals().selection.stroke.color);
        let label = text.into();

        ui.scope(|ui| {
            let style = ui.style_mut();

            style.visuals.widgets.inactive.bg_fill = base_fill;
            style.visuals.widgets.inactive.weak_bg_fill = base_fill;
            style.visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, border_color);
            style.visuals.widgets.inactive.fg_stroke = egui::Stroke::new(2.0, check_color);

            style.visuals.widgets.hovered.bg_fill = hover_fill;
            style.visuals.widgets.hovered.weak_bg_fill = hover_fill;
            style.visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, border_color);
            style.visuals.widgets.hovered.fg_stroke = egui::Stroke::new(2.0, check_color);

            style.visuals.widgets.active.bg_fill = active_fill;
            style.visuals.widgets.active.weak_bg_fill = active_fill;
            style.visuals.widgets.active.bg_stroke = focus_stroke;
            style.visuals.widgets.active.fg_stroke = egui::Stroke::new(2.0, check_color);

            style.visuals.widgets.open.bg_fill = base_fill;
            style.visuals.widgets.open.weak_bg_fill = base_fill;
            style.visuals.widgets.open.bg_stroke = egui::Stroke::new(1.0, border_color);
            style.visuals.widgets.open.fg_stroke = egui::Stroke::new(2.0, check_color);

            style.visuals.widgets.noninteractive.bg_fill = base_fill;
            style.visuals.widgets.noninteractive.weak_bg_fill = base_fill;
            style.visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, border_color);
            style.visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(2.0, check_color);

            if label.is_empty() {
                ui.add(egui::Checkbox::new(checked, ""))
            } else {
                ui.add(egui::Checkbox::new(
                    checked,
                    RichText::new(label).color(label_color),
                ))
            }
        })
        .inner
    }

    /// Apply UI scale relative to native platform scale; update only on change to avoid per-frame relayout.
    pub(in crate::ui::app) fn apply_runtime_ui_scale(&self, ctx: &egui::Context) {
        let target = (self.settings_view_state.ui_scale_percent as f32 / 100.0).clamp(0.05, 5.0);
        if (ctx.zoom_factor() - target).abs() > f32::EPSILON {
            ctx.set_zoom_factor(target);
        }
    }

    /// Stable-render controls reduced-motion state while active.
    pub(in crate::ui::app) fn apply_runtime_motion_preference(&self, ctx: &egui::Context) {
        if self
            .agent_gui
            .as_ref()
            .is_some_and(|runtime| runtime.stable_render)
        {
            return;
        }
        let target = if self.settings_view_state.reduce_motion {
            0.0
        } else {
            egui::Style::default().animation_time
        };
        if ctx.global_style().animation_time != target {
            ctx.all_styles_mut(|style| style.animation_time = target);
        }
    }

    pub(in crate::ui::app) fn reset_all_list_galley_caches(&mut self) {
        self.mission_row_galleys = Default::default();
        self.activity_log_galleys = Default::default();
        self.repository_list_galleys = Default::default();
        self.update_detail_file_galleys = Default::default();
        self.bulk_action_entry_galleys = Default::default();
        self.space_selector_entry_galleys = Default::default();
        self.space_selector_candidate_galleys = Default::default();
        self.space_detail_candidate_galleys = Default::default();
        self.server_row_galleys = Default::default();
        self.repository_addons_list_cache.galleys = Default::default();
        self.repository_optional_addons_list_cache.galleys = Default::default();
        self.repository_external_addons_list_cache.galleys = Default::default();
    }

    pub(in crate::ui::app) fn invalidate_galley_caches_on_font_atlas_change(
        &mut self,
        ctx: &egui::Context,
    ) {
        // Atlas changes invalidate cached galley UVs even when layout inputs stay the same.
        let size = ctx.fonts(|fonts| fonts.font_image_resolution());
        let pixels_per_point = ctx.pixels_per_point();
        if size == self.last_font_image_size
            && pixels_per_point.to_bits() == self.last_font_pixels_per_point.to_bits()
        {
            return;
        }
        self.last_font_image_size = size;
        self.last_font_pixels_per_point = pixels_per_point;
        self.reset_all_list_galley_caches();
    }

    pub(in crate::ui::app) fn apply_runtime_palette_visuals(&mut self, ctx: &egui::Context) {
        let palette_changed = self
            .last_applied_palette
            .as_ref()
            .is_none_or(|last| *last != self.settings_view_state.palette_colors);

        self.ensure_color32_cache();

        if !palette_changed {
            return;
        }

        self.reset_all_list_galley_caches();

        let cache = self.color_cache();

        let dark_mode = uses_dark_visuals(cache.main_bg, cache.text_normal);
        let mut visuals = Self::base_visuals(dark_mode);
        visuals.dark_mode = dark_mode;
        visuals.override_text_color = Some(cache.text_normal);
        visuals.weak_text_color = Some(cache.text_gray);
        visuals.warn_fg_color = cache.warn;
        visuals.error_fg_color = cache.error;
        visuals.interact_cursor = Some(CursorIcon::PointingHand);

        // Preserve default dark tones until a related palette color is customized.
        let primary_changed = cache.primary_accent != palette::PRIMARY_ACCENT;
        let main_changed = cache.main_bg != palette::MAIN_BG;
        let card_changed = cache.card_bg != palette::CARD_BG;
        let text_gray_changed = cache.text_gray != palette::TEXT_GRAY;
        if primary_changed {
            visuals.hyperlink_color = cache.primary_accent;
        }
        if main_changed {
            visuals.panel_fill = cache.main_bg;
            visuals.faint_bg_color = Self::blend_color(cache.main_bg, cache.text_normal, 0.06);
        }
        if card_changed {
            visuals.window_fill = cache.card_bg;
            visuals.extreme_bg_color = cache.card_bg;
            visuals.text_edit_bg_color = Some(cache.card_bg);
            visuals.code.bg_color = cache.card_bg;
            visuals.widgets.noninteractive.bg_fill = cache.card_bg;
            visuals.widgets.noninteractive.weak_bg_fill = cache.card_bg;
        }
        if text_gray_changed {
            visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, cache.text_gray);
        }
        visuals.widgets.noninteractive.fg_stroke.color = cache.text_normal;

        let widget_base = cache.widget_bg;
        let widget_hover = cache.widget_bg_hover;
        let widget_active = cache.widget_bg_active;
        let accent_stroke = egui::Stroke::new(2.0, cache.primary_accent);
        let focus_stroke = egui::Stroke::new(2.0, cache.text_normal);
        let focus_fill = Self::blend_color(cache.widget_bg, cache.primary_accent, 0.22);

        visuals.widgets.inactive.bg_fill = widget_base;
        visuals.widgets.inactive.weak_bg_fill = widget_base;
        visuals.widgets.inactive.bg_stroke = egui::Stroke::NONE;
        visuals.widgets.inactive.fg_stroke.color = cache.text_normal;

        visuals.widgets.hovered.bg_fill = widget_hover;
        visuals.widgets.hovered.weak_bg_fill = widget_hover;
        visuals.widgets.hovered.bg_stroke = accent_stroke;
        visuals.widgets.hovered.fg_stroke.color = cache.text_normal;

        visuals.widgets.active.bg_fill = widget_active;
        visuals.widgets.active.weak_bg_fill = widget_active;
        visuals.widgets.active.bg_stroke = focus_stroke;
        visuals.widgets.active.fg_stroke.color = cache.text_normal;

        visuals.widgets.open.bg_fill = widget_active;
        visuals.widgets.open.weak_bg_fill = widget_active;
        visuals.widgets.open.bg_stroke = focus_stroke;
        visuals.widgets.open.fg_stroke.color = cache.text_normal;
        visuals.selection.bg_fill = focus_fill;
        visuals.selection.stroke = focus_stroke;

        let active_theme = if dark_mode {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        };
        ctx.set_theme(active_theme);
        ctx.set_visuals_of(egui::Theme::Dark, visuals.clone());
        ctx.set_visuals_of(egui::Theme::Light, visuals);
        ctx.global_style_mut(|style| {
            style.spacing.item_spacing.y = 3.0;
            style.spacing.button_padding = egui::vec2(4.0, 1.0);
            style.spacing.interact_size.x = style.spacing.interact_size.x.max(44.0);
            style.spacing.interact_size.y = style.spacing.interact_size.y.max(28.0);
        });
    }
}

fn adaptive_tab_widths(ui: &Ui, labels: &[String], available_width: f32) -> Vec<f32> {
    scaled_tab_widths(ui, &tab_text_widths(ui, labels), available_width)
}

fn tab_text_widths(ui: &Ui, labels: &[String]) -> Vec<f32> {
    let font_id = TextStyle::Button.resolve(ui.style());
    labels
        .iter()
        .map(|label| {
            ui.painter()
                .layout_no_wrap(label.clone(), font_id.clone(), Color32::PLACEHOLDER)
                .size()
                .x
        })
        .collect()
}

fn scaled_tab_widths(ui: &Ui, text_widths: &[f32], available_width: f32) -> Vec<f32> {
    let default_padding_x = ui.spacing().button_padding.x;
    let preferred_widths: Vec<f32> = text_widths
        .iter()
        .map(|text_width| (text_width + default_padding_x * 2.0 + 8.0).max(48.0))
        .collect();
    let fallback_widths: Vec<f32> = text_widths
        .iter()
        .zip(preferred_widths.iter())
        .map(|(text_width, preferred)| {
            (text_width * 0.55 + default_padding_x * 2.0)
                .max(48.0)
                .min(*preferred)
        })
        .collect();

    fit_tab_widths(&preferred_widths, &fallback_widths, available_width)
}

fn fit_tab_widths(
    preferred_widths: &[f32],
    fallback_widths: &[f32],
    available_width: f32,
) -> Vec<f32> {
    let tab_count = preferred_widths.len();
    if tab_count == 0 {
        return Vec::new();
    }
    if available_width <= 0.0 {
        return vec![0.0; tab_count];
    }

    let preferred_total: f32 = preferred_widths.iter().sum();
    if preferred_total <= available_width {
        let extra_width = (available_width - preferred_total) / tab_count as f32;
        return preferred_widths
            .iter()
            .map(|width| width + extra_width)
            .collect();
    }

    let fallback_total: f32 = fallback_widths.iter().sum();
    if fallback_total >= available_width {
        let scale = available_width / fallback_total.max(1.0);
        return fallback_widths.iter().map(|width| width * scale).collect();
    }

    let mut widths = preferred_widths.to_vec();
    let mut excess_width = preferred_total - available_width;
    for _ in 0..(tab_count * 4) {
        if excess_width <= 0.5 {
            break;
        }

        let flexible_indices: Vec<usize> = widths
            .iter()
            .zip(fallback_widths.iter())
            .enumerate()
            .filter_map(|(index, (width, fallback_width))| {
                (*width > *fallback_width + 0.5).then_some(index)
            })
            .collect();
        if flexible_indices.is_empty() {
            break;
        }

        let shrink_per_tab = excess_width / flexible_indices.len() as f32;
        let mut progress = 0.0;
        for index in flexible_indices {
            let reduction = shrink_per_tab.min(widths[index] - fallback_widths[index]);
            widths[index] -= reduction;
            excess_width -= reduction;
            progress += reduction;
        }
        if progress <= 0.01 {
            break;
        }
    }

    let fitted_total: f32 = widths.iter().sum();
    if fitted_total < available_width {
        let extra_width = (available_width - fitted_total) / tab_count as f32;
        for width in &mut widths {
            *width += extra_width;
        }
    }

    widths
}

fn uses_dark_visuals(background: Color32, text: Color32) -> bool {
    relative_luminance(background) < relative_luminance(text)
}

fn relative_luminance(color: Color32) -> u32 {
    2126 * u32::from(color.r()) + 7152 * u32::from(color.g()) + 722 * u32::from(color.b())
}

fn addon_row_colors(widget_bg: Color32, card_bg: Color32, text: Color32) -> (Color32, Color32) {
    let enabled = Foxy::blend_color(widget_bg, card_bg, 0.08);
    let disabled_shade = if uses_dark_visuals(card_bg, text) {
        0.37
    } else {
        0.05
    };
    let disabled = Foxy::blend_color(card_bg, Color32::BLACK, disabled_shade);
    (enabled, disabled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widget_corners_stay_compact_in_both_visual_modes() {
        for dark_mode in [false, true] {
            let visuals = Foxy::base_visuals(dark_mode);
            assert_eq!(visuals.dark_mode, dark_mode);
            for widget in [
                visuals.widgets.noninteractive,
                visuals.widgets.inactive,
                visuals.widgets.active,
                visuals.widgets.open,
            ] {
                assert_eq!(widget.corner_radius, egui::CornerRadius::same(2));
            }
            assert_eq!(
                visuals.widgets.hovered.corner_radius,
                egui::CornerRadius::same(3)
            );
        }
    }

    #[test]
    fn bundled_fonts_cover_ui_icons_without_color_glyphs() {
        let ctx = egui::Context::default();
        ctx.set_missing_glyph_policy(egui::epaint::text::MissingGlyphPolicy::Panic);
        let icons = "\u{2699}\u{2705}\u{1f4da}\u{1f4e1}\u{2139}\u{1f4d6}\u{1f4e6}\u{26a0}\u{2753}";
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.fonts_mut(|fonts| {
                for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                    let font = egui::FontId::new(24.0, family);
                    assert!(fonts.has_glyphs(&font, icons));
                    let _ = fonts.layout_no_wrap(icons.to_owned(), font, Color32::WHITE);
                }
                assert!(
                    fonts
                        .image()
                        .pixels()
                        .iter()
                        .all(|pixel| { pixel.r() == pixel.g() && pixel.g() == pixel.b() })
                );
            });
        });
        output.textures_delta.clear();
    }

    #[test]
    fn selects_visual_mode_from_palette_contrast() {
        assert!(uses_dark_visuals(
            Color32::from_rgb(45, 45, 45),
            Color32::WHITE
        ));
        assert!(!uses_dark_visuals(
            Color32::from_rgb(235, 235, 235),
            Color32::from_rgb(20, 20, 20)
        ));
    }

    #[test]
    fn addon_rows_follow_dark_and_light_palette_surfaces() {
        assert_eq!(
            addon_row_colors(
                Color32::from_rgb(60, 60, 60),
                Color32::from_rgb(35, 35, 35),
                Color32::WHITE,
            ),
            (Color32::from_rgb(58, 58, 58), Color32::from_rgb(22, 22, 22),)
        );
        assert_eq!(
            addon_row_colors(
                Color32::from_rgb(210, 210, 210),
                Color32::from_rgb(250, 250, 250),
                Color32::from_rgb(20, 20, 20),
            ),
            (
                Color32::from_rgb(213, 213, 213),
                Color32::from_rgb(238, 238, 238),
            )
        );
    }

    #[test]
    fn tab_widths_use_natural_widths_before_truncating() {
        let preferred = [90.0, 210.0, 80.0];
        let fallback = [60.0, 120.0, 56.0];

        let widths = fit_tab_widths(&preferred, &fallback, 500.0);

        assert!(widths[1] > widths[0]);
        assert!(widths[0] > widths[2]);
        assert!((widths.iter().sum::<f32>() - 500.0).abs() < 0.01);
    }

    #[test]
    fn tab_widths_shrink_to_fit_before_fallback() {
        let preferred = [90.0, 210.0, 80.0];
        let fallback = [60.0, 120.0, 56.0];

        let widths = fit_tab_widths(&preferred, &fallback, 300.0);

        assert!(widths[1] > widths[0]);
        assert!(widths[0] >= fallback[0]);
        assert!(widths[1] >= fallback[1]);
        assert!(widths[2] >= fallback[2]);
        assert!((widths.iter().sum::<f32>() - 300.0).abs() < 0.01);
    }

    #[test]
    fn focus_visuals_meet_wcag_aa_stroke_and_contrast() {
        let mut cases = vec![(
            "default".to_string(),
            crate::ui::palette::PaletteColors::default(),
        )];
        cases.extend(
            crate::ui::theme::builtin_presets()
                .into_iter()
                .map(|preset| (preset.name.to_string(), preset.palette)),
        );

        for (label, palette_colors) in cases {
            let ctx = egui::Context::default();
            let mut app = Foxy::new_headless(&ctx);
            app.settings_view_state.palette_colors = palette_colors.clone();
            app.last_applied_palette = None;
            app.apply_runtime_palette_visuals(&ctx);

            let theme = if uses_dark_visuals(
                palette_colors.main_bg.to_color32(),
                palette_colors.text_normal.to_color32(),
            ) {
                egui::Theme::Dark
            } else {
                egui::Theme::Light
            };
            let visuals = ctx.style_of(theme).visuals.clone();
            assert!(
                visuals.widgets.active.bg_stroke.width >= 2.0,
                "{label}: active bg_stroke too thin"
            );
            assert!(
                visuals.widgets.open.bg_stroke.width >= 2.0,
                "{label}: open bg_stroke too thin"
            );
            assert!(
                visuals.widgets.hovered.bg_stroke.width >= 2.0,
                "{label}: hovered bg_stroke too thin"
            );
            assert!(
                visuals.selection.stroke.width >= 2.0,
                "{label}: selection stroke too thin"
            );

            let stroke_color = visuals.selection.stroke.color;
            for (surface_name, bg, min_ratio) in [
                ("main_bg", palette_colors.main_bg.to_color32(), 4.5),
                ("card_bg", palette_colors.card_bg.to_color32(), 4.5),
                ("widget_bg", palette_colors.widget_bg.to_color32(), 4.5),
                // Active/pressed controls satisfy WCAG 2.1 SC 1.4.11 (>= 3.0) non-text border contrast.
                ("widget_bg_active", app.color_widget_bg_active(), 3.0),
            ] {
                let ratio = crate::ui::palette::contrast_ratio(stroke_color, bg);
                assert!(
                    ratio >= min_ratio,
                    "{label}: focus stroke contrast on {surface_name} is {ratio:.2} (< {min_ratio})"
                );
            }

            let spacing = &ctx.global_style().spacing;
            assert_eq!(spacing.item_spacing.y, 3.0);
            assert!(spacing.interact_size.x >= 44.0);
            assert!(spacing.interact_size.y >= 28.0);
        }
    }
}
