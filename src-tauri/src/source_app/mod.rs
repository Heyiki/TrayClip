#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "linux")]
mod linux;

use crate::models::{AppPlatform, SourceApp};

fn normalized_id(app: &SourceApp) -> String {
    match app.platform {
        AppPlatform::Windows => app.identifier.trim().replace('/', "\\").to_lowercase(),
        _ => app.identifier.trim().to_string(),
    }
}

pub fn is_excluded(source: Option<&SourceApp>, exclusions: &[SourceApp]) -> bool {
    source.is_some_and(|source| exclusions.iter().any(|rule| {
        rule.platform == source.platform && normalized_id(rule) == normalized_id(source)
    }))
}

pub fn validate_exclusions(exclusions: &[SourceApp]) -> anyhow::Result<()> {
    anyhow::ensure!(exclusions.len() <= 100, "At most 100 applications can be excluded");
    for app in exclusions {
        let id = app.identifier.trim();
        let valid = match app.platform {
            AppPlatform::Windows => {
                let bytes = id.as_bytes();
                (bytes.len() > 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && matches!(bytes[2], b'\\' | b'/'))
                    || id.starts_with("\\\\")
            }
            AppPlatform::Macos => id.contains('.') && id.split('.').all(|part| {
                !part.is_empty() && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
            }),
            AppPlatform::Linux => id.starts_with('/'),
        };
        anyhow::ensure!(valid && id.len() <= 32768 && !id.contains(['\0', '\r', '\n']), "Invalid application identifier");
        anyhow::ensure!(!app.name.trim().is_empty() && app.name.len() <= 256, "Invalid application name");
    }
    Ok(())
}

/// Returns the application that most likely owns the current clipboard.
/// Platform support is best-effort; an unknown owner must never block capture.
pub fn detect() -> Option<SourceApp> {
    #[cfg(target_os = "windows")]
    {
        return windows::detect();
    }
    #[cfg(target_os = "macos")]
    {
        return macos::detect();
    }
    #[cfg(target_os = "linux")]
    {
        return linux::detect();
    }
    #[allow(unreachable_code)]
    None
}

/// A revision binds the owner lookup to the bytes read afterwards.
pub fn clipboard_revision() -> Option<u64> {
    #[cfg(target_os = "windows")]
    {
        let revision = unsafe { windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber() };
        return (revision != 0).then_some(u64::from(revision));
    }
    #[cfg(target_os = "macos")]
    {
        return macos::clipboard_revision();
    }
    #[allow(unreachable_code)]
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(platform: AppPlatform, identifier: &str) -> SourceApp {
        SourceApp { platform, identifier: identifier.into(), name: "Vault".into() }
    }

    #[test]
    fn capture_exclusions_match_full_identity_not_display_name_or_basename() {
        let rule = app(AppPlatform::Windows, r"C:\Apps\Vault.exe");
        assert!(is_excluded(Some(&app(AppPlatform::Windows, "c:/apps/VAULT.EXE")), &[rule.clone()]));
        assert!(!is_excluded(Some(&app(AppPlatform::Windows, r"D:\Other\Vault.exe")), &[rule.clone()]));
        assert!(!is_excluded(None, &[rule.clone()]));
        assert!(!is_excluded(Some(&app(AppPlatform::Linux, r"C:\Apps\Vault.exe")), &[rule]));
        let linux = app(AppPlatform::Linux, "/opt/vault");
        assert!(is_excluded(Some(&linux), &[linux.clone()]));
        assert!(!is_excluded(Some(&app(AppPlatform::Linux, "/opt/Vault")), &[linux]));
        let mac = app(AppPlatform::Macos, "com.example.vault");
        assert!(is_excluded(Some(&mac), &[mac.clone()]));
        assert!(!is_excluded(Some(&app(AppPlatform::Macos, "com.example.other")), &[mac]));
    }

    #[test]
    fn capture_exclusions_reject_ambiguous_or_invalid_identifiers() {
        for (platform, identifier) in [
            (AppPlatform::Windows, "Vault.exe"),
            (AppPlatform::Windows, r"C:Vault.exe"),
            (AppPlatform::Macos, "Vault"),
            (AppPlatform::Macos, "com..vault"),
            (AppPlatform::Linux, "vault"),
        ] {
            assert!(validate_exclusions(&[app(platform, identifier)]).is_err());
        }
        assert!(validate_exclusions(&[
            app(AppPlatform::Windows, r"C:\Apps\Vault.exe"),
            app(AppPlatform::Macos, "com.example.vault"),
            app(AppPlatform::Linux, "/opt/vault"),
        ]).is_ok());
    }
}
