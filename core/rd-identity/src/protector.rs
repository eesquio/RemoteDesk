use crate::IdentityError;
use zeroize::Zeroizing;

/// Protege segredos em repouso usando o mecanismo oficial do sistema.
pub trait SecretProtector: Send + Sync {
    fn protect(&self, plain: &[u8]) -> Result<Vec<u8>, IdentityError>;
    fn unprotect(&self, blob: &[u8]) -> Result<Zeroizing<Vec<u8>>, IdentityError>;
}

/// Windows DPAPI (`CryptProtectData`), escopo do usuário atual.
///
/// O segredo só pode ser recuperado pelo mesmo usuário do Windows nesta
/// máquina (ou perfil migrado). Se outro usuário copiar o arquivo, ele é
/// inútil.
#[cfg(windows)]
#[derive(Debug, Default, Clone, Copy)]
pub struct DpapiProtector;

#[cfg(windows)]
mod dpapi {
    use super::*;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    /// Entropia adicional fixa: impede que outro programa que use DPAPI sem
    /// este valor consiga abrir o segredo por engano.
    const ENTROPY: &[u8] = b"RemoteDesk.DeviceKey.v1";

    fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as *mut u8,
        }
    }

    /// Copia a saída da DPAPI e libera o buffer alocado pelo sistema.
    unsafe fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData as _);
        v
    }

    impl SecretProtector for DpapiProtector {
        fn protect(&self, plain: &[u8]) -> Result<Vec<u8>, IdentityError> {
            let input = blob(plain);
            let entropy = blob(ENTROPY);
            let mut out = CRYPT_INTEGER_BLOB {
                cbData: 0,
                pbData: std::ptr::null_mut(),
            };
            // SAFETY: ponteiros válidos durante a chamada; `out` é liberado em `take`.
            let ok = unsafe {
                CryptProtectData(
                    &input,
                    std::ptr::null(),
                    &entropy,
                    std::ptr::null(),
                    std::ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut out,
                )
            };
            if ok == 0 {
                return Err(IdentityError::Protection(format!(
                    "CryptProtectData falhou: {}",
                    std::io::Error::last_os_error()
                )));
            }
            Ok(unsafe { take(out) })
        }

        fn unprotect(&self, data: &[u8]) -> Result<Zeroizing<Vec<u8>>, IdentityError> {
            let input = blob(data);
            let entropy = blob(ENTROPY);
            let mut out = CRYPT_INTEGER_BLOB {
                cbData: 0,
                pbData: std::ptr::null_mut(),
            };
            // SAFETY: idem `protect`.
            let ok = unsafe {
                CryptUnprotectData(
                    &input,
                    std::ptr::null_mut(),
                    &entropy,
                    std::ptr::null(),
                    std::ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut out,
                )
            };
            if ok == 0 {
                return Err(IdentityError::Protection(format!(
                    "CryptUnprotectData falhou: {}",
                    std::io::Error::last_os_error()
                )));
            }
            Ok(unsafe { take_zeroizing(out) })
        }
    }

    /// Como `take`, mas zera o buffer do sistema antes de liberá-lo.
    unsafe fn take_zeroizing(out: CRYPT_INTEGER_BLOB) -> Zeroizing<Vec<u8>> {
        let slice = std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
        let v = Zeroizing::new(slice.to_vec());
        zeroize::Zeroize::zeroize(slice);
        LocalFree(out.pbData as _);
        v
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn dpapi_roundtrip() {
            let secret = b"chave-de-teste";
            let blob = DpapiProtector.protect(secret).unwrap();
            assert_ne!(blob.as_slice(), secret);
            let back = DpapiProtector.unprotect(&blob).unwrap();
            assert_eq!(back.as_slice(), secret);
        }

        #[test]
        fn dpapi_rejects_tampered_blob() {
            let mut blob = DpapiProtector.protect(b"segredo").unwrap();
            let last = blob.len() - 1;
            blob[last] ^= 0xff;
            assert!(DpapiProtector.unprotect(&blob).is_err());
        }

        #[test]
        fn identity_with_dpapi() {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("device.rdid");
            let a = crate::DeviceIdentity::load_or_create(&path, &DpapiProtector).unwrap();
            let b = crate::DeviceIdentity::load(&path, &DpapiProtector).unwrap();
            assert_eq!(a.fingerprint(), b.fingerprint());
        }
    }
}
