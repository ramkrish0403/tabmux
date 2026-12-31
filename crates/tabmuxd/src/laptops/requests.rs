//! What the window asks for on another laptop.
use super::link::FromLaptop;
use super::Laptops;
use crate::phone::messages::{FromDevice, SharedFile};
use crate::phone::new_tab::NewTab;
use std::sync::Arc;
use std::time::Duration;
use tabmux_protocol::files::ResolvedPreview;
use tabmux_protocol::{
    far_id, split_far_id, ClientRequest, FileDto, FolderDto, LaptopStatus, ListedFile,
    ResponsePayload, TermSize,
};
use tokio::sync::oneshot;
use uuid::Uuid;

/// A new tab waits for its shell, and a folder for the disk.
const PATIENCE: Duration = Duration::from_secs(12);
const STAYS: &str = "A tab stays on the computer it runs on.";

/// Something that the other laptop answers.
pub(super) struct Question {
    pub id: String,
    pub message: FromDevice,
    pub answer: Answer,
}

pub(super) type Answer = oneshot::Sender<Result<Success, String>>;

pub(super) enum Success {
    Done,
    /// The ID of the new tab.
    Opened(String),
    Folder(FolderDto),
    File(SharedFile),
    Files(Vec<ResolvedPreview>),
    Listed(Vec<ListedFile>),
}

/// Which question this answers, and how.
pub(super) fn answer(heard: FromLaptop) -> Option<(String, Result<Success, String>)> {
    Some(match heard {
        FromLaptop::Sent { id } => (id, Ok(Success::Done)),
        FromLaptop::Created { id, tab_id } => (id, Ok(Success::Opened(tab_id))),
        FromLaptop::Failed { id, reason } => (id, Err(reason)),
        FromLaptop::Folder {
            id,
            path,
            label,
            parent,
            folders,
        } => {
            let folder = FolderDto {
                path,
                label,
                parent,
                folders,
            };
            (id?, Ok(Success::Folder(folder)))
        }
        FromLaptop::NoFolder { id, reason } => (id?, Err(reason)),
        FromLaptop::File { id, file } => (id, Ok(Success::File(file))),
        FromLaptop::NoFile { id, reason } => (id, Err(reason)),
        FromLaptop::Found { id, files } => (id, Ok(Success::Files(files))),
        FromLaptop::Files { id, files } => (id, Ok(Success::Listed(files))),
        _ => return None,
    })
}

/// Requests of the window that another laptop has to do with.
pub enum Errand {
    /// Done at once, in the order they come.
    Quick(ClientRequest),
    /// The other laptop has to answer first. Nothing else should wait for that.
    Slow(ClientRequest),
}

impl Errand {
    /// Gives the request back if it is about this laptop.
    pub fn from(request: ClientRequest) -> Result<Self, ClientRequest> {
        use ClientRequest::*;
        let is_far = |id: &str| split_far_id(id).is_some();
        match &request {
            AttachTab { tab_id }
            | WriteInput { tab_id, .. }
            | ResizeTab { tab_id, .. }
            | UseTabHere { tab_id }
                if is_far(tab_id) =>
            {
                Ok(Self::Quick(request))
            }
            SelectWorkspace { workspace_id } | SelectTab { workspace_id, .. }
                if is_far(workspace_id) =>
            {
                Ok(Self::Quick(request))
            }
            ConnectLaptop { .. } | StopConnecting { .. } | ForgetLaptop { .. } => {
                Ok(Self::Quick(request))
            }
            RenameTab { tab_id, .. }
            | CloseTab { tab_id }
            | RestartTab { tab_id }
            | PinTab { tab_id, .. }
                if is_far(tab_id) =>
            {
                Ok(Self::Slow(request))
            }
            MoveTab {
                tab_id,
                workspace_id,
                ..
            } if is_far(tab_id) || is_far(workspace_id) => Ok(Self::Slow(request)),
            RenameWorkspace { workspace_id, .. }
            | CloseWorkspace { workspace_id }
            | CreateTab { workspace_id, .. }
            | ListFiles { workspace_id }
                if is_far(workspace_id) =>
            {
                Ok(Self::Slow(request))
            }
            CreateWorkspace {
                laptop_id: Some(_), ..
            }
            | ListFolder { .. }
            | FindFiles { .. }
            | GetFile { .. }
            | SetStayAwake {
                laptop_id: Some(_), ..
            } => Ok(Self::Slow(request)),
            OpenPreviewTab {
                workspace_id: Some(workspace_id),
                ..
            } if is_far(workspace_id) => Ok(Self::Slow(request)),
            _ => Err(request),
        }
    }
}

impl Laptops {
    pub async fn quick(self: &Arc<Self>, window: u64, request: ClientRequest) -> ResponsePayload {
        match self.do_quick(window, request).await {
            Ok(payload) => payload,
            Err(message) => ResponsePayload::Error { message },
        }
    }

    async fn do_quick(
        self: &Arc<Self>,
        window: u64,
        request: ClientRequest,
    ) -> Result<ResponsePayload, String> {
        match request {
            ClientRequest::AttachTab { tab_id } => {
                let (laptop, tab) = split(&tab_id)?;
                self.show(window, laptop, tab);
                // The picture comes as an event, like everything after it.
                return Ok(ResponsePayload::TabSnapshot {
                    tab_id,
                    data: Vec::new(),
                    sizes: Vec::new(),
                });
            }
            ClientRequest::WriteInput { tab_id, data } => {
                let (laptop, tab) = split(&tab_id)?;
                self.type_keys(laptop, tab, data);
            }
            ClientRequest::ResizeTab { tab_id, cols, rows } => {
                let (laptop, tab) = split(&tab_id)?;
                self.fit(window, laptop, tab, TermSize { cols, rows });
            }
            ClientRequest::UseTabHere { tab_id } => {
                let (laptop, tab) = split(&tab_id)?;
                self.take(laptop, tab).await;
            }
            ClientRequest::SelectWorkspace { workspace_id } => {
                self.select(&workspace_id, None).await?;
            }
            ClientRequest::SelectTab {
                workspace_id,
                tab_id,
            } => self.select(&workspace_id, Some(&tab_id)).await?,
            ClientRequest::ConnectLaptop { laptop_id } => {
                self.want_to_connect(&laptop_id, true).await;
            }
            ClientRequest::StopConnecting { laptop_id } => {
                self.want_to_connect(&laptop_id, false).await;
            }
            ClientRequest::ForgetLaptop { laptop_id } => {
                self.phone.forget_laptop(&laptop_id).await?;
            }
            _ => return Err("not possible on another laptop".into()),
        }
        Ok(ResponsePayload::Ok)
    }

    async fn want_to_connect(&self, laptop: &str, asking: bool) {
        self.with(laptop, |l| {
            // It already knows this one otherwise.
            if l.key.is_none() && l.asking != asking {
                l.asking = asking;
                l.code = None;
                l.status = Some(match asking {
                    true => LaptopStatus::Asking,
                    false => LaptopStatus::Found,
                });
                l.wake.notify_one();
            }
        });
        self.publish().await;
    }

    async fn select(&self, workspace_id: &str, tab_id: Option<&str>) -> Result<(), String> {
        let selected = self.manager.lock().await.select_far(workspace_id, tab_id)?;
        if let Some(tab_id) = selected {
            let (laptop, tab) = split(&tab_id)?;
            self.take(laptop, tab).await;
        }
        Ok(())
    }

    pub async fn slow(&self, request: ClientRequest) -> ResponsePayload {
        match self.do_slow(request).await {
            Ok(payload) => payload,
            Err(message) => ResponsePayload::Error { message },
        }
    }

    async fn do_slow(&self, request: ClientRequest) -> Result<ResponsePayload, String> {
        let id = Uuid::new_v4().to_string();
        let own = |far: &str| split(far).map(|(laptop, id)| (laptop.to_string(), id.to_string()));
        let (laptop, message) = match request {
            ClientRequest::RenameTab { tab_id, name } => {
                let (laptop, tab) = own(&tab_id)?;
                let (tab_id, workspace_id) = (Some(tab), None);
                let message = FromDevice::Rename {
                    id: id.clone(),
                    tab_id,
                    workspace_id,
                    name,
                };
                (laptop, message)
            }
            ClientRequest::RenameWorkspace { workspace_id, name } => {
                let (laptop, workspace) = own(&workspace_id)?;
                let (tab_id, workspace_id) = (None, Some(workspace));
                let message = FromDevice::Rename {
                    id: id.clone(),
                    tab_id,
                    workspace_id,
                    name,
                };
                (laptop, message)
            }
            ClientRequest::PinTab { tab_id, rank } => {
                let (laptop, tab_id) = own(&tab_id)?;
                let id = id.clone();
                (laptop, FromDevice::Pin { id, tab_id, rank })
            }
            ClientRequest::MoveTab {
                tab_id,
                workspace_id,
                before,
            } => {
                let (from, to) = (split_far_id(&tab_id), split_far_id(&workspace_id));
                let (Some((laptop, tab)), Some((goal, workspace))) = (from, to) else {
                    return Err(STAYS.into());
                };
                if laptop != goal {
                    return Err(STAYS.into());
                }
                let message = FromDevice::Move {
                    id: id.clone(),
                    tab_id: tab.into(),
                    workspace_id: workspace.into(),
                    before: before.map(|far| own(&far)).transpose()?.map(|(_, id)| id),
                };
                (laptop.into(), message)
            }
            ClientRequest::CloseTab { tab_id } => {
                let (laptop, tab_id) = own(&tab_id)?;
                let id = Some(id.clone());
                (laptop, FromDevice::Close { id, tab_id })
            }
            ClientRequest::CloseWorkspace { workspace_id } => {
                let (laptop, workspace_id) = own(&workspace_id)?;
                let id = id.clone();
                (laptop, FromDevice::CloseWorkspace { id, workspace_id })
            }
            ClientRequest::RestartTab { tab_id } => {
                let (laptop, tab_id) = own(&tab_id)?;
                let id = id.clone();
                (laptop, FromDevice::Restart { id, tab_id })
            }
            ClientRequest::CreateTab {
                workspace_id,
                name,
                agent,
                ..
            } => {
                let (laptop, workspace) = own(&workspace_id)?;
                let new = NewTab {
                    workspace_id: Some(workspace),
                    name,
                    agent,
                    ..NewTab::default()
                };
                let id = id.clone();
                (laptop, FromDevice::Create { id, new })
            }
            ClientRequest::CreateWorkspace {
                laptop_id: Some(laptop),
                cwd,
                ..
            } => {
                let new = NewTab {
                    folder: cwd,
                    ..NewTab::default()
                };
                let id = id.clone();
                (laptop, FromDevice::Create { id, new })
            }
            ClientRequest::ListFolder { laptop_id, path } => {
                let id = Some(id.clone());
                (laptop_id, FromDevice::Folder { id, path })
            }
            ClientRequest::OpenPreviewTab {
                workspace_id: Some(workspace_id),
                source_tab_id,
                file_path: path,
                ..
            } => {
                let (laptop, workspace_id) = own(&workspace_id)?;
                let source = source_tab_id.as_deref().and_then(split_far_id);
                let message = FromDevice::Preview {
                    id: id.clone(),
                    workspace_id,
                    tab_id: source.map(|(_, tab)| tab.into()),
                    path,
                };
                (laptop, message)
            }
            ClientRequest::FindFiles {
                laptop_id,
                folder,
                names,
            } => {
                let id = id.clone();
                let message = FromDevice::FindFiles {
                    id,
                    folder: Some(folder),
                    tab_id: None,
                    names,
                };
                (laptop_id, message)
            }
            ClientRequest::ListFiles { workspace_id } => {
                let (laptop, workspace_id) = own(&workspace_id)?;
                let id = id.clone();
                (laptop, FromDevice::Files { id, workspace_id })
            }
            ClientRequest::GetFile { laptop_id, path } => {
                let message = FromDevice::File {
                    id: id.clone(),
                    names: vec![path],
                    tab_id: None,
                    beside: None,
                    opened_in: None,
                };
                (laptop_id, message)
            }
            ClientRequest::SetStayAwake {
                laptop_id: Some(laptop),
                when,
            } => {
                let id = id.clone();
                (laptop, FromDevice::StayAwake { id, when })
            }
            _ => return Err("not possible on another laptop".into()),
        };
        let is_workspace = matches!(
            &message,
            FromDevice::Create { new, .. } if new.workspace_id.is_none()
        );
        let closes = matches!(
            &message,
            FromDevice::Close { .. } | FromDevice::CloseWorkspace { .. }
        );
        match self.ask(&laptop, id, message).await? {
            Success::Done => {
                if closes {
                    self.take_next(&laptop).await;
                }
                Ok(ResponsePayload::Ok)
            }
            Success::Folder(folder) => Ok(ResponsePayload::Folder { folder }),
            Success::Files(files) => Ok(ResponsePayload::Files { files }),
            Success::Listed(files) => Ok(ResponsePayload::ListedFiles { files }),
            Success::File(file) => {
                let goal = self
                    .goal(&laptop)
                    .ok_or("This laptop is no longer in your network.")?;
                let host = format!("{}:{}", goal.other.address(), goal.port);
                let file = FileDto {
                    url: format!("http://{host}{}", file.address),
                    path: file.path,
                    name: file.name,
                    kind: file.kind,
                    size_bytes: file.size_bytes,
                    version: file.version,
                };
                Ok(ResponsePayload::File { file })
            }
            Success::Opened(tab) => self.opened(&laptop, &tab, is_workspace).await,
        }
    }

    async fn ask(&self, laptop: &str, id: String, message: FromDevice) -> Result<Success, String> {
        let is_about_files = matches!(
            message,
            FromDevice::File { .. }
                | FromDevice::Files { .. }
                | FromDevice::FindFiles { .. }
                | FromDevice::Preview { .. }
        );
        let arranges = matches!(message, FromDevice::Pin { .. } | FromDevice::Move { .. });
        let (answer, answered) = oneshot::channel();
        let question = Question {
            id,
            message,
            answer,
        };
        let asked = self.with(laptop, |l| {
            if is_about_files && l.questions.is_some() && !l.shows_files {
                return Err(format!("Update tabmux on {} to see its files.", l.name()));
            }
            if arranges && l.questions.is_some() && !l.arranges_tabs {
                let name = l.name();
                return Err(format!("Update tabmux on {name} to pin and move its tabs."));
            }
            let line = l.questions.as_ref();
            let sent = line.is_some_and(|line| line.send(question).is_ok());
            Ok((l.name(), sent))
        });
        let (name, was_sent) = asked.ok_or("This laptop is no longer in your network.")??;
        if !was_sent {
            return Err(format!("{name} does not answer."));
        }
        match tokio::time::timeout(PATIENCE, answered).await {
            Ok(Ok(answer)) => answer,
            _ => Err(format!(
                "{name} did not answer. Look there before you try it again."
            )),
        }
    }

    /// Goes to a tab that was just opened there. It is on the list already.
    async fn opened(
        &self,
        laptop: &str,
        tab: &str,
        is_workspace: bool,
    ) -> Result<ResponsePayload, String> {
        let tab_id = far_id(laptop, tab);
        let mut manager = self.manager.lock().await;
        let laptops = manager.snapshot().laptops.unwrap_or_default();
        let mut workspaces = laptops.into_iter().flat_map(|l| l.workspaces);
        let workspace = workspaces
            .find(|ws| ws.tabs.iter().any(|t| t.id == tab_id))
            .ok_or("This tab was closed on the other laptop.")?;
        manager.select_far(&workspace.id, Some(&tab_id))?;
        if is_workspace {
            return Ok(ResponsePayload::WorkspaceCreated { workspace });
        }
        let workspace_id = workspace.id;
        let mut tabs = workspace.tabs.into_iter();
        let tab = tabs.find(|t| t.id == tab_id).unwrap();
        Ok(ResponsePayload::TabCreated { workspace_id, tab })
    }
}

fn split(id: &str) -> Result<(&str, &str), String> {
    split_far_id(id).ok_or_else(|| format!("not on another laptop: {id}"))
}
