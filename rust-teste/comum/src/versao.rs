//! Tags públicas do WacOS. Um espelho atrasado nunca deve oferecer um downgrade.
pub fn build(tag: &str) -> Option<u64> {
    let n = tag.trim().strip_prefix("build-")?;
    if !n.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    n.parse().ok()
}

pub fn newer(candidate: &str, installed: &str) -> bool {
    matches!((build(candidate), build(installed)), (Some(next), Some(now)) if next > now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compare_builds_numerically() {
        assert!(newer("build-100", "build-99"));
        assert!(!newer("build-69", "build-70"));
        assert!(!newer("build-70", "build-70"));
        assert!(!newer("build-070", "build-70"));
    }

    #[test]
    fn malformed_versions_are_not_updates() {
        for tag in ["", "70", "build-", "build-+1", "build-80rc", "build-18446744073709551616"] {
            assert!(!newer(tag, "build-70"));
            assert!(!newer("build-70", tag));
        }
    }
}
