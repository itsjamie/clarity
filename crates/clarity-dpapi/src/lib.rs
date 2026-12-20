//! Minimal current-user DPAPI boundary for native Windows identity storage.
//! No machine-wide flag, prompts, entropy or descriptive strings.
#![cfg(windows)]

use std::{io, ptr};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    },
};
use zeroize::{Zeroize, Zeroizing};

pub fn protect(plaintext: &[u8]) -> io::Result<Vec<u8>> {
    transform(plaintext, Operation::Protect)
}

pub fn unprotect(ciphertext: &[u8]) -> io::Result<Zeroizing<Vec<u8>>> {
    transform(ciphertext, Operation::Unprotect).map(Zeroizing::new)
}

enum Operation {
    Protect,
    Unprotect,
}

fn transform(bytes: &[u8], operation: Operation) -> io::Result<Vec<u8>> {
    if bytes.is_empty() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes
            .len()
            .try_into()
            .map_err(|_| io::ErrorKind::InvalidInput)?,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: DPAPI reads the input only during this call. Its length is
    // checked above, optional parameters may be null and output is writable.
    let ok = unsafe {
        match operation {
            Operation::Protect => CryptProtectData(
                &input,
                ptr::null(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            ),
            Operation::Unprotect => CryptUnprotectData(
                &input,
                ptr::null_mut(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            ),
        }
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    if output.pbData.is_null() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    // SAFETY: On success DPAPI transfers an exclusive LocalAlloc buffer
    // containing cbData initialized bytes to us. Copy, wipe and release it
    // exactly once, with no borrowed data escaping this block.
    unsafe {
        let len = output.cbData as usize;
        if len > isize::MAX as usize {
            LocalFree(output.pbData.cast());
            return Err(io::ErrorKind::InvalidData.into());
        }
        let data = std::slice::from_raw_parts_mut(output.pbData, len);
        let result = data.to_vec();
        data.zeroize();
        LocalFree(output.pbData.cast());
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_account_round_trip_and_malformed_input() {
        let original = b"disposable test payload";
        let protected = protect(original).expect("protect");
        assert_ne!(original.as_slice(), protected);
        assert_eq!(
            unprotect(&protected).expect("unprotect").as_slice(),
            original
        );
        assert!(unprotect(b"invalid").is_err());
        assert!(protect(&[]).is_err());
    }
}
