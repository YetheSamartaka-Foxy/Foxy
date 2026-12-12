use std::sync::atomic::{AtomicU8, Ordering};

use sysinfo::System;

static PRESSURE_OVERRIDE: AtomicU8 = AtomicU8::new(0);

pub(crate) fn set_pressure_override(pressure: Option<ResourcePressure>) {
    let encoded = match pressure {
        None => 0,
        Some(ResourcePressure::Normal) => 1,
        Some(ResourcePressure::Constrained) => 2,
        Some(ResourcePressure::Severe) => 3,
    };
    if PRESSURE_OVERRIDE.swap(encoded, Ordering::Relaxed) != encoded {
        match pressure {
            Some(pressure) => log::info!("Memory pressure forced to {pressure}"),
            None => log::info!("Memory pressure set to auto"),
        }
    }
}

fn pressure_override() -> Option<ResourcePressure> {
    match PRESSURE_OVERRIDE.load(Ordering::Relaxed) {
        1 => Some(ResourcePressure::Normal),
        2 => Some(ResourcePressure::Constrained),
        3 => Some(ResourcePressure::Severe),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ResourcePressure {
    Normal,
    Constrained,
    Severe,
}

const MIB: u64 = 1024 * 1024;
const GIB: u64 = 1024 * MIB;

fn available_pressure(available: u64) -> ResourcePressure {
    if available < 1536 * MIB {
        ResourcePressure::Severe
    } else if available < 4 * GIB {
        ResourcePressure::Constrained
    } else {
        ResourcePressure::Normal
    }
}

/// Windows commit accounting. Allocations fail once commit reaches the limit
/// (physical memory plus pagefile), even while physical memory is still free.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CommitCharge {
    pub(crate) limit: u64,
    pub(crate) available: u64,
}

/// Commit limit and remaining commit in bytes. Other platforms do not refuse
/// allocations at a system commit limit by default, so they report none.
#[cfg(windows)]
fn os_commit_charge() -> Option<(u64, u64)> {
    use std::mem::{size_of, zeroed};
    use winapi::um::sysinfoapi::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    // SAFETY: MEMORYSTATUSEX is plain data sized through `dwLength`, and
    // Windows only writes into it.
    unsafe {
        let mut status: MEMORYSTATUSEX = zeroed();
        status.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        (GlobalMemoryStatusEx(&mut status) != 0)
            .then_some((status.ullTotalPageFile, status.ullAvailPageFile))
    }
}

#[cfg(not(windows))]
fn os_commit_charge() -> Option<(u64, u64)> {
    None
}

impl CommitCharge {
    pub(crate) fn sample() -> Option<Self> {
        let (limit, available) = os_commit_charge()?;
        Some(Self { limit, available })
    }

    /// A limit at or below physical memory means no pagefile backs commit, so
    /// Windows cannot raise the limit by growing one.
    pub(crate) fn has_pagefile(&self, total_memory: u64) -> bool {
        self.limit > total_memory
    }

    pub(crate) fn summary(&self, total_memory: u64) -> String {
        format!(
            "commit_limit={} commit_available={} pagefile={}",
            format_bytes(self.limit),
            format_bytes(self.available),
            if total_memory == 0 {
                "<unknown>"
            } else if self.has_pagefile(total_memory) {
                "yes"
            } else {
                "none"
            }
        )
    }
}

impl std::fmt::Display for ResourcePressure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Normal => write!(f, "normal"),
            Self::Constrained => write!(f, "constrained"),
            Self::Severe => write!(f, "severe"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ResourceProfile {
    pub(crate) pressure: ResourcePressure,
    pub(crate) total_memory: u64,
    pub(crate) available_memory: u64,
    /// Logged only when commit is unknown; never a pressure input.
    pub(crate) used_swap: u64,
    pub(crate) commit: Option<CommitCharge>,
    pub(crate) pressure_overridden: bool,
}

impl ResourceProfile {
    pub(crate) fn sample() -> Self {
        let profile = match System::new() {
            Ok(mut system) => {
                system.refresh_memory();
                Self::from_memory(
                    system.total_memory(),
                    system.available_memory(),
                    system.used_swap(),
                )
            }
            Err(error) => {
                log::warn!("Memory information unavailable; using severe pressure limits: {error}");
                Self::from_memory(0, 0, 0)
            }
        };
        profile
            .with_commit(CommitCharge::sample())
            .with_pressure_override(pressure_override())
    }

    /// Commit only raises the tier without a pagefile: a pagefile Windows
    /// manages grows on demand, so its current limit understates the ceiling.
    fn with_commit(mut self, commit: Option<CommitCharge>) -> Self {
        if let Some(commit) = commit
            && self.total_memory != 0
            && !commit.has_pagefile(self.total_memory)
        {
            self.pressure = self.pressure.max(available_pressure(commit.available));
        }
        self.commit = commit;
        self
    }

    fn with_pressure_override(mut self, pressure: Option<ResourcePressure>) -> Self {
        if let Some(pressure) = pressure {
            self.pressure = pressure;
            self.pressure_overridden = true;
        }
        self
    }

    pub(crate) fn from_memory(total_memory: u64, available_memory: u64, used_swap: u64) -> Self {
        let installed = if total_memory <= 6 * GIB {
            ResourcePressure::Severe
        } else if total_memory <= 8704 * MIB {
            ResourcePressure::Constrained
        } else {
            ResourcePressure::Normal
        };

        Self {
            pressure: installed.max(available_pressure(available_memory)),
            total_memory,
            available_memory,
            used_swap,
            commit: None,
            pressure_overridden: false,
        }
    }

    pub(crate) fn summary(&self) -> String {
        let memory_available = self.total_memory != 0;
        let memory = |value| {
            if memory_available {
                format_bytes(value)
            } else {
                "<unknown>".to_string()
            }
        };
        let memory_detail = match self.commit {
            Some(commit) => commit.summary(self.total_memory),
            None => format!("swap_used={}", memory(self.used_swap)),
        };
        format!(
            "pressure={}{} total={} available={} {memory_detail}",
            self.pressure,
            if self.pressure_overridden {
                " (override)"
            } else {
                ""
            },
            memory(self.total_memory),
            memory(self.available_memory),
        )
    }
}

fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;

    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.2} GiB", bytes as f64 / GIB)
    } else if bytes >= 1024 * 1024 {
        format!("{:.2} MiB", bytes as f64 / MIB)
    } else if bytes >= 1024 {
        format!("{:.2} KiB", bytes as f64 / KIB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eight_gib_with_three_gib_available_is_constrained() {
        let profile =
            ResourceProfile::from_memory(8 * 1024 * 1024 * 1024, 3 * 1024 * 1024 * 1024, 0);
        assert_eq!(profile.pressure, ResourcePressure::Constrained);
    }

    #[test]
    fn very_low_available_memory_is_severe() {
        let profile = ResourceProfile::from_memory(16 * 1024 * 1024 * 1024, 1024 * 1024 * 1024, 0);
        assert_eq!(profile.pressure, ResourcePressure::Severe);
    }

    #[test]
    fn unavailable_memory_uses_severe_limits_and_reports_unknown() {
        let profile = ResourceProfile::from_memory(0, 0, 0);
        assert_eq!(profile.pressure, ResourcePressure::Severe);
        assert_eq!(
            profile.summary(),
            "pressure=severe total=<unknown> available=<unknown> swap_used=<unknown>"
        );
        assert!(
            profile
                .with_commit(commit(32, 1024))
                .summary()
                .ends_with("pagefile=<unknown>")
        );
    }

    #[test]
    fn swap_in_use_does_not_raise_the_pressure_while_memory_is_free() {
        const GIB: u64 = 1024 * 1024 * 1024;
        let roomy = ResourceProfile::from_memory(94 * GIB, 40 * GIB, 5 * GIB);
        assert_eq!(roomy.pressure, ResourcePressure::Normal);
        assert!(roomy.summary().ends_with("swap_used=5.00 GiB"));
        let small = ResourceProfile::from_memory(8 * GIB, 5 * GIB, 3 * GIB);
        assert_eq!(small.pressure, ResourcePressure::Constrained);
    }

    fn commit(limit_gib: u64, available_mib: u64) -> Option<CommitCharge> {
        Some(CommitCharge {
            limit: limit_gib * GIB,
            available: available_mib * MIB,
        })
    }

    #[test]
    fn low_commit_without_a_pagefile_raises_the_pressure() {
        let roomy = ResourceProfile::from_memory(32 * GIB, 20 * GIB, 0);
        assert_eq!(roomy.pressure, ResourcePressure::Normal);
        let pressure = |available_mib| roomy.with_commit(commit(31, available_mib)).pressure;
        assert_eq!(pressure(1024), ResourcePressure::Severe);
        assert_eq!(pressure(1535), ResourcePressure::Severe);
        assert_eq!(pressure(1536), ResourcePressure::Constrained);
        assert_eq!(pressure(3 * 1024), ResourcePressure::Constrained);
        assert_eq!(pressure(4 * 1024), ResourcePressure::Normal);
        assert_eq!(
            roomy.with_commit(commit(32, 1024)).pressure,
            ResourcePressure::Severe,
            "a limit equal to physical memory has no pagefile behind it"
        );
    }

    #[test]
    fn low_commit_with_a_pagefile_does_not_raise_the_pressure() {
        let roomy = ResourceProfile::from_memory(94 * GIB, 40 * GIB, 5 * GIB);
        let profile = roomy.with_commit(commit(99, 512));
        assert_eq!(profile.pressure, ResourcePressure::Normal);
        assert_eq!(profile.commit, commit(99, 512));
    }

    #[test]
    fn plenty_of_commit_never_lowers_the_physical_pressure() {
        let small = ResourceProfile::from_memory(8 * GIB, 3 * GIB, 0);
        assert_eq!(
            small.with_commit(commit(7, 6 * 1024)).pressure,
            ResourcePressure::Constrained
        );
        let starved = ResourceProfile::from_memory(16 * GIB, GIB, 0);
        assert_eq!(
            starved.with_commit(commit(15, 12 * 1024)).pressure,
            ResourcePressure::Severe
        );
        assert_eq!(small.with_commit(None).pressure, small.pressure);
    }

    #[test]
    fn summary_reports_commit_in_place_of_swap_when_known() {
        let profile = ResourceProfile::from_memory(32 * GIB, 20 * GIB, 5 * GIB);
        let no_pagefile = profile.with_commit(commit(31, 2 * 1024)).summary();
        assert_eq!(
            no_pagefile,
            "pressure=constrained total=32.00 GiB available=20.00 GiB \
             commit_limit=31.00 GiB commit_available=2.00 GiB pagefile=none"
        );
        assert!(!no_pagefile.contains("swap_used"));
        let pagefile = profile.with_commit(commit(40, 2 * 1024)).summary();
        assert!(
            pagefile.ends_with("commit_limit=40.00 GiB commit_available=2.00 GiB pagefile=yes")
        );
        assert!(profile.summary().ends_with("swap_used=5.00 GiB"));
    }

    #[test]
    fn an_override_wins_over_commit_pressure() {
        let profile = ResourceProfile::from_memory(32 * GIB, 20 * GIB, 0)
            .with_commit(commit(31, 512))
            .with_pressure_override(Some(ResourcePressure::Normal));
        assert_eq!(profile.pressure, ResourcePressure::Normal);
        assert!(profile.pressure_overridden);
    }

    #[cfg(windows)]
    #[test]
    fn windows_commit_is_sampled() {
        let commit = CommitCharge::sample().expect("GlobalMemoryStatusEx");
        assert!(commit.limit > 0);
        assert!(commit.available <= commit.limit);
        assert!(ResourceProfile::sample().commit.is_some());
    }

    #[cfg(not(windows))]
    #[test]
    fn commit_is_unknown_off_windows_and_swap_is_logged() {
        assert_eq!(CommitCharge::sample(), None);
        let profile = ResourceProfile::sample();
        assert_eq!(profile.commit, None);
        assert!(profile.summary().contains(" swap_used="));
    }

    #[test]
    fn an_override_replaces_the_sampled_pressure_and_says_so() {
        let sampled =
            ResourceProfile::from_memory(32 * 1024 * 1024 * 1024, 16 * 1024 * 1024 * 1024, 0);
        assert_eq!(sampled.with_pressure_override(None), sampled);
        let forced = sampled.with_pressure_override(Some(ResourcePressure::Severe));
        assert_eq!(forced.pressure, ResourcePressure::Severe);
        assert!(forced.summary().starts_with("pressure=severe (override) "));
    }

    #[test]
    fn healthy_memory_is_normal() {
        let profile =
            ResourceProfile::from_memory(32 * 1024 * 1024 * 1024, 16 * 1024 * 1024 * 1024, 0);
        assert_eq!(profile.pressure, ResourcePressure::Normal);
    }
}
