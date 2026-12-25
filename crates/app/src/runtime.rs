//! First-run provisioning of the OBS runtime (obs.dll + plugins), downloaded from the
//! official OBS Studio GitHub release and SHA-256 verified by `libobs-bootstrapper`.

use libobs_bootstrapper::{ObsBootstrapper, ObsBootstrapperOptions};

/// Files OBS can't start without, besides obs.dll. The downloader only checks obs.dll, so a
/// runtime whose `data` folder went missing (deleted, quarantined, half-copied) was treated as
/// installed and OBS failed on every start with "Could not reset obs video".
const REQUIRED: [&str; 4] = [
    "libobs-d3d11.dll",
    "data/libobs/default.effect",
    "data/libobs/format_conversion.effect",
    "data/libobs/bicubic_scale.effect",
];

/// Where the OBS runtime lives: next to rewind.exe.
fn runtime_dir() -> Option<std::path::PathBuf> {
    std::env::current_exe()
        .ok()?
        .parent()
        .map(std::path::Path::to_path_buf)
}

/// Required runtime files that aren't there.
pub fn missing_files() -> Vec<&'static str> {
    let Some(dir) = runtime_dir() else {
        return Vec::new();
    };
    REQUIRED
        .iter()
        .copied()
        .filter(|f| !dir.join(f).is_file())
        .collect()
}

pub fn is_installed() -> bool {
    ObsBootstrapper::is_valid_installation().unwrap_or(false) && missing_files().is_empty()
}

/// Blocking download + extract. Run on a worker thread; it takes a while on first launch.
pub fn install_blocking() -> Result<(), String> {
    // An incomplete runtime: remove obs.dll so the downloader installs everything again
    // (it skips the download whenever obs.dll is present).
    let missing = missing_files();
    if !missing.is_empty() {
        log::warn!("OBS runtime is incomplete (missing {missing:?}); reinstalling it");
        if let Some(dir) = runtime_dir() {
            let _ = std::fs::remove_file(dir.join("obs.dll"));
        }
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("starting async runtime: {e}"))?;
    rt.block_on(ObsBootstrapper::bootstrap(
        &ObsBootstrapperOptions::default(),
    ))
    .map_err(|e| format!("downloading the OBS runtime failed: {e}"))?;
    let still_missing = missing_files();
    if !still_missing.is_empty() {
        return Err(format!(
            "the OBS runtime is still missing {} after downloading it. Your antivirus may be removing these files: allow Rewind's folder and restart.",
            still_missing.join(", ")
        ));
    }
    Ok(())
}
