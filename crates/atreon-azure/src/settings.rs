//! Connection settings, one file per instance.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{AzureError, files};

const FILE: &str = "azure-devops.json";
const MAX_FILE_BYTES: u64 = 16 * 1024;

/// How to reach one Azure DevOps project.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Settings {
    /// The organization name, as in `https://dev.azure.com/<organization>`.
    pub organization: String,
    /// The project name.
    pub project: String,
    /// Personal access token with the Work Items (Read & write) scope.
    pub pat: String,
}

// Never print the token, even in debug output.
impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Settings")
            .field("organization", &self.organization)
            .field("project", &self.project)
            .field("pat", &"<hidden>")
            .finish()
    }
}

/// What the UI may see: everything but the token.
#[derive(Debug, Clone, Serialize)]
pub struct SettingsStatus {
    pub organization: String,
    pub project: String,
    pub token_set: bool,
}

impl Settings {
    /// `<data_dir>/integrations/azure-devops.json`.
    pub fn path(data_dir: &Path) -> PathBuf {
        data_dir.join("integrations").join(FILE)
    }

    /// The saved settings, or `None` when Azure DevOps is not set up.
    pub fn load(data_dir: &Path) -> Result<Option<Self>, AzureError> {
        let path = Self::path(data_dir);
        let Some(bytes) = files::read_small(&path, MAX_FILE_BYTES)? else {
            return Ok(None);
        };
        let settings: Self = serde_json::from_slice(&bytes)
            .map_err(|e| AzureError::Invalid(format!("{}: {e}", path.display())))?;
        settings.validate()?;
        Ok(Some(settings))
    }

    /// Like [`Settings::load`], but missing settings are an error.
    pub fn require(data_dir: &Path) -> Result<Self, AzureError> {
        Self::load(data_dir)?.ok_or(AzureError::NotConfigured)
    }

    pub fn save(&self, data_dir: &Path) -> Result<(), AzureError> {
        self.validate()?;
        let path = Self::path(data_dir);
        files::private_dir(path.parent().unwrap_or(data_dir))?;
        let json =
            serde_json::to_vec_pretty(self).map_err(|e| AzureError::Invalid(e.to_string()))?;
        files::write_atomic(&path, &json)
    }

    /// Forgets the settings, token included.
    pub fn remove(data_dir: &Path) -> Result<(), AzureError> {
        files::remove(&Self::path(data_dir))
    }

    pub fn status(&self) -> SettingsStatus {
        SettingsStatus {
            organization: self.organization.clone(),
            project: self.project.clone(),
            token_set: !self.pat.is_empty(),
        }
    }

    /// Accepts an organization name or its URL
    /// (`https://dev.azure.com/<org>` or `https://<org>.visualstudio.com`).
    pub fn normalize_organization(input: &str) -> String {
        let s = input.trim().trim_end_matches('/');
        if let Some(rest) = s
            .strip_prefix("https://dev.azure.com/")
            .or_else(|| s.strip_prefix("http://dev.azure.com/"))
        {
            return rest.split('/').next().unwrap_or_default().to_owned();
        }
        if let Some(host) = s.strip_prefix("https://")
            && let Some(org) = host
                .split('/')
                .next()
                .and_then(|h| h.strip_suffix(".visualstudio.com"))
        {
            return org.to_owned();
        }
        s.to_owned()
    }

    pub fn validate(&self) -> Result<(), AzureError> {
        let org = &self.organization;
        // Organization names: letters, digits and hyphens, not at the ends.
        if org.is_empty()
            || org.len() > 50
            || org.starts_with('-')
            || org.ends_with('-')
            || !org.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        {
            return Err(AzureError::Invalid(format!(
                "\"{org}\" is not an Azure DevOps organization name (letters, digits and hyphens)"
            )));
        }
        let project = self.project.trim();
        if project.is_empty()
            || project.len() > 64
            || project != self.project
            || project
                .chars()
                .any(|c| c.is_control() || "/\\?#%*:<>|\"".contains(c))
        {
            return Err(AzureError::Invalid(format!(
                "\"{}\" is not an Azure DevOps project name",
                self.project
            )));
        }
        let pat = &self.pat;
        if pat.is_empty() || pat.len() > 512 || !pat.chars().all(|c| c.is_ascii_graphic()) {
            return Err(AzureError::Invalid(
                "the personal access token is empty or has characters a token cannot have".into(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn settings() -> Settings {
        Settings {
            organization: "contoso".into(),
            project: "Web App".into(),
            pat: "abc123".into(),
        }
    }

    #[test]
    fn saves_privately_and_hides_the_token() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(Settings::load(tmp.path()).unwrap().is_none());
        settings().save(tmp.path()).unwrap();
        let path = Settings::path(tmp.path());
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let dir_mode = std::fs::metadata(path.parent().unwrap())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(dir_mode & 0o777, 0o700);
        assert_eq!(Settings::load(tmp.path()).unwrap(), Some(settings()));
        assert!(!format!("{:?}", settings()).contains("abc123"));
        Settings::remove(tmp.path()).unwrap();
        assert!(Settings::load(tmp.path()).unwrap().is_none());
    }

    #[test]
    fn validates_names() {
        let with = |org: &str, project: &str| Settings {
            organization: org.into(),
            project: project.into(),
            pat: "x".into(),
        };
        assert!(with("contoso", "Web App").validate().is_ok());
        assert!(with("-bad", "Web").validate().is_err());
        assert!(with("contoso", "a/b").validate().is_err());
        assert!(with("contoso", " Web").validate().is_err());
        assert_eq!(
            Settings::normalize_organization("https://dev.azure.com/contoso/"),
            "contoso"
        );
        assert_eq!(
            Settings::normalize_organization("https://contoso.visualstudio.com"),
            "contoso"
        );
        assert_eq!(Settings::normalize_organization(" contoso "), "contoso");
    }
}
