//! Native Windows Credential Manager (`CredReadW` / `CredWriteW` / `CredDeleteW`)
//! implementation of `openscreen_core::secrets::SecretStore` + one-shot `safeStorage` migration.

use std::path::Path;

use anyhow::Result;

#[cfg(not(windows))]
use openscreen_core::secrets::InMemorySecretStore;
use openscreen_core::secrets::{
    migrate_electron_safestorage, MigrationReport, NativeSafeStorageDecryptor,
    NativeVaultBackend, SafeStorageHandoffPayload, SecretStore, SecretString,
};

#[cfg(windows)]
pub mod credman {
    use super::*;
    use std::ptr;
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::ERROR_NOT_FOUND;
    use windows::Win32::Security::Credentials::{
        CredDeleteW, CredEnumerateW, CredFree, CredReadW, CredWriteW, CREDENTIALW,
        CRED_ENUMERATE_FLAGS, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
    };

    const TARGET_PREFIX: &str = "OpenScreen/";

    /// Windows Credential Manager vault storing secrets under `OpenScreen/<account>`.
    #[derive(Debug, Default)]
    pub struct WindowsCredentialVault {
        prefix: String,
    }

    impl WindowsCredentialVault {
        pub fn new() -> Self {
            Self {
                prefix: TARGET_PREFIX.to_string(),
            }
        }

        pub fn with_prefix(prefix: impl Into<String>) -> Self {
            Self {
                prefix: prefix.into(),
            }
        }

        fn target_name(&self, account: &str) -> String {
            format!("{}{}", self.prefix, account)
        }
    }

    impl SecretStore for WindowsCredentialVault {
        fn backend(&self) -> NativeVaultBackend {
            NativeVaultBackend::WindowsCredentialManager
        }

        fn get_secret(&self, account: &str) -> Result<Option<SecretString>> {
            let target_w: Vec<u16> = self.target_name(account).encode_utf16().chain(Some(0)).collect();
            let mut cred_ptr: *mut CREDENTIALW = ptr::null_mut();
            let res = unsafe {
                CredReadW(
                    PCWSTR(target_w.as_ptr()),
                    CRED_TYPE_GENERIC,
                    0,
                    &mut cred_ptr,
                )
            };
            if let Err(err) = res {
                if err.code() == ERROR_NOT_FOUND.to_hresult() {
                    return Ok(None);
                }
                return Err(err.into());
            }
            if cred_ptr.is_null() {
                return Ok(None);
            }
            let val = unsafe {
                let cred = &*cred_ptr;
                if cred.CredentialBlob.is_null() || cred.CredentialBlobSize == 0 {
                    String::new()
                } else {
                    let bytes = std::slice::from_raw_parts(
                        cred.CredentialBlob,
                        cred.CredentialBlobSize as usize,
                    );
                    String::from_utf8_lossy(bytes).into_owned()
                }
            };
            unsafe {
                CredFree(cred_ptr.cast());
            }
            Ok((!val.is_empty()).then(|| SecretString::new(val)))
        }

        fn set_secret(&self, account: &str, value: &SecretString) -> Result<()> {
            if value.is_empty() {
                return self.delete_secret(account);
            }
            let mut target_w: Vec<u16> = self.target_name(account).encode_utf16().chain(Some(0)).collect();
            let mut user_w: Vec<u16> = account.encode_utf16().chain(Some(0)).collect();
            let mut blob = value.expose().as_bytes().to_vec();

            let cred = CREDENTIALW {
                Type: CRED_TYPE_GENERIC,
                TargetName: PWSTR(target_w.as_mut_ptr()),
                UserName: PWSTR(user_w.as_mut_ptr()),
                CredentialBlobSize: blob.len() as u32,
                CredentialBlob: blob.as_mut_ptr(),
                Persist: CRED_PERSIST_LOCAL_MACHINE,
                ..Default::default()
            };
            unsafe { CredWriteW(&cred, 0) }?;
            Ok(())
        }

        fn delete_secret(&self, account: &str) -> Result<()> {
            let target_w: Vec<u16> = self.target_name(account).encode_utf16().chain(Some(0)).collect();
            let res = unsafe { CredDeleteW(PCWSTR(target_w.as_ptr()), CRED_TYPE_GENERIC, 0) };
            if let Err(err) = res {
                if err.code() != ERROR_NOT_FOUND.to_hresult() {
                    return Err(err.into());
                }
            }
            Ok(())
        }

        fn list_accounts(&self) -> Result<Vec<String>> {
            let filter = format!("{}*", self.prefix);
            let filter_w: Vec<u16> = filter.encode_utf16().chain(Some(0)).collect();
            let mut count: u32 = 0;
            let mut creds_ptr: *mut *mut CREDENTIALW = ptr::null_mut();
            let res = unsafe {
                CredEnumerateW(
                    PCWSTR(filter_w.as_ptr()),
                    CRED_ENUMERATE_FLAGS(0),
                    &mut count,
                    &mut creds_ptr,
                )
            };
            if let Err(err) = res {
                if err.code() == ERROR_NOT_FOUND.to_hresult() {
                    return Ok(Vec::new());
                }
                return Err(err.into());
            }
            let mut out = Vec::new();
            if !creds_ptr.is_null() {
                let slice = unsafe { std::slice::from_raw_parts(creds_ptr, count as usize) };
                for &c_ptr in slice {
                    if c_ptr.is_null() {
                        continue;
                    }
                    let target = unsafe { (*c_ptr).TargetName.to_string().unwrap_or_default() };
                    if let Some(stripped) = target.strip_prefix(&self.prefix) {
                        out.push(stripped.to_string());
                    }
                }
                unsafe {
                    CredFree(creds_ptr.cast());
                }
            }
            out.sort();
            Ok(out)
        }
    }
}

/// Create the platform-appropriate [`SecretStore`] (`WindowsCredentialVault` on Windows,
/// [`InMemorySecretStore`] elsewhere).
pub fn open_native_vault() -> Box<dyn SecretStore> {
    #[cfg(windows)]
    {
        Box::new(credman::WindowsCredentialVault::new())
    }
    #[cfg(not(windows))]
    {
        Box::new(InMemorySecretStore::new())
    }
}

/// Run the one-shot Electron `safeStorage` migration assistant into the native vault.
pub fn run_safestorage_migration_to_vault(
    user_data_dir: &Path,
    handoff: Option<&SafeStorageHandoffPayload>,
    vault: &dyn SecretStore,
    dry_run: bool,
) -> Result<MigrationReport> {
    migrate_electron_safestorage(
        user_data_dir,
        handoff,
        &NativeSafeStorageDecryptor,
        vault,
        dry_run,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::store::next_unique_id;

    #[cfg(windows)]
    #[test]
    fn windows_credential_manager_roundtrip_isolated_prefix() {
        let prefix = format!("OpenScreenTest_{}/", next_unique_id("cred"));
        let vault = credman::WindowsCredentialVault::with_prefix(prefix);
        assert_eq!(vault.backend(), NativeVaultBackend::WindowsCredentialManager);

        let acct = "openscreen.llm.openai";
        assert_eq!(vault.get_secret(acct).unwrap(), None);

        vault
            .set_secret(acct, &SecretString::new("sk-win-cred-roundtrip-123"))
            .unwrap();
        assert_eq!(
            vault.get_secret(acct).unwrap().unwrap().expose(),
            "sk-win-cred-roundtrip-123"
        );
        assert_eq!(vault.list_accounts().unwrap(), vec![acct.to_string()]);

        vault.delete_secret(acct).unwrap();
        assert_eq!(vault.get_secret(acct).unwrap(), None);
    }
}
