use std::{
    io,
    path::PathBuf,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    },
};

const PREFIX: &str = "dpapi:";

pub(super) fn path(id: &str) -> Option<PathBuf> {
    let id = id.strip_prefix(PREFIX)?;
    if id.is_empty() || !id.bytes().all(|byte| byte.is_ascii_digit() || byte == b'-') {
        return None;
    }
    Some(
        super::path()
            .with_file_name("credentials")
            .join(format!("{id}.bin")),
    )
}

pub(super) fn save(id: &str, password: &str) -> Result<String, String> {
    let id = format!("{PREFIX}{id}");
    let path = path(&id).ok_or("Invalid credential ID")?;
    let encrypted = transform(password.as_bytes(), true).map_err(|err| err.to_string())?;
    super::write_atomic(&path, &encrypted).map_err(|err| err.to_string())?;
    Ok(id)
}

pub(super) fn decrypt(ciphertext: &[u8]) -> Result<String, String> {
    String::from_utf8(transform(ciphertext, false).map_err(|err| err.to_string())?)
        .map_err(|err| err.to_string())
}

fn transform(bytes: &[u8], encrypt: bool) -> io::Result<Vec<u8>> {
    let data = CRYPT_INTEGER_BLOB {
        cbData: bytes
            .len()
            .try_into()
            .map_err(|_| io::Error::other("Credential value too long"))?,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    // DPAPI reads the input and owns the output allocation until LocalFree.
    let ok = unsafe {
        if encrypt {
            CryptProtectData(
                &data,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &data,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut bytes = Vec::new();
    if !output.pbData.is_null() {
        // Length and allocation are returned together by DPAPI.
        unsafe {
            bytes.extend_from_slice(std::slice::from_raw_parts(
                output.pbData,
                output.cbData as usize,
            ));
            LocalFree(output.pbData.cast());
        }
    }
    Ok(bytes)
}

#[cfg(test)]
#[test]
#[ignore = "requires a Windows user profile with DPAPI access"]
fn windows_user_can_encrypt_and_decrypt_a_connection_password() {
    let fake = "only-a-test-口令";
    let encrypted = transform(fake.as_bytes(), true).unwrap();
    assert_ne!(encrypted, fake.as_bytes());
    assert_eq!(decrypt(&encrypted).unwrap(), fake);
}
