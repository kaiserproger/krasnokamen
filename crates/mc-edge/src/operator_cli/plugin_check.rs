//! Report one native deployment check on stdout. The CLI returns the same
//! refusal to the operator on stderr and exits nonzero.
use std::path::Path;

use mc_core::plugin::{PluginAdmissionError, PluginDeployment};
use mc_plugin_host::CheckError;
use serde_json::json;

fn refusal(
    phase: &'static str,
    directory: Option<&Path>,
    plugin: Option<&str>,
    message: String,
) -> anyhow::Error {
    println!(
        "{}",
        json!({
            "ok": false,
            "phase": phase,
            "directory": directory,
            "plugin": plugin,
            "error": message,
        })
    );
    anyhow::anyhow!("plugin check failed during {phase}: {message}")
}

pub(super) fn config_error(path: &Path, error: anyhow::Error) -> anyhow::Error {
    // A TOML parser's Display includes the failing line, possibly a secret.
    let cause = match error.downcast_ref::<toml::de::Error>() {
        Some(error) => match error.span() {
            Some(span) => format!("invalid TOML configuration at byte {}", span.start),
            None => "invalid TOML configuration".to_owned(),
        },
        None => format!("{error:#}"),
    };
    refusal("config", None, None, format!("{}: {cause}", path.display()))
}

pub(super) async fn run(cfg: &crate::config::EdgeConfig) -> anyhow::Result<()> {
    // Only consume the native plugin settings; do not resolve or import content.
    let core = crate::server::core_config(cfg);
    let Some(directory) = core.plugin_directory else {
        return Err(refusal(
            "config",
            None,
            None,
            "[plugins].directory is not configured; no deployment to check".to_owned(),
        ));
    };
    let root = cfg.plugins.directory.as_deref();
    let (required_auth_plugins, death_graves, result) = tokio::task::spawn_blocking(move || {
        let PluginDeployment {
            discovered,
            limits,
            required_auth_plugins,
            death_graves,
        } = PluginDeployment::discover(directory, core.require_plugin_login)?;
        Ok::<_, PluginAdmissionError>((
            required_auth_plugins,
            death_graves,
            discovered.check_deployment(&limits),
        ))
    })
    .await
    .map_err(|error| refusal("worker", root, None, error.to_string()))?
    .map_err(|error| {
        let phase = match error {
            PluginAdmissionError::Discovery(_) => "discover",
            PluginAdmissionError::Ownership(_) => "ownership",
        };
        refusal(phase, root, None, error.to_string())
    })?;
    let report = result.map_err(|failure| {
        let plugin = match &failure.error {
            CheckError::Package { id, .. } => Some(id.as_str()),
            _ => None,
        };
        refusal(failure.phase, root, plugin, failure.error.to_string())
    })?;
    let mut summary = json!({
        "ok": true,
        "phase": "complete",
        "directory": root,
        "required_auth_plugins": required_auth_plugins,
        "death_graves_owner": death_graves,
        "skipped": report.skipped().len(),
        "runtime_callbacks_checked": false,
        "commands_applied": false,
    });
    let checked = report
        .checked()
        .iter()
        .map(|package| {
            json!({
                "id": package.id,
                "api": package.api,
                "admitted_commands": package.admitted_commands,
                "unverifiable_player_commands": package.unverifiable_player_commands,
            })
        })
        .collect();
    summary["checked"] = serde_json::Value::Array(checked);
    println!("{summary}");
    Ok(())
}
