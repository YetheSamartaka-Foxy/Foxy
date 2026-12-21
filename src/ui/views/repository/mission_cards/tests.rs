use super::*;
use crate::core::arma3_profiles::Arma3Profile;
use crate::ui::types::Repository;
use eframe::egui::accesskit::{Action, Node, Toggled};
use std::path::PathBuf;
use std::time::SystemTime;

const PROFILE: &str = "Tester";

fn mission(name: &str) -> EditorMission {
    let folder_name = format!("{name}.Altis");
    let path = PathBuf::from("profile").join("missions").join(&folder_name);
    EditorMission {
        display_name: name.to_string(),
        shared_title: None,
        world_name: "Altis".to_string(),
        folder_name,
        root_folder_name: "missions".to_string(),
        relative_parent: PathBuf::new(),
        sqm_path: path.join("mission.sqm"),
        path,
        is_multiplayer: false,
        author: None,
        game_type: None,
        max_players: None,
        last_modified: SystemTime::UNIX_EPOCH,
    }
}

struct Harness {
    ctx: egui::Context,
    app: Foxy,
}

impl Harness {
    fn new(missions: &[&str]) -> Self {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut app = Foxy::new_headless(&ctx);
        app.repository_view_state.repositories = vec![Repository::default()];
        app.detected_arma3_profiles = vec![Arma3Profile {
            name: PROFILE.to_string(),
            path: PathBuf::from("profile"),
            is_default: true,
        }];
        app.detected_active_arma3_profile = None;
        let mut harness = Self { ctx, app };
        harness.refresh(missions.iter().map(|name| mission(name)).collect());
        harness
    }

    fn refresh(&mut self, missions: Vec<EditorMission>) {
        self.app.cached_missions = Some(CachedMissionList {
            profile_name: PROFILE.to_string(),
            missions,
            scanned_at: Instant::now(),
        });
    }

    fn rows(&mut self, events: Vec<egui::Event>) -> Vec<Node> {
        let app = &mut self.app;
        let mut output = self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 700.0),
                )),
                events,
                ..Default::default()
            },
            |ui| app.render_editor_missions_section(ui, 0, None),
        );
        output.textures_delta.clear();
        output
            .platform_output
            .accesskit_update
            .map(|update| update.nodes.into_iter().map(|(_, node)| node).collect())
            .unwrap_or_default()
    }

    fn click(&mut self, label: &str) {
        self.rows(Vec::new());
        let row = self
            .rows(Vec::new())
            .into_iter()
            .find(|node| node.label() == Some(label) && node.supports_action(Action::Click))
            .unwrap_or_else(|| panic!("no row {label}"));
        let bounds = row.bounds().expect("row bounds");
        let pos = egui::pos2(bounds.x0 as f32 + 20.0, bounds.y0 as f32 + 10.0);
        for pressed in [true, false] {
            self.rows(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
    }

    fn selected(&mut self) -> Vec<String> {
        self.rows(Vec::new());
        self.rows(Vec::new())
            .iter()
            .filter(|node| {
                node.is_selected() == Some(true) || node.toggled() == Some(Toggled::True)
            })
            .filter_map(|node| node.label().map(str::to_string))
            .collect()
    }
}

#[test]
fn selection_stays_on_its_mission_when_a_refresh_reorders_the_list() {
    let mut harness = Harness::new(&["newest", "chosen", "oldest"]);
    harness.click("chosen");
    assert_eq!(harness.selected(), ["chosen"]);

    harness.refresh(["oldest", "newest", "chosen"].map(mission).to_vec());
    assert_eq!(harness.selected(), ["chosen"]);

    harness.refresh(["oldest", "newest"].map(mission).to_vec());
    assert!(harness.selected().is_empty());
    assert_eq!(harness.app.repository_selection, None);
}

#[test]
fn a_shared_title_is_announced_and_searchable() {
    let mut harness = Harness::new(&["plain"]);
    let mut templated = mission("strike_1");
    templated.shared_title = Some("Template".to_string());
    harness.refresh(vec![mission("plain"), templated]);

    harness.click("strike_1, Template");
    assert_eq!(harness.selected(), ["strike_1, Template"]);

    harness.app.editor_mission_search = "templ".to_string();
    harness.rows(Vec::new());
    let labels: Vec<_> = harness
        .rows(Vec::new())
        .iter()
        .filter_map(|node| node.label().map(str::to_string))
        .collect();
    assert!(labels.iter().any(|label| label == "strike_1, Template"));
    assert!(!labels.iter().any(|label| label == "plain"));
}

#[test]
fn deleting_a_mission_clears_only_its_own_selection() {
    let profile = tempfile::tempdir().unwrap();
    let mut harness = Harness::new(&[]);
    harness.app.detected_arma3_profiles[0].path = profile.path().to_path_buf();
    for name in ["doomed", "chosen"] {
        let folder = profile
            .path()
            .join("missions")
            .join(format!("{name}.Altis"));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("mission.sqm"), "").unwrap();
    }
    harness.app.cached_missions = None;
    let missions = harness.app.get_or_scan_missions(PROFILE);
    let find = |name: &str| {
        missions
            .iter()
            .find(|mission| mission.display_name == name)
            .unwrap()
            .clone()
    };
    let chosen = Some(RepositorySelection::Mission(find("chosen").path));
    let pending = |name: &str| PendingMissionDeleteState {
        repo_idx: 0,
        profile_name: PROFILE.to_string(),
        mission: find(name),
        error: None,
    };

    harness.app.repository_selection = chosen.clone();
    harness
        .app
        .delete_mission_from_pending(&pending("doomed"))
        .unwrap();
    assert_eq!(harness.app.repository_selection, chosen);

    harness
        .app
        .delete_mission_from_pending(&pending("chosen"))
        .unwrap();
    assert_eq!(harness.app.repository_selection, None);
}
