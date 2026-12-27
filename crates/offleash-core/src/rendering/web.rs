//! Pages of a web app, before and now.

pub mod version;

use std::path::Path;

use crate::git::GitError;
use crate::settings::{RenderingSettings, WebApp};
use crate::trust::{find_repository, is_at};

/// The app of this repository, when the user set one up.
pub fn find_web_app(root: &Path, settings: &RenderingSettings) -> Result<Option<WebApp>, GitError> {
    let repository = find_repository(root)?;
    let mut apps = settings.web.apps.iter();
    Ok(apps
        .find(|app| is_at(&app.repository, &repository))
        .cloned())
}
