//! The on-disk settings contain random references only. Bind every credential
//! to its provider endpoint so changing the destination cannot forward a key.
use crate::error::{AppError, AppResult};
use zeroize::Zeroizing;

fn failure() -> AppError {
    AppError::unavailable("无法访问系统凭据，请解锁钥匙串或凭据管理器并重新填写 API Key")
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use security_framework::passwords::*;
    const SERVICE: &str = "com.dao.bilingual-player.external";
    pub fn save(id: &str, value: &[u8]) -> AppResult<()> {
        set_generic_password(SERVICE, id, value).map_err(|_| failure())
    }
    pub fn get(id: &str) -> AppResult<Zeroizing<Vec<u8>>> {
        get_generic_password(SERVICE, id)
            .map(Zeroizing::new)
            .map_err(|_| failure())
    }
    pub fn delete(id: &str) -> AppResult<()> {
        delete_generic_password(SERVICE, id).map_err(|_| failure())
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use windows_sys::Win32::Security::Credentials::*;
    fn target(id: &str) -> Vec<u16> {
        format!("DaoWave/AI/{id}\0").encode_utf16().collect()
    }
    pub fn save(id: &str, value: &[u8]) -> AppResult<()> {
        let mut name = target(id);
        let mut bytes = Zeroizing::new(value.to_vec());
        let cred = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: name.as_mut_ptr(),
            CredentialBlobSize: bytes.len() as u32,
            CredentialBlob: bytes.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        // Both buffers stay live for the synchronous native call.
        if unsafe { CredWriteW(&cred, 0) } == 0 {
            return Err(failure());
        }
        Ok(())
    }
    pub fn get(id: &str) -> AppResult<Zeroizing<Vec<u8>>> {
        let mut ptr = std::ptr::null_mut();
        // CredRead owns the blob until CredFree. Copy only the reported bytes.
        unsafe {
            if CredReadW(target(id).as_ptr(), CRED_TYPE_GENERIC, 0, &mut ptr) == 0 {
                return Err(failure());
            }
            let cred = &*ptr;
            let data = if cred.CredentialBlob.is_null()
                || !(1..=2048).contains(&cred.CredentialBlobSize)
            {
                Err(failure())
            } else {
                Ok(Zeroizing::new(
                    std::slice::from_raw_parts(
                        cred.CredentialBlob,
                        cred.CredentialBlobSize as usize,
                    )
                    .to_vec(),
                ))
            };
            CredFree(ptr.cast());
            data
        }
    }
    pub fn delete(id: &str) -> AppResult<()> {
        if unsafe { CredDeleteW(target(id).as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
            return Err(failure());
        }
        Ok(())
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod platform {
    use super::*;
    pub fn save(_: &str, _: &[u8]) -> AppResult<()> {
        Err(failure())
    }
    pub fn get(_: &str) -> AppResult<Zeroizing<Vec<u8>>> {
        Err(failure())
    }
    pub fn delete(_: &str) -> AppResult<()> {
        Err(failure())
    }
}
pub use platform::*;
