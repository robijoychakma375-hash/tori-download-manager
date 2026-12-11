//! Pure, platform-agnostic process ownership policy & Windows canonical path matching.
//! Keeps termination decisions fail-closed against basename spoofing, path traversal,
//! substring collisions, reparse points, cross-user sessions, and PID reuse races.

/// Distinct exit codes communicated back to NSIS hooks (fail-closed on non-zero).
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardExitCode {
    Success = 0,
    InvalidArguments = 10,
    UnsafeInstallPath = 20,
    CrossUserOwnedLock = 30,
    UncertainIdentityOrAccessDenied = 31,
    ForeignUpstreamBasenameProtected = 32,
    GracefulShutdownTimeout = 33,
    TerminateFailed = 34,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardMode {
    PreInstall,
    PostInstall,
    PreUninstall,
}

impl GuardMode {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "preinstall" => Some(Self::PreInstall),
            "postinstall" => Some(Self::PostInstall),
            "preuninstall" => Some(Self::PreUninstall),
            _ => None,
        }
    }

    pub fn expected_relative_targets(&self) -> &'static [&'static str] {
        match self {
            Self::PreInstall => &[
                "tori-download-manager.exe",
                r"bin\tdm-native-host.exe",
                r"bin\tdm-cli.exe",
                "tdm-native-host.exe",
            ],
            Self::PostInstall => &["tori-download-manager.exe"],
            Self::PreUninstall => &[
                "tori-download-manager.exe",
                r"bin\tdm-native-host.exe",
                r"bin\tdm-cli.exe",
                "tdm-native-host.exe",
            ],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileIdentity {
    pub volume_serial: u32,
    pub file_index_high: u32,
    pub file_index_low: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetSpec {
    pub relative_path: String,
    pub basename_lower: String,
    pub canonical_path_lower: String,
    pub disk_file_id: Option<FileIdentity>,
    pub disk_is_reparse: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CandidateSnapshot {
    pub pid: u32,
    pub basename_lower: String,
    pub same_user_sid: Option<bool>,
    pub access_denied: bool,
    pub exited_already: bool,
    pub creation_time_initial: Option<u64>,
    pub creation_time_reverified: Option<u64>,
    pub canonical_image_path: Option<String>,
    pub image_file_id: Option<FileIdentity>,
    pub image_is_reparse: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CandidateDecision {
    IgnoreExistedOrNonTarget,
    IgnoreUnrelatedOutsideInstallDir,
    IgnoreOtherUserOutsideInstallDir,
    TerminateVerifiedOwned { relative_path: String },
    FailClosedForeignUpstreamCollision,
    FailClosedOtherUserInsideInstallDir,
    FailClosedPidReused,
    FailClosedReparseOrUncPath,
    FailClosedAccessDeniedOrUncertain,
}

/// Normalizes a Win32 DOS path into canonical lowercase form without trailing backslashes
/// (except drive root `c:\`). Rejects empty, relative, or UNC network paths.
pub fn normalize_win_dos_path(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("empty path");
    }
    let replaced = trimmed.replace('/', "\\");
    let stripped = if let Some(rest) = replaced.strip_prefix(r"\\?\UNC\") {
        let _ = rest;
        return Err("UNC network paths are rejected");
    } else if let Some(rest) = replaced.strip_prefix(r"\\?\") {
        rest
    } else if replaced.starts_with(r"\\") {
        return Err("UNC network paths are rejected");
    } else {
        replaced.as_str()
    };

    let bytes = stripped.as_bytes();
    if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' || bytes[2] != b'\\' {
        return Err("path must be an absolute local DOS drive path");
    }

    let mut clean = String::with_capacity(stripped.len());
    let mut prev_slash = false;
    for ch in stripped.chars() {
        if ch == '\\' {
            if !prev_slash {
                clean.push('\\');
                prev_slash = true;
            }
        } else {
            prev_slash = false;
            for lc in ch.to_lowercase() {
                clean.push(lc);
            }
        }
    }

    while clean.len() > 3 && clean.ends_with('\\') {
        clean.pop();
    }
    Ok(clean)
}

pub fn join_canonical_win_path(base_normalized: &str, relative: &str) -> Result<String, &'static str> {
    let base = normalize_win_dos_path(base_normalized)?;
    let rel = relative.trim().replace('/', "\\").to_lowercase();
    let rel = rel.trim_start_matches('\\');
    if rel.is_empty() {
        return Err("empty relative path");
    }
    if base.ends_with('\\') {
        Ok(format!("{}{}", base, rel))
    } else {
        Ok(format!("{}\\{}", base, rel))
    }
}

pub fn is_within_dir_boundary(canonical_file: &str, canonical_dir: &str) -> bool {
    if canonical_file == canonical_dir {
        return false;
    }
    let prefix = if canonical_dir.ends_with('\\') {
        canonical_dir.to_string()
    } else {
        format!("{}\\", canonical_dir)
    };
    canonical_file.starts_with(&prefix)
}

pub fn basename_lower(path_str: &str) -> String {
    let normalized = path_str.replace('/', "\\");
    normalized
        .rsplit('\\')
        .next()
        .unwrap_or(&normalized)
        .to_ascii_lowercase()
}

pub fn build_target_specs(
    canonical_install_dir: &str,
    rel_paths: &[&str],
) -> Result<Vec<TargetSpec>, &'static str> {
    let base = normalize_win_dos_path(canonical_install_dir)?;
    let mut specs = Vec::with_capacity(rel_paths.len());
    for rel in rel_paths {
        let joined = join_canonical_win_path(&base, rel)?;
        specs.push(TargetSpec {
            relative_path: (*rel).to_string(),
            basename_lower: basename_lower(rel),
            canonical_path_lower: joined,
            disk_file_id: None,
            disk_is_reparse: false,
        });
    }
    Ok(specs)
}

/// Fail-closed classifier answering whether a discovered process snapshot is strictly
/// owned by the exact canonical installation directory for safe shutdown/termination.
pub fn evaluate_candidate(
    canonical_install_dir: &str,
    specs: &[TargetSpec],
    upstream_guard_basenames: &[String],
    cand: &CandidateSnapshot,
) -> CandidateDecision {
    if cand.exited_already {
        return CandidateDecision::IgnoreExistedOrNonTarget;
    }

    let candidate_base = cand.basename_lower.as_str();
    let matches_target_basename = specs.iter().any(|s| s.basename_lower == candidate_base);
    let matches_upstream_guard = upstream_guard_basenames
        .iter()
        .any(|b| b.eq_ignore_ascii_case(candidate_base));

    if !matches_target_basename && !matches_upstream_guard {
        return CandidateDecision::IgnoreExistedOrNonTarget;
    }

    if cand.image_is_reparse {
        return CandidateDecision::FailClosedReparseOrUncPath;
    }

    let normalized_img = match cand.canonical_image_path.as_deref() {
        Some(raw) => match normalize_win_dos_path(raw) {
            Ok(p) => Some(p),
            Err(_) => return CandidateDecision::FailClosedReparseOrUncPath,
        },
        None => None,
    };

    if cand.access_denied {
        if let (Some(img), Some(false)) = (&normalized_img, cand.same_user_sid) {
            if !is_within_dir_boundary(img, canonical_install_dir) {
                return CandidateDecision::IgnoreOtherUserOutsideInstallDir;
            }
            return CandidateDecision::FailClosedOtherUserInsideInstallDir;
        }
        return CandidateDecision::FailClosedAccessDeniedOrUncertain;
    }

    // Verify PID creation time stability across discovery handle & action handle.
    match (cand.creation_time_initial, cand.creation_time_reverified) {
        (Some(t1), Some(t2)) if t1 == t2 => {}
        (Some(_), Some(_)) => return CandidateDecision::FailClosedPidReused,
        _ => return CandidateDecision::FailClosedAccessDeniedOrUncertain,
    }

    let img_path = match normalized_img {
        Some(p) => p,
        None => return CandidateDecision::FailClosedAccessDeniedOrUncertain,
    };

    let matched_spec = specs.iter().find(|spec| {
        spec.canonical_path_lower == img_path && is_within_dir_boundary(&img_path, canonical_install_dir)
    });

    match (cand.same_user_sid, matched_spec) {
        (Some(false), Some(_)) => CandidateDecision::FailClosedOtherUserInsideInstallDir,
        (Some(false), None) => CandidateDecision::IgnoreOtherUserOutsideInstallDir,
        (None, _) => CandidateDecision::FailClosedAccessDeniedOrUncertain,
        (Some(true), Some(spec)) => {
            if spec.disk_is_reparse {
                return CandidateDecision::FailClosedReparseOrUncPath;
            }
            if let (Some(expected_id), Some(live_id)) = (spec.disk_file_id, cand.image_file_id) {
                if expected_id != live_id {
                    return CandidateDecision::FailClosedAccessDeniedOrUncertain;
                }
            }
            CandidateDecision::TerminateVerifiedOwned {
                relative_path: spec.relative_path.clone(),
            }
        }
        (Some(true), None) => {
            if matches_upstream_guard {
                CandidateDecision::FailClosedForeignUpstreamCollision
            } else {
                CandidateDecision::IgnoreUnrelatedOutsideInstallDir
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_specs(install_dir: &str) -> Vec<TargetSpec> {
        let mut specs = build_target_specs(install_dir, GuardMode::PreInstall.expected_relative_targets()).unwrap();
        specs[0].disk_file_id = Some(FileIdentity { volume_serial: 1, file_index_high: 0, file_index_low: 101 });
        specs[1].disk_file_id = Some(FileIdentity { volume_serial: 1, file_index_high: 0, file_index_low: 102 });
        specs[2].disk_file_id = Some(FileIdentity { volume_serial: 1, file_index_high: 0, file_index_low: 103 });
        specs
    }

    #[test]
    fn nsis_01_terminates_exact_owned_executable() {
        let dir = r"c:\users\ritud\appdata\local\tori download manager";
        let specs = base_specs(dir);
        let cand = CandidateSnapshot {
            pid: 4242,
            basename_lower: "tdm-native-host.exe".into(),
            same_user_sid: Some(true),
            access_denied: false,
            exited_already: false,
            creation_time_initial: Some(9000),
            creation_time_reverified: Some(9000),
            canonical_image_path: Some(r"\\?\C:\Users\ritud\AppData\Local\TORI Download Manager\bin\tdm-native-host.exe".into()),
            image_file_id: Some(FileIdentity { volume_serial: 1, file_index_high: 0, file_index_low: 102 }),
            image_is_reparse: false,
        };
        assert_eq!(
            evaluate_candidate(dir, &specs, &[], &cand),
            CandidateDecision::TerminateVerifiedOwned { relative_path: r"bin\tdm-native-host.exe".into() }
        );
    }

    #[test]
    fn nsis_02_ignores_same_name_outside_install_dir_and_protects_upstream_desktop() {
        let dir = r"c:\users\ritud\appdata\local\tori download manager";
        let specs = base_specs(dir);
        let other_host = CandidateSnapshot {
            pid: 5150,
            basename_lower: "tdm-native-host.exe".into(),
            same_user_sid: Some(true),
            access_denied: false,
            exited_already: false,
            creation_time_initial: Some(11),
            creation_time_reverified: Some(11),
            canonical_image_path: Some(r"F:\TORI\qa\run1\bin\tdm-native-host.exe".into()),
            image_file_id: None,
            image_is_reparse: false,
        };
        assert_eq!(
            evaluate_candidate(dir, &specs, &["tori-download-manager.exe".into()], &other_host),
            CandidateDecision::IgnoreUnrelatedOutsideInstallDir
        );

        let foreign_desktop = CandidateSnapshot {
            pid: 6060,
            basename_lower: "tori-download-manager.exe".into(),
            canonical_image_path: Some(r"F:\TORI\qa\run1\tori-download-manager.exe".into()),
            ..other_host
        };
        assert_eq!(
            evaluate_candidate(dir, &specs, &["tori-download-manager.exe".into()], &foreign_desktop),
            CandidateDecision::FailClosedForeignUpstreamCollision
        );
    }

    #[test]
    fn nsis_03_cross_user_isolation_and_same_dir_fail_closed() {
        let dir = r"c:\program files\tori download manager";
        let specs = base_specs(dir);
        let other_user_outside = CandidateSnapshot {
            pid: 7001,
            basename_lower: "tdm-native-host.exe".into(),
            same_user_sid: Some(false),
            access_denied: false,
            exited_already: false,
            creation_time_initial: Some(10),
            creation_time_reverified: Some(10),
            canonical_image_path: Some(r"C:\Users\bob\AppData\Local\TORI\bin\tdm-native-host.exe".into()),
            image_file_id: None,
            image_is_reparse: false,
        };
        assert_eq!(
            evaluate_candidate(dir, &specs, &["tori-download-manager.exe".into()], &other_user_outside),
            CandidateDecision::IgnoreOtherUserOutsideInstallDir
        );

        let other_user_inside = CandidateSnapshot {
            canonical_image_path: Some(r"C:\Program Files\TORI Download Manager\bin\tdm-native-host.exe".into()),
            ..other_user_outside
        };
        assert_eq!(
            evaluate_candidate(dir, &specs, &[], &other_user_inside),
            CandidateDecision::FailClosedOtherUserInsideInstallDir
        );
    }

    #[test]
    fn nsis_04_05_06_10_exited_reused_access_denied_uncertain() {
        let dir = r"c:\tori";
        let specs = base_specs(dir);
        let base = CandidateSnapshot {
            pid: 100,
            basename_lower: "tdm-cli.exe".into(),
            same_user_sid: Some(true),
            access_denied: false,
            exited_already: false,
            creation_time_initial: Some(500),
            creation_time_reverified: Some(500),
            canonical_image_path: Some(r"C:\tori\bin\tdm-cli.exe".into()),
            image_file_id: Some(FileIdentity { volume_serial: 1, file_index_high: 0, file_index_low: 103 }),
            image_is_reparse: false,
        };

        let exited = CandidateSnapshot { exited_already: true, ..base.clone() };
        assert_eq!(evaluate_candidate(dir, &specs, &[], &exited), CandidateDecision::IgnoreExistedOrNonTarget);

        let reused = CandidateSnapshot { creation_time_reverified: Some(501), ..base.clone() };
        assert_eq!(evaluate_candidate(dir, &specs, &[], &reused), CandidateDecision::FailClosedPidReused);

        let denied = CandidateSnapshot { access_denied: true, canonical_image_path: None, ..base.clone() };
        assert_eq!(evaluate_candidate(dir, &specs, &[], &denied), CandidateDecision::FailClosedAccessDeniedOrUncertain);

        let uncertain = CandidateSnapshot { same_user_sid: None, ..base };
        assert_eq!(evaluate_candidate(dir, &specs, &[], &uncertain), CandidateDecision::FailClosedAccessDeniedOrUncertain);
    }

    #[test]
    fn nsis_11_12_unicode_spaces_and_reparse_or_unc_rejected() {
        let dir = normalize_win_dos_path(r"C:\Users\Ritu Dev\TORI 测试\").unwrap();
        let specs = build_target_specs(&dir, &["tori-download-manager.exe"]).unwrap();
        let cand = CandidateSnapshot {
            pid: 99,
            basename_lower: "tori-download-manager.exe".into(),
            same_user_sid: Some(true),
            access_denied: false,
            exited_already: false,
            creation_time_initial: Some(1),
            creation_time_reverified: Some(1),
            canonical_image_path: Some(r"C:\Users\Ritu Dev\TORI 测试\tori-download-manager.exe".into()),
            image_file_id: None,
            image_is_reparse: false,
        };
        assert_eq!(
            evaluate_candidate(&dir, &specs, &[], &cand),
            CandidateDecision::TerminateVerifiedOwned { relative_path: "tori-download-manager.exe".into() }
        );

        let junction = CandidateSnapshot { image_is_reparse: true, ..cand.clone() };
        assert_eq!(evaluate_candidate(&dir, &specs, &[], &junction), CandidateDecision::FailClosedReparseOrUncPath);

        let unc = CandidateSnapshot { canonical_image_path: Some(r"\\server\share\tori-download-manager.exe".into()), ..cand };
        assert_eq!(evaluate_candidate(&dir, &specs, &[], &unc), CandidateDecision::FailClosedReparseOrUncPath);
    }
}
