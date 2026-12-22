//! The MCP server that AI tools on this PC connect to.

use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::{io, thread};

use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{ServerCapabilities, ServerConfig};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ServerHandler, schemars, tool, tool_handler, tool_router};
use serde::Deserialize;
use thiserror::Error;

use crate::agent::describe;
use crate::comments::{CommentError, CommentStore, WorktreeKey};

const PATH: &str = "/mcp";
const INSTRUCTIONS: &str = include_str!("../agent-texts/server.md");

#[derive(Debug, Error)]
pub enum McpError {
    #[error("port {0} is not free: {1}")]
    PortTaken(u16, #[source] io::Error),
    #[error("the server could not start: {0}")]
    NotStarted(#[source] io::Error),
    #[error(transparent)]
    Comments(#[from] CommentError),
}

/// Starts the server for as long as the program runs, and tells where it listens.
/// Port 0 takes any free port.
pub fn start_server(port: u16, data_folder: &Path) -> Result<SocketAddr, McpError> {
    let store = Arc::new(Mutex::new(CommentStore::open(data_folder)?));
    // Never on the network: the comments and code are only for this PC.
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .map_err(|error| McpError::PortTaken(port, error))?;
    listener
        .set_nonblocking(true)
        .map_err(McpError::NotStarted)?;
    let address = listener.local_addr().map_err(McpError::NotStarted)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(McpError::NotStarted)?;

    // Browsers always name the website a request comes from, and no website is allowed.
    // Without sessions, an AI tool stays connected when Offleash restarts.
    let config = StreamableHttpServerConfig::default()
        .enforce_origin_validation()
        .with_legacy_session_mode(false)
        .with_json_response(true);
    let service = StreamableHttpService::new(
        move || Ok(OffleashTools(store.clone())),
        Arc::new(LocalSessionManager::default()),
        config,
    );
    let router = axum::Router::new().route_service(PATH, service);
    thread::spawn(move || {
        runtime.block_on(async {
            let listener = tokio::net::TcpListener::from_std(listener)?;
            axum::serve(listener, router).await
        })
    });
    Ok(address)
}

#[derive(Clone)]
struct OffleashTools(Arc<Mutex<CommentStore>>);

#[derive(Deserialize, schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct GetComments {
    /// The absolute path of the folder you are working in.
    folder: PathBuf,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct ResolveComment {
    /// The absolute path of the folder you are working in.
    folder: PathBuf,
    /// The number of the comment.
    id: i64,
    /// What you did about it, or the answer to the question, in one or two sentences for the user.
    answer: String,
}

#[tool_router]
impl OffleashTools {
    #[tool(
        description = "Reads the user's open review comments on the worktree you are working in."
    )]
    fn get_comments(
        &self,
        Parameters(GetComments { folder }): Parameters<GetComments>,
    ) -> Result<String, String> {
        let worktree = find_worktree(&folder)?;
        let mut store = self.store();
        store
            .take_unsent(&worktree, <[_]>::len)
            .map_err(|error| error.to_string())?;
        let comments = store
            .read_open(&worktree)
            .map_err(|error| error.to_string())?;
        if comments.is_empty() {
            return Ok("There are no open comments.".to_owned());
        }
        Ok(describe(&comments))
    }

    #[tool(
        description = "Marks a review comment as handled, after you did what it asks. The user sees your answer."
    )]
    fn resolve_comment(
        &self,
        Parameters(ResolveComment { folder, id, answer }): Parameters<ResolveComment>,
    ) -> Result<String, String> {
        let worktree = find_worktree(&folder)?;
        self.store()
            .resolve(&worktree, id, answer.trim())
            .map_err(|error| error.to_string())?;
        Ok(format!("Comment {id} is marked as handled."))
    }

    fn store(&self) -> MutexGuard<'_, CommentStore> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[tool_handler]
impl ServerHandler for OffleashTools {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_instructions(INSTRUCTIONS)
    }
}

fn find_worktree(folder: &Path) -> Result<WorktreeKey, String> {
    WorktreeKey::find(folder)
        .ok_or_else(|| format!("{} is not in a git worktree.", folder.display()))
}
