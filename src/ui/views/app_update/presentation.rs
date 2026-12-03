use super::*;
use crate::ui::app::paint_border_beam;
use crate::ui::palette;
use eframe::egui::{
    Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Response, Role, Sense, Shape,
    Stroke, TextStyle, UiBuilder, WidgetInfo, pos2, vec2,
};

pub(super) const CONTENT_MAX_WIDTH: f32 = 760.0;
pub(super) const STATUS_MAX_WIDTH: f32 = 620.0;
pub(super) const STATUS_TOP_SPACE: f32 = 24.0;
const CARD_RADIUS: u8 = 10;

#[derive(Clone, Copy)]
pub(super) enum HeroBadge {
    Upgrade,
    Done,
    Activity(ActivityGlyph),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum InstallStep {
    Download,
    Verify,
    Install,
}

impl InstallStep {
    const ALL: [Self; 3] = [Self::Download, Self::Verify, Self::Install];

    fn label_key(self) -> &'static str {
        match self {
            Self::Download => "Download",
            Self::Verify => "Verify",
            Self::Install => "Install",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum VersionTag {
    Current,
    Latest,
    Newer,
    Older,
}

impl VersionTag {
    pub(super) fn classify(version: &str, current: &str, latest: &str) -> Option<Self> {
        if version == current {
            return Some(Self::Current);
        }
        if version == latest {
            return Some(Self::Latest);
        }
        let version = semver::Version::parse(version).ok()?;
        let current = semver::Version::parse(current).ok()?;
        Some(if version > current {
            Self::Newer
        } else {
            Self::Older
        })
    }

    fn label_key(self) -> &'static str {
        match self {
            Self::Current => "Current",
            Self::Latest => "Latest",
            Self::Newer => "Newer",
            Self::Older => "Older",
        }
    }

    fn is_upgrade(self) -> bool {
        matches!(self, Self::Latest | Self::Newer)
    }
}

pub(super) fn centered_column<R>(
    ui: &mut Ui,
    max_width: f32,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> R {
    let available = ui.available_rect_before_wrap();
    let width = available.width().min(max_width);
    let rect = Rect::from_min_size(
        pos2(available.center().x - width / 2.0, available.top()),
        vec2(width, available.height()),
    );
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::top_down(Align::Min)),
        add_contents,
    )
    .inner
}

fn reading_row(align: Align) -> Layout {
    if crate::ui::i18n::is_rtl() {
        Layout::right_to_left(align)
    } else {
        Layout::left_to_right(align)
    }
}

/// `with_layout` would center a row inside all remaining height, so the row starts one control tall.
fn centered_row<R>(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(size, reading_row(Align::Center), add_contents)
        .inner
}

fn paint_check_mark(painter: &Painter, center: Pos2, radius: f32, color: Color32) {
    painter.add(Shape::line(
        vec![
            center + vec2(-0.42, 0.02) * radius,
            center + vec2(-0.12, 0.32) * radius,
            center + vec2(0.45, -0.3) * radius,
        ],
        Stroke::new((radius * 0.2).max(1.5), color),
    ));
}

impl Foxy {
    pub(super) fn render_update_card<R>(
        &self,
        ui: &mut Ui,
        running: bool,
        add_contents: impl FnOnce(&mut Ui) -> R,
    ) -> R {
        let accent = self.color_success();
        let card_bg = self.color_card_bg();
        let card = Frame::NONE
            .fill(Self::blend_color(card_bg, accent, 0.06))
            .stroke(Stroke::new(1.0, Self::blend_color(card_bg, accent, 0.6)))
            .corner_radius(CornerRadius::same(CARD_RADIUS))
            .inner_margin(Margin::same(18))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                add_contents(ui)
            });
        if running {
            paint_border_beam(
                ui,
                card.response.rect.shrink(0.5),
                f32::from(CARD_RADIUS),
                accent,
            );
        }
        card.inner
    }

    pub(super) fn render_update_hero<R>(
        &self,
        ui: &mut Ui,
        badge: HeroBadge,
        title: &str,
        add_body: impl FnOnce(&mut Ui) -> R,
    ) -> R {
        let title_size = TextStyle::Heading.resolve(ui.style()).size;
        let badge_size = (title_size * 2.2).max(40.0);
        ui.with_layout(reading_row(Align::TOP), |ui| {
            self.paint_hero_badge(ui, badge, badge_size);
            ui.add_space(14.0);
            ui.vertical(|ui| {
                ui.add(
                    Label::new(
                        RichText::new(title)
                            .size(title_size)
                            .strong()
                            .color(self.color_text_normal()),
                    )
                    .wrap(),
                );
                ui.add_space(4.0);
                add_body(ui)
            })
            .inner
        })
        .inner
    }

    fn paint_hero_badge(&self, ui: &mut Ui, badge: HeroBadge, size: f32) {
        let success = self.color_success();
        match badge {
            HeroBadge::Upgrade => Self::paint_update_glyph(ui, size, success),
            HeroBadge::Done => {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
                let painter = ui.painter();
                painter.circle_filled(rect.center(), size / 2.0, success);
                paint_check_mark(
                    painter,
                    rect.center(),
                    size / 2.0,
                    palette::contrast_text_on(success),
                );
            }
            HeroBadge::Activity(glyph) => {
                ui.add(ActivityIcon::new(glyph).size(size).color(success));
            }
        }
    }

    pub(super) fn render_hero_detail(&self, ui: &mut Ui, text: String) {
        ui.add(Label::new(RichText::new(text).color(self.color_text_gray())).wrap());
    }

    pub(super) fn render_version_transition(&self, ui: &mut Ui, current: &str, latest: &str) {
        let size = TextStyle::Body.resolve(ui.style()).size + 1.0;
        centered_row(ui, |ui| {
            self.render_chip(ui, format!("v{current}"), self.color_widget_bg(), size);
            let (rect, _) = ui.allocate_exact_size(vec2(size * 1.6, size), Sense::hover());
            let (from, to) = if crate::ui::i18n::is_rtl() {
                (rect.right_center(), rect.left_center())
            } else {
                (rect.left_center(), rect.right_center())
            };
            let from = from + (to - from) * 0.15;
            let to = to - (to - from) * 0.1;
            let head = (from - to).normalized() * (size * 0.35);
            let stroke = Stroke::new(1.8, self.color_text_gray());
            let painter = ui.painter();
            painter.line_segment([from, to], stroke);
            painter.add(Shape::line(
                vec![
                    to + head + head.rot90() * 0.8,
                    to,
                    to + head - head.rot90() * 0.8,
                ],
                stroke,
            ));
            self.render_chip(ui, format!("v{latest}"), self.color_success_muted(), size);
        });
    }

    fn render_chip(&self, ui: &mut Ui, text: String, fill: Color32, size: f32) {
        Frame::NONE
            .fill(fill)
            .corner_radius(CornerRadius::same(9))
            .inner_margin(Margin::symmetric(9, 2))
            .show(ui, |ui| {
                ui.label(
                    RichText::new(text)
                        .size(size)
                        .strong()
                        .color(self.color_text_on(fill)),
                );
            });
    }

    pub(super) fn render_install_steps(&self, ui: &mut Ui, current: InstallStep) {
        let body = TextStyle::Body.resolve(ui.style()).size;
        let radius = (body * 0.85).max(11.0);
        let label_font = FontId::proportional((body - 1.0).max(11.0));
        let label_gap = 6.0;
        let height = radius * 2.0 + 4.0 + label_gap + label_font.size * 1.3;
        let (rect, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let current_label = self.t(current.label_key());
        response.widget_info(|| {
            let mut info = WidgetInfo::labeled(Role::ProgressIndicator, true, &current_label);
            info.value = Some(current as usize as f64 * 50.0);
            info
        });
        if !ui.is_rect_visible(rect) {
            return;
        }

        let success = self.color_success();
        let dim = self.color_text_dim();
        let card_bg = self.color_card_bg();
        let slot = rect.width() / InstallStep::ALL.len() as f32;
        let rtl = crate::ui::i18n::is_rtl();
        let centers: Vec<Pos2> = (0..InstallStep::ALL.len())
            .map(|index| {
                let offset = slot * (index as f32 + 0.5);
                let x = if rtl {
                    rect.right() - offset
                } else {
                    rect.left() + offset
                };
                pos2(x, rect.top() + radius + 2.0)
            })
            .collect();

        let painter = ui.painter();
        for (index, pair) in centers.windows(2).enumerate() {
            let reached = InstallStep::ALL[index + 1] <= current;
            let direction = (pair[1] - pair[0]).normalized();
            let gap = radius + 6.0;
            painter.line_segment(
                [pair[0] + direction * gap, pair[1] - direction * gap],
                Stroke::new(
                    2.0,
                    if reached {
                        success
                    } else {
                        Self::blend_color(card_bg, dim, 0.5)
                    },
                ),
            );
        }

        for (index, (step, center)) in InstallStep::ALL.iter().zip(&centers).enumerate() {
            let number = (index + 1).to_string();
            let number_font = FontId::proportional(radius * 1.15);
            let label_color = match step.cmp(&current) {
                std::cmp::Ordering::Less => {
                    painter.circle_filled(*center, radius, success);
                    paint_check_mark(painter, *center, radius, palette::contrast_text_on(success));
                    self.color_text_gray()
                }
                std::cmp::Ordering::Equal => {
                    painter.circle_filled(
                        *center,
                        radius,
                        Self::blend_color(card_bg, success, 0.2),
                    );
                    painter.circle_stroke(*center, radius, Stroke::new(2.0, success));
                    painter.text(*center, Align2::CENTER_CENTER, number, number_font, success);
                    self.color_text_normal()
                }
                std::cmp::Ordering::Greater => {
                    painter.circle_stroke(*center, radius - 0.75, Stroke::new(1.5, dim));
                    painter.text(*center, Align2::CENTER_CENTER, number, number_font, dim);
                    dim
                }
            };
            painter.text(
                pos2(center.x, center.y + radius + label_gap),
                Align2::CENTER_TOP,
                self.t(step.label_key()),
                label_font.clone(),
                label_color,
            );
        }
    }

    /// Text keeps the fill's contrast ink because the palette's override text color ignores the fill.
    pub(super) fn add_update_action_button(
        &self,
        ui: &mut Ui,
        label: String,
        width: f32,
    ) -> Response {
        let fill = self.color_success_muted();
        let edge = self.color_success();
        let text_size = TextStyle::Heading.resolve(ui.style()).size * 0.9;
        let height = Self::adaptive_button_height(text_size, 44.0);
        let response = ui
            .scope(|ui| {
                let widgets = &mut ui.style_mut().visuals.widgets;
                for (state, bg) in [
                    (&mut widgets.inactive, fill),
                    (&mut widgets.hovered, Self::blend_color(fill, edge, 0.2)),
                    (
                        &mut widgets.active,
                        Self::blend_color(fill, Color32::BLACK, 0.18),
                    ),
                ] {
                    state.bg_fill = bg;
                    state.weak_bg_fill = bg;
                }
                widgets.inactive.bg_stroke = Stroke::new(1.0, edge);
                widgets.hovered.bg_stroke = Stroke::new(1.0, edge);
                ui.add_sized(
                    vec2(width, height),
                    Button::new(
                        RichText::new(label)
                            .size(text_size)
                            .strong()
                            .color(self.color_text_on(fill)),
                    )
                    .corner_radius(CornerRadius::same(8)),
                )
            })
            .inner;
        Self::focus_outline(ui, &response);
        if response.hovered() {
            ui.ctx().output_mut(Foxy::set_pointing_cursor_output);
        }
        response
    }

    pub(super) fn render_changelogs_list(&self, ui: &mut Ui, current: &str, latest: &str) {
        let mut sorted: Vec<&ChangelogVersion> = self.app_update_changelogs.iter().collect();
        sorted.sort_by(|a, b| {
            let va = semver::Version::parse(&a.version).ok();
            let vb = semver::Version::parse(&b.version).ok();
            match (vb, va) {
                (Some(b), Some(a)) => b.cmp(&a),
                _ => std::cmp::Ordering::Equal,
            }
        });

        for cl in sorted {
            let tag = VersionTag::classify(&cl.version, current, latest);
            self.render_changelog_card(ui, cl, tag);
            ui.add_space(10.0);
        }
    }

    fn render_changelog_card(&self, ui: &mut Ui, cl: &ChangelogVersion, tag: Option<VersionTag>) {
        let card_bg = self.color_card_bg();
        let stroke = if tag.is_some_and(VersionTag::is_upgrade) {
            Self::blend_color(card_bg, self.color_success(), 0.45)
        } else {
            Self::blend_color(card_bg, self.color_text_normal(), 0.12)
        };
        let body_size = TextStyle::Body.resolve(ui.style()).size;
        Frame::NONE
            .fill(card_bg)
            .stroke(Stroke::new(1.0, stroke))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(16, 12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("v{}", cl.version))
                            .size(body_size * 1.3)
                            .strong()
                            .color(self.color_text_normal()),
                    );
                    if let Some(tag) = tag {
                        ui.add_space(4.0);
                        let fill = match tag {
                            VersionTag::Latest | VersionTag::Newer => self.color_success_muted(),
                            VersionTag::Current => self.color_widget_bg(),
                            VersionTag::Older => self.color_main_bg(),
                        };
                        self.render_chip(ui, self.t(tag.label_key()), fill, body_size - 1.0);
                    }
                    if !cl.date.is_empty() {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(RichText::new(&cl.date).color(self.color_text_dim()));
                        });
                    }
                });
                self.render_changelog_sections(ui, cl);
            });
    }

    pub(super) fn render_changelog_sections(&self, ui: &mut Ui, cl: &ChangelogVersion) {
        let body_size = TextStyle::Body.resolve(ui.style()).size;
        let line_height = ui.text_style_height(&TextStyle::Body);
        for section in &cl.sections {
            ui.add_space(10.0);
            ui.label(
                RichText::new(&section.title)
                    .strong()
                    .color(self.color_success()),
            );
            ui.add_space(2.0);
            for item in &section.items {
                ui.with_layout(reading_row(Align::TOP), |ui| {
                    let (bullet, _) =
                        ui.allocate_exact_size(vec2(body_size, line_height), Sense::hover());
                    ui.painter().circle_filled(
                        bullet.center(),
                        (body_size * 0.14).max(2.0),
                        self.color_text_dim(),
                    );
                    ui.add(Label::new(RichText::new(item).color(self.color_text_normal())).wrap());
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_tags_prefer_the_installed_version_over_latest() {
        assert_eq!(
            VersionTag::classify("1.3.0", "1.3.0", "1.3.0"),
            Some(VersionTag::Current)
        );
        assert_eq!(
            VersionTag::classify("1.3.0", "1.2.4", "1.3.0"),
            Some(VersionTag::Latest)
        );
    }

    #[test]
    fn version_tags_order_other_releases_against_the_installed_version() {
        assert_eq!(
            VersionTag::classify("1.2.5", "1.2.4", "1.3.0"),
            Some(VersionTag::Newer)
        );
        assert_eq!(
            VersionTag::classify("1.2.0", "1.2.4", "1.3.0"),
            Some(VersionTag::Older)
        );
        assert_eq!(
            VersionTag::classify("1.2.4", "1.2.4-pre", "1.3.0"),
            Some(VersionTag::Newer)
        );
        assert_eq!(VersionTag::classify("nightly", "1.2.4", "1.3.0"), None);
    }

    #[test]
    fn install_steps_follow_the_download_verify_install_order() {
        assert_eq!(
            InstallStep::ALL,
            [
                InstallStep::Download,
                InstallStep::Verify,
                InstallStep::Install
            ]
        );
        assert!(InstallStep::Download < InstallStep::Verify);
        assert!(InstallStep::Verify < InstallStep::Install);
    }
}
