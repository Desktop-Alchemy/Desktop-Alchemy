use std::path::Path;

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) fn is_installed(executable: &Path) -> bool {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};
    use windows_sys::Win32::{
        Foundation::ERROR_SUCCESS,
        System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ},
    };

    let key: Vec<_> = "Software\\dev.masterain.desktopalchemy\0"
        .encode_utf16()
        .collect();
    let name: Vec<_> = "InstallExecutable\0".encode_utf16().collect();
    let mut buffer = vec![0u16; 32768];
    let mut bytes = (buffer.len() * 2) as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if result != ERROR_SUCCESS || bytes < 2 || bytes as usize > buffer.len() * 2 {
        return false;
    }
    let value = &buffer[..(bytes / 2) as usize - 1];
    let registered = PathBuf::from(OsString::from_wide(value));
    registered.is_absolute()
        && registered
            .canonicalize()
            .ok()
            .zip(executable.canonicalize().ok())
            .is_some_and(|(registered, running)| registered == running)
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
pub(super) fn is_installed(_: &Path) -> bool {
    false
}

#[cfg(windows)]
pub(super) fn network_metered() -> Option<bool> {
    use windows::Win32::{
        Foundation::RPC_E_CHANGED_MODE,
        Networking::NetworkListManager::{
            INetworkCostManager, NetworkListManager, NLM_CONNECTION_COST_APPROACHINGDATALIMIT,
            NLM_CONNECTION_COST_FIXED, NLM_CONNECTION_COST_OVERDATALIMIT,
            NLM_CONNECTION_COST_ROAMING, NLM_CONNECTION_COST_UNRESTRICTED,
            NLM_CONNECTION_COST_VARIABLE,
        },
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
        },
    };
    let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if initialized.is_err() && initialized != RPC_E_CHANGED_MODE {
        return None;
    }
    let metered = (|| {
        let manager: INetworkCostManager =
            unsafe { CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL) }.ok()?;
        let mut cost = 0;
        unsafe { manager.GetCost(&mut cost, std::ptr::null()) }.ok()?;
        let metered_flags = NLM_CONNECTION_COST_FIXED.0
            | NLM_CONNECTION_COST_VARIABLE.0
            | NLM_CONNECTION_COST_OVERDATALIMIT.0
            | NLM_CONNECTION_COST_ROAMING.0
            | NLM_CONNECTION_COST_APPROACHINGDATALIMIT.0;
        if cost & metered_flags as u32 != 0 {
            Some(true)
        } else if cost & NLM_CONNECTION_COST_UNRESTRICTED.0 as u32 != 0 {
            Some(false)
        } else {
            None
        }
    })();
    if initialized.is_ok() {
        unsafe { CoUninitialize() };
    }
    metered
}

#[cfg(not(windows))]
pub(super) fn network_metered() -> Option<bool> {
    None
}

#[cfg(all(windows, debug_assertions, feature = "diagnostics"))]
pub(crate) fn run_install_fixture(root: &Path) -> ! {
    use super::{installer_name, read_limited, Version, MAX_PACKAGE, RELEASES};
    use tauri_plugin_updater::UpdaterExt;

    let root = root.canonicalize().expect("existing fixture directory");
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let local = repository.join(".local").canonicalize().unwrap();
    assert_eq!(root.parent(), Some(local.as_path()));
    assert!(root
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with("updater-nsis-test-"));
    assert_eq!(
        std::fs::read_to_string(root.join("installed/version.txt")).unwrap(),
        "0.1.0"
    );
    let installer = root.join("new.exe");
    let package = read_limited(&installer, MAX_PACKAGE).unwrap();
    let signature = std::fs::read_to_string(installer.with_extension("exe.sig")).unwrap();
    let public = std::fs::read_to_string(root.join("update.key.pub")).unwrap();
    let mut context = tauri::generate_context!();
    context.config_mut().app.windows.clear();
    context.config_mut().identifier = "dev.masterain.desktopalchemy.updaterfixture".into();
    context.package_info_mut().version = Version::parse("0.1.0").unwrap();
    context.config_mut().plugins.0.insert("updater".into(), serde_json::json!({
        "pubkey": public.trim(), "endpoints": [format!("{RELEASES}/latest/download/latest.json")],
        "requireSignedVersion": true, "windows": { "installMode": "quiet" },
    }));
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .build(context)
        .expect("create isolated updater fixture app");
    let updater = app
        .updater_builder()
        .target("windows-x86_64")
        .build()
        .unwrap();
    let restore = |version: &str| {
        updater.restore_update(serde_json::json!({
        "version": version, "platforms": { "windows-x86_64": {
            "url": format!("{RELEASES}/download/v{version}/{}", installer_name(&Version::parse(version).unwrap())),
            "signature": signature.trim(),
        } }
    })).unwrap().unwrap()
    };
    assert!(restore("0.3.0").verify(&package).is_err());
    let update = restore("0.2.0");
    let mut tampered = package.clone();
    tampered[0] ^= 1;
    assert!(update.verify(&tampered).is_err());
    update.verify(&package).unwrap();
    update.install(package).unwrap();
    panic!("Windows updater should exit this child process when the installer starts");
}
