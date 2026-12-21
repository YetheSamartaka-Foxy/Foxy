use super::{RepositoryMissionContextAction, arma3_editor_display_name};
use crate::core::arma3_missions::{
    EditorMission, format_mission_date, remove_mission_addon_dependencies,
};
use crate::ui::app::{
    Foxy, PendingMissionDeleteState, PendingMissionDuplicateState,
    PendingMissionRemoveDependenciesState,
};
use crate::ui::context_menu::{ContextMenuItem, attach_context_menu};
use crate::ui::i18n::{locale_compare, tr, tr_fmt};
use crate::ui::search_filter::MultiEntryFilter;
use crate::ui::types::{CachedMissionList, RepositorySelection};
use crate::ui::views::galley_cache;
use eframe::egui::{
    self, Align2, CornerRadius, CursorIcon, ScrollArea, Sense, TextEdit, TextStyle, Ui, Vec2,
};
use log::{info, warn};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

#[derive(Clone)]
enum MissionListEntry<'a> {
    ParentFolder,
    Folder {
        name: String,
        path: String,
    },
    Mission {
        index: usize,
        mission: &'a EditorMission,
    },
}

const MISSION_ROW_INNER_HEIGHT: f32 = 42.0;
const MISSION_ROW_SPACING: f32 = 2.0;
const MISSION_ROW_HEIGHT: f32 = MISSION_ROW_INNER_HEIGHT + MISSION_ROW_SPACING;
const MISSION_SECTION_BOTTOM_MARGIN: f32 = 8.0;
const MISSION_TITLE_GAP: f32 = 10.0;
const MISSION_TITLE_MIN_WIDTH: f32 = 40.0;
const MISSION_CACHE_TTL: Duration = Duration::from_secs(30);

impl Foxy {
    pub(super) fn visible_editor_mission_entry_count(
        &mut self,
        selected_idx: usize,
    ) -> Option<usize> {
        let profile_name = self.resolve_arma3_profile_for_repo(selected_idx)?;
        let missions = self.missions_for_render(&profile_name);

        if missions.is_empty() {
            return Some(0);
        }

        Some(
            self.visible_mission_entries_for_current_filters(&missions)
                .len(),
        )
    }

    pub(super) fn repository_editor_mission_min_section_height(
        &self,
        ui: &Ui,
        visible_entry_count: Option<usize>,
    ) -> f32 {
        let heading_height =
            ui.text_style_height(&TextStyle::Heading) + ui.spacing().item_spacing.y;
        let body_height = ui.text_style_height(&TextStyle::Body) + ui.spacing().item_spacing.y;

        match visible_entry_count {
            Some(count) if count > 0 => {
                14.0 + heading_height
                    + ui.spacing().interact_size.y
                    + 4.0
                    + count.min(2) as f32 * MISSION_ROW_HEIGHT
                    + MISSION_SECTION_BOTTOM_MARGIN
            }
            Some(_) | None => 14.0 + heading_height + body_height + MISSION_SECTION_BOTTOM_MARGIN,
        }
    }

    pub(super) fn render_editor_missions_section(
        &mut self,
        ui: &mut Ui,
        selected_idx: usize,
        max_section_height: Option<f32>,
    ) {
        let section_start_y = ui.cursor().min.y;
        ui.add_space(14.0);

        let profile_name = self.resolve_arma3_profile_for_repo(selected_idx);
        let Some(profile_name) = profile_name else {
            ui.heading(tr("Editor Missions"));
            ui.label(tr("No Arma 3 profile detected."));
            return;
        };

        let profile_display_name = arma3_editor_display_name(&profile_name);
        ui.heading(format!(
            "{} - {}",
            tr("Editor Missions"),
            profile_display_name
        ));

        let missions = self.missions_for_render(&profile_name);

        if missions.is_empty() {
            if self.mission_scan_in_flight.is_some() {
                ui.label(tr("Loading..."));
            } else {
                ui.label(tr_fmt(
                    "No editor missions found for profile \"{profile}\".",
                    &[("profile", profile_display_name)],
                ));
            }
            return;
        }

        let terrain_search_query = MultiEntryFilter::parse(&self.editor_mission_search);
        let show_folders = self.editor_mission_show_folders;
        let mut terrain_options: Vec<String> = missions
            .iter()
            .filter(|m| {
                (show_folders || m.relative_parent.as_os_str().is_empty())
                    && Self::mission_matches_query(m, &terrain_search_query)
            })
            .map(|m| m.world_name.clone())
            .filter(|w| !w.is_empty())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        terrain_options.sort_by(|a, b| locale_compare(a, b));
        if !self.editor_mission_terrain_filter.is_empty()
            && !terrain_options
                .iter()
                .any(|w| w.eq_ignore_ascii_case(&self.editor_mission_terrain_filter))
        {
            self.editor_mission_terrain_filter.clear();
        }

        ui.horizontal(|ui| {
            let available = ui.available_width();
            let search_width = (available * 0.5).max(180.0);
            let search_response = ui.add(
                TextEdit::singleline(&mut self.editor_mission_search)
                    .hint_text(tr("Search missions"))
                    .desired_width(search_width),
            );
            if search_response.hovered() {
                ui.ctx().output_mut(|o| o.cursor_icon = CursorIcon::Text);
            }

            let folders_toggle = Self::ui_state_checkbox(
                ui,
                &mut self.editor_mission_show_folders,
                tr("Show folders"),
            );
            if folders_toggle.hovered() {
                ui.ctx().output_mut(Foxy::set_pointing_cursor_output);
            }
            if folders_toggle.changed() && !self.editor_mission_show_folders {
                self.editor_mission_folder.clear();
            }

            let selected_text = if self.editor_mission_terrain_filter.is_empty() {
                tr("All terrains")
            } else {
                self.editor_mission_terrain_filter.clone()
            };
            let terrain_combo =
                egui::ComboBox::from_id_salt(("editor_mission_terrain_filter", selected_idx))
                    .selected_text(selected_text)
                    .show_ui(ui, |ui| {
                        let all_response = ui.selectable_label(
                            self.editor_mission_terrain_filter.is_empty(),
                            tr("All terrains"),
                        );
                        if all_response.hovered() {
                            ui.ctx().output_mut(Foxy::set_pointing_cursor_output);
                        }
                        if all_response.clicked() {
                            self.editor_mission_terrain_filter.clear();
                        }
                        for terrain in &terrain_options {
                            let is_selected = self
                                .editor_mission_terrain_filter
                                .eq_ignore_ascii_case(terrain);
                            let response = ui.selectable_label(is_selected, terrain);
                            if response.hovered() {
                                ui.ctx().output_mut(Foxy::set_pointing_cursor_output);
                            }
                            if response.clicked() {
                                self.editor_mission_terrain_filter = terrain.clone();
                            }
                        }
                    });
            if terrain_combo.response.hovered() {
                ui.ctx().output_mut(Foxy::set_pointing_cursor_output);
            }
        });
        ui.add_space(4.0);

        let current_folder = self.editor_mission_folder.clone();
        let entries = self.visible_mission_entries_for_current_filters(&missions);

        let content_height = entries.len().max(1) as f32 * MISSION_ROW_HEIGHT;
        let section_used_height = ui.cursor().min.y - section_start_y;
        let mission_height_budget = max_section_height
            .map(|height| {
                (height - section_used_height - MISSION_SECTION_BOTTOM_MARGIN)
                    .max(MISSION_ROW_HEIGHT)
            })
            .unwrap_or_else(|| ui.available_height().max(MISSION_ROW_HEIGHT));
        let mission_list_height = content_height.min(mission_height_budget);

        let (repo_name, effective) = {
            let repo = &self.repository_view_state.repositories[selected_idx];
            (
                repo.name.clone(),
                Self::build_effective_repository_snapshot(repo),
            )
        };
        let mut new_selection = self.repository_selection.clone();
        if let Some(RepositorySelection::Mission(selected_path)) = &new_selection {
            let selected_is_visible = entries.iter().any(|entry| {
                matches!(entry, MissionListEntry::Mission { mission, .. } if mission.path == *selected_path)
            });
            if !selected_is_visible {
                new_selection = None;
            }
        }

        if entries.is_empty() {
            ui.label(tr("No editor missions match the current search."));
            ui.add_space(MISSION_SECTION_BOTTOM_MARGIN);
            self.repository_selection = new_selection;
            return;
        }

        let name_font = TextStyle::Body.resolve(ui.style());
        let badge_base_font = TextStyle::Button.resolve(ui.style());
        let date_font = TextStyle::Small.resolve(ui.style());
        {
            let scanned_at = self.cached_missions.as_ref().map(|cache| cache.scanned_at);
            self.mission_row_galleys.ensure(
                scanned_at,
                missions.len(),
                name_font.size,
                badge_base_font.size,
                date_font.size,
            );
        }

        ScrollArea::vertical()
            .id_salt(("editor_missions_list", selected_idx))
            .max_height(mission_list_height)
            .auto_shrink([false, false])
            .show_rows(ui, MISSION_ROW_HEIGHT, entries.len(), |ui, row_range| {
                ui.set_min_width(ui.available_width());
                for row_idx in row_range {
                    let entry = &entries[row_idx];
                    let row_id =
                        ui.make_persistent_id(("editor_mission_row", selected_idx, row_idx));
                    let is_selected = match &entry {
                        MissionListEntry::Mission { mission, .. } => matches!(
                            &self.repository_selection,
                            Some(RepositorySelection::Mission(path)) if *path == mission.path
                        ),
                        _ => false,
                    };

                    let row_size = Vec2::new(ui.available_width(), MISSION_ROW_INNER_HEIGHT);
                    let rect = egui::Rect::from_min_size(ui.cursor().min, row_size);
                    let response = ui.interact(rect, row_id, Sense::click());
                    Self::focus_outline(ui, &response);
                    let mission_row_label = match entry {
                        MissionListEntry::ParentFolder => tr("Parent folder"),
                        MissionListEntry::Folder { name, .. } => {
                            format!("{}/", arma3_editor_display_name(name))
                        }
                        MissionListEntry::Mission { mission, .. } => {
                            let name = arma3_editor_display_name(&mission.display_name);
                            match &mission.shared_title {
                                Some(title) => {
                                    format!("{name}, {}", arma3_editor_display_name(title))
                                }
                                None => name,
                            }
                        }
                    };
                    response.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::Role::Button,
                            true,
                            is_selected,
                            mission_row_label.as_str(),
                        )
                    });
                    ui.advance_cursor_after_rect(rect);

                    let painter = ui.painter();
                    let corner = CornerRadius::same(3);
                    let fill = if response.hovered() {
                        self.color_widget_bg_active()
                    } else {
                        self.color_widget_bg()
                    };
                    let stroke_color = if is_selected {
                        self.color_primary_accent()
                    } else if response.hovered() {
                        self.color_primary_accent_hover()
                    } else {
                        self.color_text_gray()
                    };
                    let stroke_width = if is_selected { 1.25 } else { 1.0 };

                    painter.rect_filled(rect, corner, fill);
                    painter.rect_stroke(
                        rect,
                        corner,
                        egui::Stroke::new(stroke_width, stroke_color),
                        egui::StrokeKind::Inside,
                    );

                    let padding = 10.0;

                    match entry {
                        MissionListEntry::ParentFolder => {
                            painter.text(
                                egui::pos2(rect.left() + padding, rect.center().y),
                                Align2::LEFT_CENTER,
                                "../",
                                TextStyle::Body.resolve(ui.style()),
                                self.color_text_normal(),
                            );
                        }
                        MissionListEntry::Folder { name, .. } => {
                            let folder_display_name = arma3_editor_display_name(name);
                            painter.text(
                                egui::pos2(rect.left() + padding, rect.center().y),
                                Align2::LEFT_CENTER,
                                format!("{}/", folder_display_name),
                                TextStyle::Body.resolve(ui.style()),
                                self.color_text_normal(),
                            );
                        }
                        MissionListEntry::Mission { index, mission } => {
                            let badge_horizontal_padding = 12.0;
                            let badge_min_width = 60.0;
                            let badge_max_width = (rect.width() * 0.5).max(badge_min_width);
                            let base_font_size = badge_base_font.size;
                            let min_font_size = (base_font_size * 0.6).max(9.0);
                            let badge_text_color = self.color_text_normal();
                            let badge_bg = self.color_server_offline_bg();
                            let date_color = self.color_text_dim();
                            let name_color = self.color_text_normal();
                            let mission_index = *index;

                            let world_base_galley = galley_cache::lazy_galley(
                                ui,
                                self.mission_row_galleys.world_slot(mission_index),
                                badge_base_font.clone(),
                                || mission.world_name.clone(),
                            );
                            let date_galley = galley_cache::lazy_galley(
                                ui,
                                self.mission_row_galleys.date_slot(mission_index),
                                date_font.clone(),
                                || format_mission_date(mission.last_modified),
                            );
                            let name_galley = galley_cache::lazy_galley(
                                ui,
                                self.mission_row_galleys.name_slot(mission_index),
                                name_font.clone(),
                                || arma3_editor_display_name(&mission.display_name),
                            );

                            let base_text_width = world_base_galley.size().x;
                            let desired_badge_width =
                                (base_text_width + badge_horizontal_padding).max(badge_min_width);
                            let badge_width = desired_badge_width.min(badge_max_width);

                            let badge_galley = if desired_badge_width > badge_max_width
                                && base_text_width > 0.0
                            {
                                let available_text_width =
                                    (badge_max_width - badge_horizontal_padding).max(0.0);
                                let scaled_size = (base_font_size
                                    * (available_text_width / base_text_width))
                                    .clamp(min_font_size, base_font_size);
                                ui.painter().layout_no_wrap(
                                    mission.world_name.clone(),
                                    egui::FontId::new(scaled_size, badge_base_font.family.clone()),
                                    egui::Color32::PLACEHOLDER,
                                )
                            } else {
                                world_base_galley
                            };
                            let badge_rect = egui::Rect::from_center_size(
                                egui::pos2(
                                    rect.right() - padding - badge_width * 0.5,
                                    rect.center().y,
                                ),
                                Vec2::new(badge_width, 22.0),
                            );
                            painter.rect_filled(badge_rect, CornerRadius::same(4), badge_bg);
                            galley_cache::paint_anchored(
                                ui,
                                badge_rect.center(),
                                Align2::CENTER_CENTER,
                                badge_galley,
                                badge_text_color,
                                Some(badge_rect),
                            );

                            let date_pos = egui::pos2(badge_rect.left() - 10.0, rect.center().y);
                            let date_left = date_pos.x - date_galley.size().x;
                            galley_cache::paint_anchored(
                                ui,
                                date_pos,
                                Align2::RIGHT_CENTER,
                                date_galley,
                                date_color,
                                None,
                            );

                            let name_rect = egui::Rect::from_min_max(
                                egui::pos2(rect.left() + padding, rect.top()),
                                egui::pos2(date_left - 10.0, rect.bottom()),
                            );
                            let title_left =
                                name_rect.left() + name_galley.size().x + MISSION_TITLE_GAP;
                            galley_cache::paint_anchored(
                                ui,
                                egui::pos2(name_rect.left(), rect.center().y),
                                Align2::LEFT_CENTER,
                                name_galley,
                                name_color,
                                Some(name_rect),
                            );

                            let title_width = name_rect.right() - title_left;
                            if let Some(title) = &mission.shared_title
                                && title_width >= MISSION_TITLE_MIN_WIDTH
                            {
                                let title_galley = galley_cache::truncated_galley(
                                    ui,
                                    self.mission_row_galleys.title_slot(mission_index),
                                    date_font.clone(),
                                    title_width,
                                    || arma3_editor_display_name(title),
                                );
                                galley_cache::paint_anchored(
                                    ui,
                                    egui::pos2(title_left, rect.center().y),
                                    Align2::LEFT_CENTER,
                                    title_galley,
                                    date_color,
                                    None,
                                );
                            }
                        }
                    }

                    if response.clicked() {
                        match entry {
                            MissionListEntry::ParentFolder => {
                                self.editor_mission_folder =
                                    Self::mission_parent_folder(&current_folder);
                                new_selection = None;
                            }
                            MissionListEntry::Folder { path, .. } => {
                                self.editor_mission_folder = path.clone();
                                new_selection = None;
                            }
                            MissionListEntry::Mission { mission, .. } => {
                                new_selection =
                                    Some(RepositorySelection::Mission(mission.path.clone()));
                            }
                        }
                    }
                    if response.hovered() {
                        ui.ctx().output_mut(Foxy::set_pointing_cursor_output);
                    }

                    if let MissionListEntry::Mission { mission, .. } = entry {
                        let mut context_action = None;
                        attach_context_menu(
                            &response,
                            &[
                                ContextMenuItem::new(
                                    RepositoryMissionContextAction::OpenFolder,
                                    tr("Open folder"),
                                ),
                                ContextMenuItem::new(
                                    RepositoryMissionContextAction::CopyPath,
                                    tr("Copy path"),
                                ),
                                ContextMenuItem::new(
                                    RepositoryMissionContextAction::OpenInEditor,
                                    tr("Launch Editor"),
                                )
                                .separator_before(),
                                ContextMenuItem::new(
                                    RepositoryMissionContextAction::Duplicate,
                                    tr("Duplicate mission"),
                                )
                                .separator_before(),
                                ContextMenuItem::new(
                                    RepositoryMissionContextAction::RemoveDependencies,
                                    tr("Remove dependencies"),
                                )
                                .separator_before(),
                                ContextMenuItem::new(
                                    RepositoryMissionContextAction::Delete,
                                    tr("Delete mission"),
                                )
                                .danger()
                                .separator_before(),
                            ],
                            &mut context_action,
                        );

                        if context_action.is_some() {
                            new_selection =
                                Some(RepositorySelection::Mission(mission.path.clone()));
                        }
                        match context_action {
                            Some(RepositoryMissionContextAction::OpenFolder) => {
                                let _ = self.open_editor_mission_folder(
                                    mission.display_name.as_str(),
                                    mission.path.as_path(),
                                );
                            }
                            Some(RepositoryMissionContextAction::CopyPath) => {
                                if let Ok(path) = std::path::absolute(&mission.path)
                                    && let Some(path) = path.to_str()
                                {
                                    ui.ctx().copy_text(path.to_owned());
                                } else {
                                    self.show_error_toast(tr("Failed to copy to clipboard."));
                                }
                            }
                            Some(RepositoryMissionContextAction::OpenInEditor) => {
                                self.request_editor_mission_launch(
                                    ui.ctx(),
                                    &effective,
                                    mission,
                                    selected_idx,
                                    &repo_name,
                                );
                            }
                            Some(RepositoryMissionContextAction::RemoveDependencies) => {
                                self.begin_remove_mission_dependencies(selected_idx, mission);
                            }
                            Some(RepositoryMissionContextAction::Duplicate) => {
                                self.begin_duplicate_mission(selected_idx, &profile_name, mission);
                            }
                            Some(RepositoryMissionContextAction::Delete) => {
                                self.begin_delete_mission(selected_idx, &profile_name, mission);
                            }
                            None => {}
                        }
                    }

                    ui.add_space(MISSION_ROW_SPACING);
                }
            });
        ui.add_space(MISSION_SECTION_BOTTOM_MARGIN);

        self.repository_selection = new_selection;
    }

    pub(super) fn remove_mission_dependencies(&mut self, mission: &EditorMission) {
        match remove_mission_addon_dependencies(mission.sqm_path.as_path()) {
            Ok(_) => {
                info!(
                    "Removed editor mission addon dependencies for {}",
                    mission.folder_name
                );
                self.cached_missions = None;
                self.show_success_toast(self.t_fmt(
                    "Removed mission dependencies from {name}.",
                    &[("name", arma3_editor_display_name(&mission.display_name))],
                ));
            }
            Err(err) => {
                warn!(
                    "Failed to remove editor mission addon dependencies for {}: {}",
                    mission.folder_name, err
                );
                self.show_error_toast(self.t("Failed to remove mission dependencies."));
            }
        }
    }

    pub(crate) fn resolve_arma3_profile_for_repo(&self, repo_idx: usize) -> Option<String> {
        if !crate::core::game::registry()
            .active()
            .capabilities()
            .profiles
        {
            return None;
        }
        let repo = self.repository_view_state.repositories.get(repo_idx)?;

        if let Some(ref profile) = repo.arma3_profile
            && self
                .detected_arma3_profiles
                .iter()
                .any(|p| &p.name == profile)
        {
            return Some(profile.clone());
        }

        if let Some(ref active) = self.detected_active_arma3_profile {
            return Some(active.clone());
        }

        self.detected_arma3_profiles
            .iter()
            .find(|p| p.is_default)
            .map(|p| p.name.clone())
    }

    /// Serve cached missions immediately; otherwise scan in the background and retain the prior list. Profile scans can delay first paint (O8).
    pub(crate) fn missions_for_render(&mut self, profile_name: &str) -> Vec<EditorMission> {
        if let Some(cache) = self.cached_missions.as_ref()
            && cache.profile_name == profile_name
            && cache.scanned_at.elapsed() < MISSION_CACHE_TTL
        {
            return cache.missions.clone();
        }
        self.request_mission_scan(profile_name);
        self.cached_missions
            .as_ref()
            .filter(|cache| cache.profile_name == profile_name)
            .map(|cache| cache.missions.clone())
            .unwrap_or_default()
    }

    fn request_mission_scan(&mut self, profile_name: &str) {
        if self
            .mission_scan_worker
            .as_ref()
            .is_some_and(|worker| !worker.is_finished())
        {
            return;
        }
        if self.mission_scan_in_flight.as_deref() == Some(profile_name) {
            return;
        }
        let Some(scope) = self.capture_worker_scope() else {
            return;
        };
        let Some(profile_path) = self
            .detected_arma3_profiles
            .iter()
            .find(|profile| profile.name == profile_name)
            .map(|profile| profile.path.clone())
        else {
            self.cached_missions = Some(CachedMissionList {
                profile_name: profile_name.to_string(),
                missions: Vec::new(),
                scanned_at: Instant::now(),
            });
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        self.mission_scan_rx = Some(rx);
        self.mission_scan_in_flight = Some(profile_name.to_string());
        let profile_name = profile_name.to_string();
        let repaint_ctx = self.repaint_ctx.clone();
        let space_id = scope.space_id().to_string();
        let generation = scope.generation();
        if let Some(finished) = self.mission_scan_worker.take()
            && finished.join().is_err()
        {
            log::warn!("Mission scan worker failed.");
        }
        let space_dir = crate::core::game::spaces::game_space_dir_for(&space_id);
        self.mission_scan_worker = Some(std::thread::spawn(move || {
            let scan =
                crate::core::arma3_missions::scan_profile_missions(&profile_path, &space_dir);
            let _ = tx.send(crate::ui::app::MissionScanDelivery {
                space_id,
                generation,
                list: CachedMissionList {
                    profile_name,
                    missions: scan.missions,
                    scanned_at: Instant::now(),
                },
            });
            Self::request_background_repaint(repaint_ctx.as_ref());
            scan.metadata_cache.save_if_changed();
        }));
    }

    pub(crate) fn poll_mission_scan(&mut self) {
        let Some(rx) = self.mission_scan_rx.as_ref() else {
            return;
        };
        match rx.try_recv() {
            Ok(delivery) => {
                let active_space = crate::core::game::spaces::active_game_space().space_id;
                if crate::ui::app::current_worker_result(
                    &self.server_query_generation,
                    &active_space,
                    &delivery.space_id,
                    delivery.generation,
                ) {
                    self.cached_missions = Some(delivery.list);
                }
                self.mission_scan_rx = None;
                self.mission_scan_in_flight = None;
                self.needs_repaint = true;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.mission_scan_rx = None;
                self.mission_scan_in_flight = None;
            }
        }
    }

    /// This blocking scan is reserved for user-initiated actions that need the current mission list.
    pub(crate) fn get_or_scan_missions(&mut self, profile_name: &str) -> Vec<EditorMission> {
        if let Some(ref cache) = self.cached_missions
            && cache.profile_name == profile_name
            && cache.scanned_at.elapsed() < MISSION_CACHE_TTL
        {
            return cache.missions.clone();
        }

        let profile_path = self
            .detected_arma3_profiles
            .iter()
            .find(|p| p.name == profile_name)
            .map(|p| p.path.clone());

        let missions = match profile_path {
            Some(path) => {
                let space_dir = crate::core::game::spaces::active_game_space_dir();
                crate::core::arma3_missions::scan_profile_missions(&path, &space_dir).missions
            }
            None => Vec::new(),
        };

        // A background scan still running started earlier and must not replace this result.
        self.mission_scan_rx = None;
        self.mission_scan_in_flight = None;
        self.cached_missions = Some(CachedMissionList {
            profile_name: profile_name.to_string(),
            missions: missions.clone(),
            scanned_at: Instant::now(),
        });

        missions
    }

    fn visible_mission_entries_for_current_filters<'a>(
        &self,
        missions: &'a [EditorMission],
    ) -> Vec<MissionListEntry<'a>> {
        let search_query = MultiEntryFilter::parse(&self.editor_mission_search);
        let current_folder = self.editor_mission_folder.clone();
        let terrain_filter = self.editor_mission_terrain_filter.as_str();

        if self.editor_mission_show_folders {
            if search_query.is_empty() && terrain_filter.is_empty() {
                return Self::mission_folder_entries(missions, current_folder.as_str());
            }

            return missions
                .iter()
                .enumerate()
                .filter(|(_, mission)| {
                    Self::mission_matches_query(mission, &search_query)
                        && Self::mission_matches_terrain(mission, terrain_filter)
                })
                .map(|(index, mission)| MissionListEntry::Mission { index, mission })
                .collect();
        }

        missions
            .iter()
            .enumerate()
            .filter(|(_, mission)| {
                mission.relative_parent.as_os_str().is_empty()
                    && Self::mission_matches_query(mission, &search_query)
                    && Self::mission_matches_terrain(mission, terrain_filter)
            })
            .map(|(index, mission)| MissionListEntry::Mission { index, mission })
            .collect()
    }

    fn mission_matches_terrain(mission: &EditorMission, terrain: &str) -> bool {
        terrain.is_empty() || mission.world_name.eq_ignore_ascii_case(terrain)
    }

    fn mission_folder_entries<'a>(
        missions: &'a [EditorMission],
        current_folder: &str,
    ) -> Vec<MissionListEntry<'a>> {
        let mut entries = Vec::new();
        if !current_folder.is_empty() {
            entries.push(MissionListEntry::ParentFolder);
        }

        let current_path = Path::new(current_folder);
        let mut folders = BTreeSet::new();
        for mission in missions {
            let relative_parent = mission.relative_parent.as_path();
            if let Ok(rest) = relative_parent.strip_prefix(current_path)
                && rest.components().count() > 0
                && let Some(first) = rest.components().next()
            {
                let folder_name = first.as_os_str().to_string_lossy().to_string();
                let folder_path = if current_folder.is_empty() {
                    folder_name.clone()
                } else {
                    Path::new(current_folder)
                        .join(&folder_name)
                        .to_string_lossy()
                        .to_string()
                };
                folders.insert((folder_name, folder_path));
            }
        }

        entries.extend(
            folders
                .into_iter()
                .map(|(name, path)| MissionListEntry::Folder { name, path }),
        );

        entries.extend(
            missions
                .iter()
                .enumerate()
                .filter(|(_, mission)| mission.relative_parent == current_path)
                .map(|(index, mission)| MissionListEntry::Mission { index, mission }),
        );

        entries
    }

    fn mission_matches_query(mission: &EditorMission, query: &MultiEntryFilter) -> bool {
        let relative_parent = mission.relative_parent.to_string_lossy();
        let display_name = arma3_editor_display_name(&mission.display_name);
        let folder_name = arma3_editor_display_name(&mission.folder_name);
        let parent_display_name = arma3_editor_display_name(&relative_parent);
        let shared_title =
            arma3_editor_display_name(mission.shared_title.as_deref().unwrap_or_default());

        query.matches_any(&[
            mission.display_name.as_str(),
            mission.folder_name.as_str(),
            shared_title.as_str(),
            display_name.as_str(),
            folder_name.as_str(),
            mission.world_name.as_str(),
            relative_parent.as_ref(),
            parent_display_name.as_str(),
        ])
    }

    fn mission_parent_folder(current_folder: &str) -> String {
        Path::new(current_folder)
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(|parent| parent.to_string_lossy().to_string())
            .unwrap_or_default()
    }

    pub(super) fn begin_duplicate_mission(
        &mut self,
        repo_idx: usize,
        profile_name: &str,
        mission: &EditorMission,
    ) {
        self.pending_mission_delete = None;
        self.pending_mission_remove_dependencies = None;
        let existing = self.get_or_scan_missions(profile_name);
        let suggested_name = Self::resolve_duplicate_prefix(mission, "", &existing)
            .unwrap_or_else(|_| mission.display_name.clone());
        self.pending_mission_duplicate = Some(PendingMissionDuplicateState {
            repo_idx,
            profile_name: profile_name.to_string(),
            mission: mission.clone(),
            name_input: String::new(),
            suggested_name,
            error: None,
        });
    }

    pub(super) fn begin_delete_mission(
        &mut self,
        repo_idx: usize,
        profile_name: &str,
        mission: &EditorMission,
    ) {
        self.pending_mission_duplicate = None;
        self.pending_mission_remove_dependencies = None;
        self.pending_mission_delete = Some(PendingMissionDeleteState {
            repo_idx,
            profile_name: profile_name.to_string(),
            mission: mission.clone(),
            error: None,
        });
    }

    pub(super) fn begin_remove_mission_dependencies(
        &mut self,
        repo_idx: usize,
        mission: &EditorMission,
    ) {
        self.pending_mission_duplicate = None;
        self.pending_mission_delete = None;
        self.pending_mission_remove_dependencies = None;
        self.pending_mission_remove_dependencies = Some(PendingMissionRemoveDependenciesState {
            repo_idx,
            mission: mission.clone(),
            error: None,
        });
    }

    pub(super) fn duplicate_mission_from_pending(
        &mut self,
        pending: &PendingMissionDuplicateState,
    ) -> Result<String, String> {
        let existing = self.get_or_scan_missions(&pending.profile_name);
        let (_, terrain_name) = Self::split_mission_folder_name(&pending.mission.folder_name)
            .ok_or_else(|| "Mission folder name format is invalid.".to_string())?;
        let target_prefix = Self::resolve_duplicate_prefix(
            &pending.mission,
            pending.name_input.as_str(),
            &existing,
        )?;
        let target_folder_name = format!("{}.{}", target_prefix, terrain_name);

        let source_folder = pending.mission.path.as_path();
        let target_parent = source_folder.parent().ok_or_else(|| {
            format!(
                "Cannot determine mission parent folder for {}",
                pending.mission.folder_name
            )
        })?;
        let target_folder = target_parent.join(&target_folder_name);
        if target_folder.exists() {
            return Err(format!(
                "Target mission folder already exists: {}",
                target_folder_name
            ));
        }

        Self::copy_directory_recursive(source_folder, target_folder.as_path())?;
        info!(
            "Duplicated mission {} to {}",
            pending.mission.folder_name, target_folder_name
        );

        self.cached_missions = None;
        let refreshed = self.get_or_scan_missions(&pending.profile_name);
        if let Some(duplicate) = refreshed.into_iter().find(|m| {
            m.folder_name.eq_ignore_ascii_case(&target_folder_name)
                && m.path.parent() == Some(target_parent)
        }) {
            self.repository_selection = Some(RepositorySelection::Mission(duplicate.path));
        }
        self.pending_mission_duplicate = None;
        Ok(target_folder_name)
    }

    pub(super) fn delete_mission_from_pending(
        &mut self,
        pending: &PendingMissionDeleteState,
    ) -> Result<String, String> {
        let mission_folder = pending.mission.path.as_path();
        if !mission_folder.exists() {
            return Err(format!(
                "Mission folder does not exist: {}",
                mission_folder.display()
            ));
        }
        if !mission_folder.is_dir() {
            return Err(format!(
                "Mission path is not a directory: {}",
                mission_folder.display()
            ));
        }

        let root_name = pending.mission.root_folder_name.to_ascii_lowercase();
        let valid_root = root_name == "missions" || root_name == "mpmissions";
        let under_root = mission_folder.ancestors().any(|ancestor| {
            ancestor
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.eq_ignore_ascii_case(&root_name))
        });
        if !valid_root || !under_root {
            return Err("Mission folder is outside the expected missions directories.".to_string());
        }

        fs::remove_dir_all(mission_folder).map_err(|err| {
            format!(
                "Failed to delete mission folder {}: {}",
                mission_folder.display(),
                err
            )
        })?;
        info!("Deleted mission {}", pending.mission.folder_name);

        self.cached_missions = None;
        self.get_or_scan_missions(&pending.profile_name);
        if matches!(
            &self.repository_selection,
            Some(RepositorySelection::Mission(path)) if *path == pending.mission.path
        ) {
            self.repository_selection = None;
        }
        self.pending_mission_duplicate = None;
        self.pending_mission_delete = None;
        Ok(pending.mission.folder_name.clone())
    }

    fn split_mission_folder_name(folder_name: &str) -> Option<(&str, &str)> {
        let (name, terrain) = folder_name.rsplit_once('.')?;
        let name = name.trim();
        let terrain = terrain.trim();
        if name.is_empty() || terrain.is_empty() {
            return None;
        }
        Some((name, terrain))
    }

    fn strip_version_suffix(name: &str) -> &str {
        if let Some((base, suffix)) = name.rsplit_once("_v")
            && !base.is_empty()
            && !suffix.is_empty()
            && suffix.chars().all(|ch| ch.is_ascii_digit())
        {
            return base;
        }
        name
    }

    fn resolve_duplicate_prefix(
        mission: &EditorMission,
        requested_name: &str,
        existing: &[EditorMission],
    ) -> Result<String, String> {
        let (source_prefix, terrain_name) =
            Self::split_mission_folder_name(&mission.folder_name)
                .ok_or_else(|| "Mission folder name format is invalid.".to_string())?;
        let requested_trimmed = requested_name.trim();

        let mut candidate_prefix = if requested_trimmed.is_empty() {
            let base_prefix = Self::strip_version_suffix(source_prefix);
            let version = Self::next_duplicate_version(base_prefix, terrain_name, existing);
            format!("{}_v{}", base_prefix, version)
        } else {
            let custom = requested_trimmed
                .split('.')
                .next()
                .map(str::trim)
                .unwrap_or_default();
            if custom.is_empty() {
                let base_prefix = Self::strip_version_suffix(source_prefix);
                let version = Self::next_duplicate_version(base_prefix, terrain_name, existing);
                format!("{}_v{}", base_prefix, version)
            } else {
                custom.to_string()
            }
        };

        if candidate_prefix.contains(['\\', '/']) {
            return Err("Mission name cannot contain path separators.".to_string());
        }
        if candidate_prefix == "." || candidate_prefix == ".." {
            return Err("Mission name is invalid.".to_string());
        }

        let requested_folder = format!("{}.{}", candidate_prefix, terrain_name);
        if existing
            .iter()
            .any(|m| m.folder_name.eq_ignore_ascii_case(&requested_folder))
        {
            let version_base = Self::strip_version_suffix(&candidate_prefix).to_string();
            let version = Self::next_duplicate_version(&version_base, terrain_name, existing);
            candidate_prefix = format!("{}_v{}", version_base, version);
        }

        Ok(candidate_prefix)
    }

    fn next_duplicate_version(
        base_prefix: &str,
        terrain_name: &str,
        existing: &[EditorMission],
    ) -> u32 {
        existing
            .iter()
            .filter_map(|mission| {
                let (prefix, terrain) = Self::split_mission_folder_name(&mission.folder_name)?;
                if !terrain.eq_ignore_ascii_case(terrain_name) {
                    return None;
                }
                let (stem, suffix) = prefix.rsplit_once("_v")?;
                if !stem.eq_ignore_ascii_case(base_prefix) {
                    return None;
                }
                suffix.parse::<u32>().ok()
            })
            .max()
            .unwrap_or(0)
            .saturating_add(1)
    }

    fn copy_directory_recursive(source: &Path, target: &Path) -> Result<(), String> {
        if !source.is_dir() {
            return Err(format!(
                "Mission source path is not a directory: {}",
                source.display()
            ));
        }

        fs::create_dir_all(target)
            .map_err(|err| format!("Failed to create {}: {}", target.display(), err))?;
        let entries = fs::read_dir(source)
            .map_err(|err| format!("Failed to read {}: {}", source.display(), err))?;

        for entry in entries {
            let entry = entry.map_err(|err| format!("Failed to read directory entry: {}", err))?;
            let source_path = entry.path();
            let target_path = target.join(entry.file_name());
            if source_path.is_dir() {
                Self::copy_directory_recursive(source_path.as_path(), target_path.as_path())?;
            } else {
                fs::copy(source_path.as_path(), target_path.as_path()).map_err(|err| {
                    format!(
                        "Failed to copy {} to {}: {}",
                        source_path.display(),
                        target_path.display(),
                        err
                    )
                })?;
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests;
