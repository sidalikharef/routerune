//! Compile-time artifact metadata only. No runtime host, user or environment
//! identifiers, configuration, route state or network inspection.
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct BuildIdentity {
    pub app_id: &'static str,
    pub version: &'static str,
    pub revision: Option<&'static str>,
    pub platform: &'static str,
    pub architecture: &'static str,
    pub build_mode: &'static str,
}
fn valid_revision(revision: &str) -> bool {
    revision.len() == 40
        && revision
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
impl BuildIdentity {
    pub fn current() -> Self {
        Self {
            app_id: "cc.sidalikharef.RouteRune",
            version: env!("CARGO_PKG_VERSION"),
            // Only a valid compile-time full Git SHA is shown. Local builds
            // without explicit build revision are honestly labeled unknown.
            revision: option_env!("ROUTERUNE_BUILD_REVISION").filter(|s| valid_revision(s)),
            platform: std::env::consts::OS,
            architecture: std::env::consts::ARCH,
            build_mode: if cfg!(debug_assertions) {
                "debug"
            } else {
                "release"
            },
        }
    }
    pub fn json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }
    pub fn revision_label(&self) -> String {
        match self.revision.filter(|revision| valid_revision(revision)) {
            Some(revision) => format!("Revision: {} (full SHA in copy)", &revision[..12]),
            None => "Revision unknown · local build".into(),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_full_lowercase_compile_time_revision_is_accepted() {
        assert!(valid_revision("0123456789abcdef0123456789abcdef01234567"));
        for invalid in [
            "",
            "abc",
            "0123456789abcdef0123456789abcdef0123456G",
            "/private/home/path",
            "0123456789ABCDEF0123456789ABCDEF01234567",
        ] {
            assert!(!valid_revision(invalid));
        }
        let mut identity = BuildIdentity::current();
        identity.revision = None;
        assert_eq!(identity.revision_label(), "Revision unknown · local build");
        let json: serde_json::Value = serde_json::from_str(&identity.json().unwrap()).unwrap();
        assert_eq!(json["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(json["platform"], std::env::consts::OS);
        assert_eq!(json["architecture"], std::env::consts::ARCH);
        assert!(json["revision"].is_null());
        assert_eq!(json.as_object().unwrap().len(), 6);
    }
}
