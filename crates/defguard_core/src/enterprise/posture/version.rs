use semver::Version;

/// Parses a version string leniently, accepting `MAJOR`, `MAJOR.MINOR`, or full
/// semver by zero-padding missing components. Strips a leading `v` prefix.
pub(super) fn parse_version_lenient(version_string: &str) -> Option<Version> {
    let s = version_string.strip_prefix('v').unwrap_or(version_string);
    if let Ok(v) = Version::parse(s) {
        return Some(v);
    }
    // Strip leading zeros from each component (semver rejects "22.04" due to "04").
    let normalize = |p: &str| -> String {
        p.parse::<u64>()
            .map_or_else(|_| p.to_owned(), |n| n.to_string())
    };
    let parts = s.splitn(3, '.').collect::<Vec<_>>();
    let padded = match parts.len() {
        1 => format!("{}.0.0", normalize(parts[0])),
        2 => format!("{}.{}.0", normalize(parts[0]), normalize(parts[1])),
        _ => {
            // Three parts present but standard parse failed; normalize each component.
            format!(
                "{}.{}.{}",
                normalize(parts[0]),
                normalize(parts[1]),
                normalize(parts[2])
            )
        }
    };
    Version::parse(&padded).ok()
}

/// Returns `Some(true)` when `actual >= required` (full semver), `Some(false)` when it is older,
/// and `None` when either string cannot be parsed.
pub(super) fn version_meets_minimum(
    required: &str,
    actual: &str,
    allow_prerelease: bool,
) -> Option<bool> {
    let req = parse_version_lenient(required)?;
    let mut act = parse_version_lenient(actual)?;
    if allow_prerelease {
        // Semver ranks prereleases below the matching stable release, e.g. 2.1.0-alpha < 2.1.0.
        // When prereleases are allowed, ignore that suffix so they satisfy the same minimum.
        act.pre = semver::Prerelease::EMPTY;
    }
    Some(act >= req)
}

/// Returns `Some(true)` when `actual`'s major version component is `>= required`,
/// `Some(false)` when it is older, and `None` when `actual` cannot be parsed.
///
/// `required` is a plain major version integer sourced directly from the DB
/// (the `min_os_version` / `min_kernel_version` columns). `actual` is a
/// client-reported version string parsed leniently — only its major component
/// is compared; minor and patch are ignored.
pub(super) fn major_version_meets_minimum(required: i32, actual: &str) -> Option<bool> {
    let mut s = actual;
    // Ignore everything after a dash. Needed for Linux kernel version matching.
    if let Some(index) = s.find('-') {
        s = &s[..index];
    }
    let act = parse_version_lenient(s)?;
    Some(act.major >= required as u64)
}

#[cfg(test)]
mod unit_tests {
    use super::*;

    #[test]
    fn version_meets_minimum_comparisons() {
        assert_eq!(version_meets_minimum("1.6.0", "1.6.0", false), Some(true));
        assert_eq!(version_meets_minimum("1.6.0", "1.7.0", false), Some(true));
        assert_eq!(version_meets_minimum("1.6.0", "1.5.9", false), Some(false));
        assert_eq!(version_meets_minimum("11", "11.0.0", false), Some(true));
        assert_eq!(version_meets_minimum("14.5", "14.4.1", false), Some(false));
        assert_eq!(version_meets_minimum("14.5", "14.5.0", false), Some(true));
    }

    #[test]
    fn version_meets_minimum_allows_prerelease() {
        assert_eq!(
            version_meets_minimum("14.5", "14.5.0-alpha", false),
            Some(false)
        );
        assert_eq!(
            version_meets_minimum("14.5", "14.5.0-alpha", true),
            Some(true)
        );
        assert_eq!(version_meets_minimum("2.1", "2.1.0", true), Some(true));
        assert_eq!(
            version_meets_minimum("2.1", "2.0.9-alpha", true),
            Some(false)
        );
        assert_eq!(
            version_meets_minimum("2.1", "2.1.0-alpha", true),
            Some(true)
        );
        assert_eq!(version_meets_minimum("2.1", "2.1.0", true), Some(true));
    }

    #[test]
    fn major_version_meets_minimum_comparisons() {
        // Same major — always pass regardless of minor/patch.
        assert_eq!(major_version_meets_minimum(22, "22.04"), Some(true));
        assert_eq!(major_version_meets_minimum(22, "22.99.1"), Some(true));
        // Higher major — pass.
        assert_eq!(major_version_meets_minimum(5, "6.0.0"), Some(true));
        // Lower major — fail.
        assert_eq!(major_version_meets_minimum(6, "5.15.0"), Some(false));
        assert_eq!(major_version_meets_minimum(23, "22.04"), Some(false));
        // Unparseable actual — None.
        assert_eq!(major_version_meets_minimum(22, "not-a-version"), None);
        // Fedora 44 kernel version
        assert_eq!(
            major_version_meets_minimum(7, "7.3.8-200.fc44-x86_64"),
            Some(true)
        );
    }

    #[test]
    fn parse_version_lenient_handles_short_forms() {
        assert!(parse_version_lenient("11").is_some());
        assert!(parse_version_lenient("14.5").is_some());
        assert!(parse_version_lenient("1.6.0").is_some());
        assert!(parse_version_lenient("v1.6.0").is_some());
        assert!(parse_version_lenient("not-a-version").is_none());
    }
}
