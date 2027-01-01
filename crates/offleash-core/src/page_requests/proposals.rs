//! Setups of web apps that an agent filled in. They wait until the user decides.

use rusqlite::params;

use crate::database::DatabaseError;
use crate::page_requests::PageRequests;
use crate::settings::WebApp;

impl PageRequests {
    /// Takes the place of an earlier one for the same app.
    pub fn propose(&self, app: &WebApp) -> Result<(), DatabaseError> {
        let setup = serde_json::to_string(app).expect("a setup is plain data");
        self.0.execute(
            "INSERT OR REPLACE INTO proposed_web_apps (repository, folder, setup) VALUES (?1, ?2, ?3)",
            params![app.repository.to_string_lossy(), app.folder, setup],
        )?;
        Ok(())
    }

    /// Of all repositories.
    pub fn proposals(&self) -> Result<Vec<WebApp>, DatabaseError> {
        let mut statement = self
            .0
            .prepare("SELECT setup FROM proposed_web_apps ORDER BY repository, folder")?;
        let setups = statement.query_map([], |row| row.get::<_, String>(0))?;
        let mut proposals = Vec::new();
        for setup in setups {
            // An older Offleash can have written it.
            proposals.extend(serde_json::from_str(&setup?).ok());
        }
        Ok(proposals)
    }

    /// After the user decided about it. A newer one of the agent stays.
    pub fn forget_proposal(&self, app: &WebApp) -> Result<(), DatabaseError> {
        let setup = serde_json::to_string(app).expect("a setup is plain data");
        self.0.execute(
            "DELETE FROM proposed_web_apps WHERE repository = ?1 AND folder = ?2 AND setup = ?3",
            params![app.repository.to_string_lossy(), app.folder, setup],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    #[test]
    fn a_proposal_waits_until_the_user_decides_about_that_one() {
        let data = TempDir::new().unwrap();
        let requests = PageRequests::open(data.path()).unwrap();
        let app = |start: &str| WebApp {
            repository: "/shop".into(),
            folder: "web".to_owned(),
            install: Vec::new(),
            install_when_changed: Vec::new(),
            build: Vec::new(),
            build_when_changed: Vec::new(),
            built_folders: Vec::new(),
            browser: String::new(),
            start: vec![start.to_owned()],
            environment: Default::default(),
            address: "http://localhost".to_owned(),
            pages: vec!["/".to_owned()],
            deployed: Default::default(),
        };
        requests.propose(&app("npm")).unwrap();
        requests.propose(&app("yarn")).unwrap();
        assert_eq!(requests.proposals().unwrap(), [app("yarn")]);

        requests.forget_proposal(&app("npm")).unwrap();
        assert_eq!(requests.proposals().unwrap().len(), 1);
        requests.forget_proposal(&app("yarn")).unwrap();
        assert!(requests.proposals().unwrap().is_empty());
    }
}
