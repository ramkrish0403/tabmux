//! Browser tabs. The daemon only records which pages are open and where; the
//! GUI shows them. Profile IDs are opaque here.

use super::{SessionManager, TabEntry};
use tabmux_protocol::{BrowserTab, TabDto, TabKind, DEFAULT_BROWSER_PROFILE_ID, MAX_BROWSER_URL_LEN};
use uuid::Uuid;

const BLANK: &str = "about:blank";
const MAX_TITLE_CHARS: usize = 200;

/// Splits a web address into scheme, authority and the rest.
fn split_url(url: &str) -> Option<(&str, &str, &str)> {
    let (scheme, after) = url.split_once("://")?;
    let end = after.find(['/', '?', '#']).unwrap_or(after.len());
    Some((scheme, &after[..end], &after[end..]))
}

fn host_of(url: &str) -> Option<&str> {
    let (_, authority, _) = split_url(url)?;
    authority.rsplit('@').next().filter(|h| !h.is_empty())
}

/// Accepts web addresses and `about:blank`, spelled the way the engine reports
/// them, so an address typed in a terminal compares equal to the loaded one.
fn normalize_url(raw: &str) -> Result<String, String> {
    let url = raw.trim();
    if url.len() > MAX_BROWSER_URL_LEN {
        return Err("the address is too long".into());
    }
    if url.eq_ignore_ascii_case(BLANK) {
        return Ok(BLANK.into());
    }
    let invalid = || format!("not a web address: {url}");
    let (scheme, authority, rest) = split_url(url).ok_or_else(invalid)?;
    let scheme = scheme.to_ascii_lowercase();
    if !matches!(scheme.as_str(), "http" | "https") || host_of(url).is_none() {
        return Err(invalid());
    }
    let (user, host) = match authority.rsplit_once('@') {
        Some((user, host)) => (format!("{user}@"), host),
        None => (String::new(), authority),
    };
    let slash = if rest.starts_with('/') { "" } else { "/" };
    let host = host.to_ascii_lowercase();
    Ok(format!("{scheme}://{user}{host}{slash}{rest}"))
}

/// The name of a page that has no title.
fn untitled(url: &str) -> String {
    host_of(url).unwrap_or("New tab").to_string()
}

fn clean_title(title: &str, url: &str) -> String {
    let words: Vec<_> = title.split_whitespace().collect();
    let line: String = words
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_TITLE_CHARS)
        .collect();
    if line.trim().is_empty() {
        untitled(url)
    } else {
        line
    }
}

impl SessionManager {
    pub fn open_browser_tab(
        &mut self,
        workspace_id: Option<String>,
        source_tab_id: Option<String>,
        url: String,
        profile_id: Option<String>,
        reuse: bool,
    ) -> Result<(String, TabDto), String> {
        let url = normalize_url(&url)?;
        let ws_idx =
            self.resolve_workspace_index(workspace_id.as_deref(), source_tab_id.as_deref())?;
        let ws = &mut self.workspaces[ws_idx];
        let ws_id = ws.id.clone();

        let source = source_tab_id
            .as_deref()
            .and_then(|id| ws.tabs.iter().find(|t| t.id == id));
        let profile_id = profile_id
            .or_else(|| source?.browser.as_ref().map(|b| b.profile_id.clone()))
            .or_else(|| ws.browser_profile_id.clone())
            .unwrap_or_else(|| DEFAULT_BROWSER_PROFILE_ID.into());

        let existing = ws.tabs.iter().find(|t| {
            t.browser.as_ref().is_some_and(|b| {
                b.profile_id == profile_id && (b.url == url || b.requested_url == url)
            })
        });
        let dto = match existing.filter(|_| reuse && url != BLANK) {
            Some(tab) => tab.dto(None),
            None => {
                let anchor = source_tab_id.as_deref().or(ws.active_tab_id.as_deref());
                let anchor = anchor.and_then(|id| ws.tabs.iter().position(|t| t.id == id));
                let tab = TabEntry {
                    id: Uuid::new_v4().to_string(),
                    name: untitled(&url),
                    // Shells opened from this tab start where its source tab was.
                    cwd: anchor
                        .map(|idx| ws.tabs[idx].cwd.clone())
                        .or_else(|| ws.folder.clone())
                        .unwrap_or_else(Self::default_home_dir),
                    kind: TabKind::Browser,
                    file_path: None,
                    agent: None,
                    browser: Some(BrowserTab {
                        requested_url: url.clone(),
                        url,
                        profile_id,
                        renamed: false,
                    }),
                    pty: None,
                };
                let dto = tab.dto(None);
                ws.tabs
                    .insert(anchor.map_or(ws.tabs.len(), |idx| idx + 1), tab);
                self.tab_counter += 1;
                dto
            }
        };
        ws.active_tab_id = Some(dto.id.clone());
        self.active_workspace_id = Some(ws_id.clone());
        self.emit_state();
        Ok((ws_id, dto))
    }

    /// Records the address and title the page shows now. Pages can change these
    /// many times a second, so an update that changes nothing sends nothing.
    pub fn update_browser_tab(
        &mut self,
        tab_id: &str,
        url: Option<String>,
        title: Option<String>,
    ) -> Result<(), String> {
        let url = url.as_deref().map(normalize_url).transpose()?;
        let tab = self
            .find_tab_mut(tab_id)
            .ok_or_else(|| format!("tab not found: {tab_id}"))?;
        let browser = tab
            .browser
            .as_mut()
            .ok_or_else(|| format!("not a browser tab: {tab_id}"))?;
        let before = (tab.name.clone(), browser.url.clone());

        let was_untitled = tab.name == untitled(&browser.url);
        if let Some(url) = url {
            browser.url = url;
        }
        if !browser.renamed {
            match title {
                Some(title) => tab.name = clean_title(&title, &browser.url),
                None if was_untitled => tab.name = untitled(&browser.url),
                None => {}
            }
        }
        if before != (tab.name.clone(), browser.url.clone()) {
            self.emit_state();
        }
        Ok(())
    }

    /// Sets the profile that new browser tabs in this workspace use.
    pub fn set_workspace_browser_profile(
        &mut self,
        workspace_id: &str,
        profile_id: Option<String>,
    ) -> Result<(), String> {
        let ws = self
            .workspaces
            .iter_mut()
            .find(|w| w.id == workspace_id)
            .ok_or_else(|| format!("workspace not found: {workspace_id}"))?;
        ws.browser_profile_id = profile_id.filter(|id| id != DEFAULT_BROWSER_PROFILE_ID);
        self.emit_state();
        Ok(())
    }
}
