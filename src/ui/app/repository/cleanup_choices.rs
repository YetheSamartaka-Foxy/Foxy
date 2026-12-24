use crate::core::api::{CleanupPlanAddon, FileDiffKind, ModDiffSummary};
use crate::ui::app::Foxy;
use crate::ui::types::Repository;
use std::collections::HashSet;

impl Foxy {
    pub(in crate::ui::app) fn cleanup_plan_instance(repo: &Repository) -> (String, String) {
        (
            Self::normalize_repo_url(&repo.address),
            Self::repo_instance_path_key(&repo.path),
        )
    }

    /// A saved check has no prepared plan, so the removals it lists become the choices to keep
    /// or remove. Choices already made for the same repository instance survive.
    pub(in crate::ui::app) fn offer_listed_removals(&mut self, repo_index: usize) {
        let Some(repo) = self.repository_view_state.repositories.get(repo_index) else {
            return;
        };
        let instance = Self::cleanup_plan_instance(repo);
        let same_instance = self.cleanup_plan_repo.as_ref() == Some(&instance);
        let addons = listed_removals(&self.mod_diff_cache);
        self.skipped_cleanup_addons.retain(|key| {
            same_instance
                && addons
                    .iter()
                    .any(|addon| addon.addon_name.to_lowercase() == *key)
        });
        self.cleanup_plan_addons = addons;
        self.cleanup_plan_repo = Some(instance);
    }

    /// The addons whose extra files the user keeps in this repository instance.
    pub(in crate::ui::app) fn declined_cleanup_addons(&self, repo: &Repository) -> HashSet<String> {
        if self.cleanup_plan_repo.as_ref() == Some(&Self::cleanup_plan_instance(repo)) {
            self.skipped_cleanup_addons.clone()
        } else {
            HashSet::new()
        }
    }

    /// Addons, files and parts an update works on. Extra files the user keeps are no part of it.
    pub(in crate::ui::app) fn count_update_work(
        &self,
        repo_index: Option<usize>,
        mods: &[ModDiffSummary],
    ) -> (usize, usize, usize) {
        let declined = repo_index
            .and_then(|idx| self.repository_view_state.repositories.get(idx))
            .map(|repo| self.declined_cleanup_addons(repo))
            .unwrap_or_default();
        Self::summarize_pending_mod_updates(&without_declined_removals(mods, &declined))
    }

    /// The finished update remembered the kept files, so nothing is left to choose. Before that,
    /// the lists must still name declined addons, or a retry would remove their files.
    pub(in crate::ui::app) fn settle_cleanup_choices(&mut self, repo_index: usize) {
        if self.repository_view_state.selected_repository == Some(repo_index)
            && let Some(repo) = self.repository_view_state.repositories.get(repo_index)
        {
            let declined = self.declined_cleanup_addons(repo);
            self.set_mod_diff_cache(without_declined_removals(&self.mod_diff_cache, &declined));
        }
        self.cleanup_plan_repo = None;
        self.cleanup_plan_addons.clear();
        self.skipped_cleanup_addons.clear();
    }

    /// Extra files a finished update could not remove. Its final diff still lists them.
    pub(in crate::ui::app) fn unfinished_removal_count(&self, repo_index: usize) -> usize {
        self.repository_view_state
            .repositories
            .get(repo_index)
            .and_then(|repo| {
                self.pending_update_cache
                    .get(&Self::repo_instance_key(&repo.address, &repo.path))
            })
            .map_or(0, |mods| {
                mods.iter()
                    .filter(|addon| addon.only_removes_files())
                    .map(|addon| addon.files.len())
                    .sum()
            })
    }
}

fn without_declined_removals(
    mods: &[ModDiffSummary],
    declined: &HashSet<String>,
) -> Vec<ModDiffSummary> {
    let mut work = mods.to_vec();
    work.retain_mut(|addon| {
        if !declined.contains(&addon.name.to_lowercase()) {
            return true;
        }
        let only_removals = addon.only_removes_files();
        addon
            .files
            .retain(|file| file.change_kind != FileDiffKind::Deleted);
        !only_removals
    });
    work
}

fn listed_removals(mods: &[ModDiffSummary]) -> Vec<CleanupPlanAddon> {
    mods.iter()
        .filter_map(|addon| {
            let files: Vec<String> = addon
                .files
                .iter()
                .filter(|file| file.needs_update && file.change_kind == FileDiffKind::Deleted)
                .map(|file| format!("{}/{}", addon.name, file.name))
                .collect();
            (!files.is_empty()).then(|| CleanupPlanAddon {
                addon_name: addon.name.clone(),
                files,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::api::{FileDiffSummary, ProgressEvent, SyncMode};

    fn file(name: &str, needs_update: bool, change_kind: FileDiffKind) -> FileDiffSummary {
        FileDiffSummary {
            name: name.into(),
            needs_update,
            total_bytes: 0,
            changed_parts: 0,
            change_kind,
        }
    }

    fn addon(name: &str, files: Vec<FileDiffSummary>) -> ModDiffSummary {
        ModDiffSummary {
            name: name.into(),
            needs_update: true,
            total_bytes: 0,
            files,
        }
    }

    #[test]
    fn a_saved_check_offers_exactly_the_removals_it_lists() {
        let offered = listed_removals(&[
            addon(
                "@mod_01",
                vec![
                    file("addons/changed.pbo", true, FileDiffKind::Modified),
                    file("@mod_01/addons/nested.pbo", true, FileDiffKind::Deleted),
                    file("addons/settled.pbo", false, FileDiffKind::Deleted),
                ],
            ),
            addon("@mod_02", vec![file("new.pbo", true, FileDiffKind::Added)]),
        ]);

        assert_eq!(
            offered,
            vec![CleanupPlanAddon {
                addon_name: "@mod_01".into(),
                files: vec!["@mod_01/@mod_01/addons/nested.pbo".into()],
            }]
        );
    }

    const ALPHA: &str = "https://repo.example.invalid/RepoAlpha/";
    const BETA: &str = "https://repo.example.invalid/RepoBeta/";

    fn app_with_two_repositories() -> Foxy {
        let mut app = Foxy::new_headless(&eframe::egui::Context::default());
        app.repository_view_state.repositories = [ALPHA, BETA]
            .map(|address| Repository {
                address: address.into(),
                path: "R:/Mods/MainRepo".into(),
                ..Default::default()
            })
            .into();
        app
    }

    fn removal(name: &str) -> ModDiffSummary {
        addon(name, vec![file("extra.pbo", true, FileDiffKind::Deleted)])
    }

    fn running(app: &mut Foxy, mode: SyncMode, events: Vec<ProgressEvent>) {
        let (tx, rx) = tokio::sync::broadcast::channel(8);
        app.backend_progress_rx = Some(rx);
        app.syncing_repository = Some(0);
        app.current_sync_mode = Some(mode);
        for event in events {
            tx.send(event).unwrap();
        }
        app.poll_backend_progress();
    }

    fn declined(app: &Foxy) -> Vec<&str> {
        let mut names: Vec<&str> = app
            .skipped_cleanup_addons
            .iter()
            .map(String::as_str)
            .collect();
        names.sort_unstable();
        names
    }

    #[test]
    fn declined_addons_stay_declined_for_the_same_repository_only() {
        let mut app = app_with_two_repositories();
        app.set_mod_diff_cache(vec![removal("@Mod_01"), removal("@mod_02")]);
        app.offer_listed_removals(0);
        assert_eq!(app.cleanup_plan_addons.len(), 2);
        app.skipped_cleanup_addons
            .extend(["@mod_01".to_string(), "@mod_02".to_string()]);

        app.set_mod_diff_cache(vec![removal("@Mod_01")]);
        app.offer_listed_removals(0);
        assert_eq!(declined(&app), ["@mod_01"]);
        app.offer_listed_removals(1);
        assert!(declined(&app).is_empty());
    }

    #[test]
    fn a_running_update_never_forgets_a_declined_addon() {
        let mut app = app_with_two_repositories();
        app.set_mod_diff_cache(vec![removal("@mod_01"), removal("@mod_02")]);
        app.offer_listed_removals(0);
        app.skipped_cleanup_addons.insert("@mod_01".into());
        let removes_the_other_addon = || ProgressEvent::CleanupPlan {
            files: vec!["R:/Mods/MainRepo/@mod_02/extra.pbo".into()],
            addons: vec![CleanupPlanAddon {
                addon_name: "@mod_02".into(),
                files: vec!["R:/Mods/MainRepo/@mod_02/extra.pbo".into()],
            }],
        };

        running(
            &mut app,
            SyncMode::Download,
            vec![removes_the_other_addon()],
        );
        assert_eq!(app.cleanup_plan_addons.len(), 1);
        assert_eq!(declined(&app), ["@mod_01"]);
        running(
            &mut app,
            SyncMode::RemoteRefreshOnly,
            vec![removes_the_other_addon()],
        );
        assert!(declined(&app).is_empty(), "a new check asks again");
    }

    #[test]
    fn files_the_user_keeps_do_not_count_as_updated() {
        let mut app = app_with_two_repositories();
        let listed = vec![
            removal("@Mod_01"),
            removal("@mod_02"),
            addon(
                "@mod_03",
                vec![
                    file("extra.pbo", true, FileDiffKind::Deleted),
                    file("new.pbo", true, FileDiffKind::Added),
                ],
            ),
        ];
        app.set_mod_diff_cache(listed.clone());
        app.offer_listed_removals(0);
        app.skipped_cleanup_addons
            .extend(["@mod_01".to_string(), "@mod_03".to_string()]);

        running(
            &mut app,
            SyncMode::Download,
            vec![ProgressEvent::Diff {
                mods: listed.clone(),
            }],
        );
        let summary = app.download_summary.as_ref().unwrap();
        assert_eq!((summary.mods_updated, summary.files_updated), (2, 2));
        assert_eq!(app.count_update_work(Some(1), &listed), (3, 4, 0));

        // An update that failed here lists every addon again and still knows the choices.
        app.offer_listed_removals(0);
        assert_eq!(app.cleanup_plan_addons.len(), 3);
        assert_eq!(declined(&app), ["@mod_01", "@mod_03"]);

        app.repository_view_state.selected_repository = Some(0);
        app.settle_cleanup_choices(0);
        let shown: Vec<(&str, usize)> = app
            .mod_diff_cache
            .iter()
            .map(|addon| (addon.name.as_str(), addon.files.len()))
            .collect();
        assert_eq!(shown, [("@mod_02", 1), ("@mod_03", 1)]);
        assert!(declined(&app).is_empty() && app.cleanup_plan_addons.is_empty());
    }

    #[test]
    fn extra_files_an_update_could_not_remove_are_counted() {
        let mut app = app_with_two_repositories();
        running(
            &mut app,
            SyncMode::Download,
            vec![ProgressEvent::Diff {
                mods: vec![
                    removal("@mod_01"),
                    addon("@mod_02", vec![file("new.pbo", true, FileDiffKind::Added)]),
                ],
            }],
        );
        assert_eq!(app.unfinished_removal_count(0), 1);
        assert_eq!(app.unfinished_removal_count(1), 0);
        running(
            &mut app,
            SyncMode::Download,
            vec![ProgressEvent::Diff { mods: Vec::new() }],
        );
        assert_eq!(app.unfinished_removal_count(0), 0);
    }
}
