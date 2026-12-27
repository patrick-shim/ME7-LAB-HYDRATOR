//! Microsoft features the lab uses that are still in preview: Microsoft
//! Graph and Exchange Online beta addresses, and Azure preview API versions. `previews.json` is
//! the one list of them. The plan says which steps use one, the pre-flight
//! asks Azure whether it still takes these versions, and once a week
//! `scripts/check-microsoft.mjs` compares the list with what Microsoft
//! publishes.

use crate::api::{Api, ARM};
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Deserialize)]
pub struct Preview {
    /// What it is, as the window names it.
    pub name: String,
    /// The start of its Microsoft Graph beta address.
    #[serde(default)]
    pub graph: Option<String>,
    #[serde(default)]
    pub azure: Option<AzurePreview>,
    /// The start of a beta address of another Microsoft service. Microsoft
    /// publishes no description of it, so the weekly check leaves it out.
    #[serde(default)]
    pub service: Option<String>,
    /// The steps that use it.
    pub steps: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct AzurePreview {
    /// The resource type; none for a service's own data address.
    #[serde(default, rename = "type")]
    pub kind: Option<String>,
    pub version: String,
}

/// Every preview feature the app uses.
pub fn all() -> &'static [Preview] {
    static LIST: std::sync::OnceLock<Vec<Preview>> = std::sync::OnceLock::new();
    LIST.get_or_init(|| serde_json::from_str(include_str!("previews.json")).unwrap_or_default())
}

/// The preview features one step uses, by name.
pub fn of_step(step_id: &str) -> Vec<&'static str> {
    all().iter().filter(|p| p.steps.iter().any(|s| s == step_id)).map(|p| p.name.as_str()).collect()
}

/// The Azure preview versions this subscription no longer lists, as the
/// pre-flight's notes. Only a type Azure lists, without the version, counts:
/// a read that failed or a type it does not name says nothing.
pub async fn retired_in_azure(api: &dyn Api, subscription: &str) -> Vec<String> {
    let used: Vec<(&Preview, &str, &str, &str)> = all()
        .iter()
        .filter_map(|p| {
            let azure = p.azure.as_ref()?;
            let (provider, kind) = azure.kind.as_deref()?.split_once('/')?;
            Some((p, provider, kind, azure.version.as_str()))
        })
        .collect();
    let mut providers: Vec<&str> = used.iter().map(|(_, provider, _, _)| *provider).collect();
    providers.sort_unstable();
    providers.dedup();
    let answers = futures_util::future::join_all(providers.iter().map(|provider| {
        let url = format!("{ARM}/subscriptions/{subscription}/providers/{provider}?api-version=2021-04-01");
        async move { (*provider, api.get(&url).await.ok()) }
    }))
    .await;
    used.iter()
        .filter(|(_, provider, kind, version)| {
            let answer = answers.iter().find(|(p, _)| p == provider).and_then(|(_, answer)| answer.as_ref());
            answer.is_some_and(|answer| dropped(answer, kind, version))
        })
        .map(|(preview, _, _, version)| format!("Azure no longer lists the preview version {version} this version of the app uses for {}, so what needs it may fail. On App settings, choose Check for updates.", preview.name))
        .collect()
}

/// Whether a provider's own list names the type and leaves the version out.
fn dropped(provider: &Value, kind: &str, version: &str) -> bool {
    let types = provider.get("resourceTypes").and_then(Value::as_array);
    let found = types.into_iter().flatten().find(|t| t.get("resourceType").and_then(Value::as_str).is_some_and(|name| name.eq_ignore_ascii_case(kind)));
    let versions = found.and_then(|t| t.get("apiVersions")).and_then(Value::as_array);
    versions.is_some_and(|all| !all.is_empty() && !all.iter().filter_map(Value::as_str).any(|v| v.eq_ignore_ascii_case(version)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{FakeApi, Method};
    use serde_json::json;
    use std::collections::BTreeSet;
    use std::path::Path;

    /// Every source file outside the tests, by its path under `src`.
    fn sources(folder: &Path, root: &Path, into: &mut Vec<(String, String)>) {
        for entry in std::fs::read_dir(folder).unwrap().map(|e| e.unwrap().path()) {
            if entry.is_dir() {
                if !entry.ends_with("tests") {
                    sources(&entry, root, into);
                }
            } else if entry.extension().is_some_and(|e| e == "rs") && !entry.ends_with("tests.rs") {
                let text = std::fs::read_to_string(&entry).unwrap().replace("\r\n", "\n");
                // A file's own tests come last in it.
                let code = {
                    let mark = "\n#[cfg(test)]\nmod ";
                    let end = text.match_indices(mark).find(|(at, _)| !text[at + mark.len()..].starts_with("timing")).map_or(text.len(), |(at, _)| at);
                    text[..end].to_owned()
                };
                into.push((entry.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"), code));
            }
        }
    }

    fn files_of(name: &str) -> BTreeSet<String> {
        let list: Vec<Value> = serde_json::from_str(include_str!("previews.json")).unwrap();
        let entry = list.into_iter().find(|p| p["name"] == name).unwrap();
        entry["files"].as_array().unwrap().iter().map(|f| f.as_str().unwrap().to_owned()).collect()
    }

    /// A new use of a beta address or a preview version must be put in
    /// `previews.json`, with the file it is in and the steps that need it:
    /// else nothing would watch it, and its step would not say it.
    #[test]
    fn every_preview_the_app_uses_is_in_the_list() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut code = Vec::new();
        sources(&root, &root, &mut code);
        assert!(code.len() > 60, "{}", code.len());
        code.push(("templates/purview-read.ps1".into(), crate::purview::SCRIPT.to_owned()));
        let mut used: std::collections::BTreeMap<&str, BTreeSet<String>> = Default::default();
        for (file, text) in &code {
            assert!(!text.contains("\"beta/"), "{file}: write a beta address with its first slash, so that it is found here");
            // An address is `{GRAPH}/beta/<resource>`; the bare prefix is
            // only taken off or compared.
            for (at, _) in text.match_indices("/beta/") {
                let path = &text[at + "/beta".len()..];
                if path.starts_with("/\"") || path.starts_with("/users/\"") || path.starts_with("/groups/") {
                    continue;
                }
                let found = all().iter().find(|p| p.graph.as_deref().or(p.service.as_deref()).is_some_and(|start| path.starts_with(start)));
                let line = path.lines().next().unwrap_or_default();
                let found = found.unwrap_or_else(|| panic!("{file} uses the beta address {line}: add it to engine/previews.json"));
                used.entry(&found.name).or_default().insert(file.clone());
            }
            for (at, _) in text.match_indices("-preview") {
                let Some(version) = at.checked_sub(10).and_then(|from| text.get(from..at + "-preview".len())) else { continue };
                if !version.starts_with("20") || version.contains('<') {
                    continue;
                }
                let found = all().iter().find(|p| p.azure.as_ref().is_some_and(|a| a.version == version));
                let found = found.unwrap_or_else(|| panic!("{file} uses Azure's {version}: add it to engine/previews.json"));
                used.entry(&found.name).or_default().insert(file.clone());
            }
        }
        for preview in all() {
            assert_eq!(used.get(preview.name.as_str()), Some(&files_of(&preview.name)), "{}: its files in engine/previews.json", preview.name);
        }
        let template = include_str!("../../templates/perception-scenario.json");
        assert!(!template.contains("-preview\""), "the scenario's template uses a preview version: add it to engine/previews.json");
    }

    #[test]
    fn every_step_the_list_names_exists() {
        let ids: Vec<&str> = crate::engine::steps::catalog().iter().map(|s| s.info().id).collect();
        for preview in all() {
            let kinds = [preview.graph.is_some(), preview.azure.is_some(), preview.service.is_some()];
            assert_eq!(kinds.iter().filter(|kind| **kind).count(), 1, "{}: one of Graph, Azure or another service", preview.name);
            assert!(!preview.steps.is_empty(), "{}: the steps that use it", preview.name);
            for step in &preview.steps {
                assert!(ids.contains(&step.as_str()), "{}: no step {step}", preview.name);
            }
        }
        assert_eq!(of_step("gsa-tenant"), ["Global Secure Access settings"]);
        assert!(of_step("resource-group").is_empty());
    }

    #[tokio::test]
    async fn a_version_azure_dropped_is_named_and_a_failed_read_is_not() {
        let listed = |kind: &str, versions: Value| json!({"resourceTypes": [{"resourceType": kind, "apiVersions": versions}]});
        let api = FakeApi::lenient();
        api.expect(Method::Get, "/providers/Microsoft.CognitiveServices?", 503, json!({}))
            .expect(Method::Get, "/providers/Microsoft.Easm?", 200, listed("workspaces", json!(["2023-04-01-preview"])))
            .expect(Method::Get, "/providers/Microsoft.Security?", 200, listed("mdeOnboardings", json!(["2027-01-01"])))
            .expect(Method::Get, "/providers/Microsoft.SecurityInsights?", 200, listed("incidents", json!(["2025-06-01"])));
        let notes = retired_in_azure(&api, "sub").await;
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].contains("2021-10-01-preview") && notes[0].contains("Defender for Endpoint onboarding package"), "{notes:?}");
    }
}
