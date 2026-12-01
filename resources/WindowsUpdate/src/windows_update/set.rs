// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use rust_i18n::t;
use serde_json::{Map, Value};
use windows::{
    core::*,
    Win32::Foundation::*,
    Win32::System::Com::*,
    Win32::System::UpdateAgent::*,
};

use crate::windows_update::types::{UpdateList, UpdateInfo, Metadata, extract_update_info};

/// Gets the computer name using the COMPUTERNAME environment variable
fn get_computer_name() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "localhost".to_string())
}

fn project_what_if_install(mut info: UpdateInfo) -> UpdateInfo {
    let title = info.title.clone().unwrap_or_default();
    info.is_installed = Some(true);
    info.metadata = Some(Metadata {
        what_if: Some(vec![t!("set.whatIfInstallUpdate", title = title).to_string()]),
    });
    info
}

pub fn handle_set(input: &str, what_if: bool) -> Result<String> {
    // Parse input as UpdateList
    let update_list: UpdateList = serde_json::from_str(input)
        .map_err(|e| Error::new(E_INVALIDARG, t!("set.failedParseInput", err = e.to_string())))?;

    if update_list.updates.is_empty() {
        return Err(Error::new(E_INVALIDARG, t!("set.updatesArrayEmpty")));
    }

    // Initialize COM
    let com_initialized = unsafe {
        CoInitializeEx(Some(std::ptr::null()), COINIT_MULTITHREADED).is_ok()
    };

    let result: Result<(Vec<UpdateInfo>, bool)> = unsafe {
        // Create update session
        let update_session: IUpdateSession = CoCreateInstance(
            &UpdateSession,
            None,
            CLSCTX_INPROC_SERVER,
        )?;

        // Create update searcher
        let searcher = update_session.CreateUpdateSearcher()?;

        // Search for all updates (installed and not installed)
        let search_result = searcher.Search(&BSTR::from("IsInstalled=0 or IsInstalled=1"))?;

        // Get updates collection
        let all_updates = search_result.Updates()?;
        let count = all_updates.Count()?;

        // First pass: Verify all input objects have matches
        let mut matched_updates: Vec<(IUpdate, bool)> = Vec::new();

        for update_input in &update_list.updates {
            // Validate that at least one search criterion is provided
            if update_input.title.is_none()
                && update_input.id.is_none()
                && update_input.kb_article_ids.is_none()
                && update_input.is_installed.is_none()
                && update_input.update_type.is_none()
                && update_input.msrc_severity.is_none() {
                return Err(Error::new(E_INVALIDARG, t!("set.atLeastOneCriterionRequired")));
            }

            // Find the update matching ALL provided criteria (logical AND)
            let mut found_update: Option<(IUpdate, bool)> = None;
            let mut matching_updates: Vec<(IUpdate, bool)> = Vec::new();
            for i in 0..count {
                let update = all_updates.get_Item(i)?;

                // Check title match
                if let Some(search_title) = &update_input.title {
                    let title = String::from_utf16_lossy(&update.Title()?);
                    if !title.eq_ignore_ascii_case(search_title) {
                        continue; // Title doesn't match, skip this update
                    }
                }

                // Check id match
                if let Some(search_id) = &update_input.id {
                    let identity = update.Identity()?;
                    let update_id = String::from_utf16_lossy(&identity.UpdateID()?);
                    if !update_id.eq_ignore_ascii_case(search_id) {
                        continue; // ID doesn't match, skip this update
                    }
                }

                // Check is_installed match
                if let Some(search_installed) = update_input.is_installed {
                    let is_installed = update.IsInstalled()?.as_bool();
                    if is_installed != search_installed {
                        continue; // Installation state doesn't match, skip this update
                    }
                }

                // Check KB article IDs match
                if let Some(search_kb_ids) = &update_input.kb_article_ids {
                    let kb_articles = update.KBArticleIDs()?;
                    let kb_count = kb_articles.Count()?;
                    let mut kb_article_ids = Vec::new();
                    for j in 0..kb_count {
                        if let Ok(kb_str) = kb_articles.get_Item(j) {
                            kb_article_ids.push(String::from_utf16_lossy(&kb_str));
                        }
                    }

                    // Check if all search KB IDs are present
                    let mut all_match = true;
                    for search_kb in search_kb_ids {
                        if !kb_article_ids.iter().any(|kb| kb.eq_ignore_ascii_case(search_kb)) {
                            all_match = false;
                            break;
                        }
                    }
                    if !all_match {
                        continue; // KB articles don't match, skip this update
                    }
                }

                // Check update type match
                if let Some(search_type) = &update_input.update_type {
                    use windows::Win32::System::UpdateAgent::UpdateType as WinUpdateType;
                    let ut = update.Type()?;
                    let update_type = if ut == WinUpdateType(2) {
                        crate::windows_update::types::UpdateType::Driver
                    } else {
                        crate::windows_update::types::UpdateType::Software
                    };

                    if &update_type != search_type {
                        continue; // Update type doesn't match, skip this update
                    }
                }

                // Check MSRC severity match
                if let Some(search_severity) = &update_input.msrc_severity {
                    let msrc_severity = if let Ok(severity_str) = update.MsrcSeverity() {
                        match String::from_utf16_lossy(&severity_str).as_str() {
                            "Critical" => Some(crate::windows_update::types::MsrcSeverity::Critical),
                            "Important" => Some(crate::windows_update::types::MsrcSeverity::Important),
                            "Moderate" => Some(crate::windows_update::types::MsrcSeverity::Moderate),
                            "Low" => Some(crate::windows_update::types::MsrcSeverity::Low),
                            _ => None,
                        }
                    } else {
                        None
                    };

                    if msrc_severity.as_ref() != Some(search_severity) {
                        continue; // Severity doesn't match, skip this update
                    }
                }

                // All criteria matched - collect this update
                let is_installed = update.IsInstalled()?.as_bool();
                matching_updates.push((update.clone(), is_installed));
            }

            // Check if multiple updates matched the provided criteria
            if matching_updates.len() > 1 {
                // Prefer the existing localized message when a title is provided,
                // otherwise fall back to a generic message that does not assume title was used.
                let error_msg = if let Some(search_title) = &update_input.title {
                    t!("set.titleMatchedMultipleUpdates", title = search_title, count = matching_updates.len()).to_string()
                } else {
                    t!("set.criteriaMatchedMultipleUpdates", count = matching_updates.len()).to_string()
                };
                eprintln!("{{\"error\":\"{}\"}}", error_msg);
                return Err(Error::new(E_INVALIDARG, error_msg));
            }

            // Get the first (and should be only) match
            if !matching_updates.is_empty() {
                found_update = Some(matching_updates[0].clone());
            }

            if let Some(matched) = found_update {
                matched_updates.push(matched);
            } else {
                // No match found for this input - construct error message and return
                let mut criteria_parts = Vec::new();
                if let Some(title) = &update_input.title {
                    criteria_parts.push(t!("set.criteriaTitle", value = title).to_string());
                }
                if let Some(id) = &update_input.id {
                    criteria_parts.push(t!("set.criteriaId", value = id).to_string());
                }
                if let Some(is_installed) = update_input.is_installed {
                    criteria_parts.push(t!("set.criteriaIsInstalled", value = is_installed).to_string());
                }
                if let Some(kb_ids) = &update_input.kb_article_ids {
                    criteria_parts.push(t!("set.criteriaKbArticleIds", value = format!("{:?}", kb_ids)).to_string());
                }
                if let Some(update_type) = &update_input.update_type {
                    criteria_parts.push(t!("set.criteriaUpdateType", value = format!("{:?}", update_type)).to_string());
                }
                if let Some(severity) = &update_input.msrc_severity {
                    criteria_parts.push(t!("set.criteriaMsrcSeverity", value = format!("{:?}", severity)).to_string());
                }

                let criteria_str = criteria_parts.join(", ");
                let error_msg = t!("set.noMatchingUpdateForCriteria", criteria = criteria_str).to_string();

                // Emit JSON error to stderr
                eprintln!("{{\"error\":\"{}\"}}", error_msg);

                return Err(Error::new(E_FAIL, error_msg));
            }
        }

        // All inputs have matches - now proceed with installation/uninstallation
        let mut result_updates = Vec::new();
        let mut reboot_required = false;

        for (update, is_installed) in matched_updates {
            let update_info = if is_installed {
                // Already installed, just return current state
                extract_update_info(&update)?
            } else if what_if {
                // What-if: project the state after installation without making changes
                project_what_if_install(extract_update_info(&update)?)
            } else {
                // Not installed - proceed with installation
                // Create update collection for download/install
                let updates_to_install: IUpdateCollection = CoCreateInstance(
                    &UpdateCollection,
                    None,
                    CLSCTX_INPROC_SERVER,
                )?;
                updates_to_install.Add(&update)?;

                // Download the update if needed
                if !update.IsDownloaded()?.as_bool() {
                    let downloader = update_session.CreateUpdateDownloader()?;
                    downloader.SetUpdates(&updates_to_install)?;
                    let download_result = downloader.Download()?;

                    use windows::Win32::System::UpdateAgent::OperationResultCode;
                    let result_code = download_result.ResultCode()?;
                    // Check if download was successful (orcSucceeded = 2)
                    if result_code != OperationResultCode(2) {
                        let hresult = download_result.HResult()?;
                        return Err(Error::new(HRESULT(hresult), t!("set.failedDownloadUpdate", code = result_code.0)));
                    }
                }

                // Install the update
                let installer = update_session.CreateUpdateInstaller()?;
                installer.SetUpdates(&updates_to_install)?;
                let install_result = installer.Install()?;

                use windows::Win32::System::UpdateAgent::OperationResultCode;
                let result_code = install_result.ResultCode()?;
                // Check if installation was successful (orcSucceeded = 2)
                if result_code != OperationResultCode(2) {
                    let hresult = install_result.HResult()?;
                    return Err(Error::new(HRESULT(hresult), t!("set.failedInstallUpdate", code = result_code.0)));
                }

                // Check if installation result indicates a reboot is required
                if !reboot_required
                    && let Ok(reboot_req) = install_result.RebootRequired()
                    && reboot_req.as_bool() {
                        reboot_required = true;
                    }

                // Get full details now that it's installed
                extract_update_info(&update)?
            };

            result_updates.push(update_info);
        }

        Ok((result_updates, reboot_required))
    };

    // Ensure COM is uninitialized if it was initialized
    if com_initialized {
        unsafe {
            CoUninitialize();
        }
    }

    match result {
        Ok((updates, reboot_required)) => {
            // Build metadata if reboot is required
            let restart_required = if reboot_required {
                let computer_name = get_computer_name();
                let mut restart_required_item = Map::new();
                restart_required_item.insert("system".to_string(), Value::String(computer_name));
                Some(Vec::from([restart_required_item]))
            } else {
                None
            };

            let results = UpdateList {
                restart_required,
                updates
            };
            serde_json::to_string(&results)
                .map_err(|e| Error::new(E_FAIL, t!("set.failedSerializeOutput", err = e.to_string())))
        }
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::project_what_if_install;
    use crate::windows_update::types::UpdateInfo;

    fn test_update_info() -> UpdateInfo {
        UpdateInfo {
            metadata: None,
            description: None,
            id: Some("aeb14a2c-5540-481a-8a4d-6a4f9b962692".to_string()),
            installation_behavior: None,
            is_installed: Some(false),
            is_uninstallable: None,
            kb_article_ids: None,
            msrc_severity: None,
            recommended_hard_disk_space: None,
            security_bulletin_ids: None,
            title: Some("Test Update".to_string()),
            update_type: None,
        }
    }

    #[test]
    fn projects_installed_state_with_what_if_message() {
        let projected = project_what_if_install(test_update_info());

        assert_eq!(projected.is_installed, Some(true));
        let metadata = projected.metadata.expect("metadata should be set");
        let messages = metadata.what_if.expect("whatIf messages should be set");
        assert_eq!(messages.len(), 1);
        assert!(messages[0].contains("Test Update"));
    }

    #[test]
    fn preserves_other_fields() {
        let projected = project_what_if_install(test_update_info());

        assert_eq!(projected.id.as_deref(), Some("aeb14a2c-5540-481a-8a4d-6a4f9b962692"));
        assert_eq!(projected.title.as_deref(), Some("Test Update"));
        assert!(projected.description.is_none());
    }

    #[test]
    fn handles_missing_title() {
        let mut info = test_update_info();
        info.title = None;

        let projected = project_what_if_install(info);

        assert_eq!(projected.is_installed, Some(true));
        assert!(projected.metadata.and_then(|m| m.what_if).is_some());
    }
}
