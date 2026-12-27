//! Ask the Authenticode policy provider to verify the file and return the
//! certificate from that same verification. No certificate store changes.
use super::{Channel, Problem};
use sha2::{Digest, Sha256};
use std::{fs::File, os::windows::io::AsRawHandle, path::Path};
use windows_sys::Win32::{
    Foundation::{CERT_E_UNTRUSTEDROOT, HANDLE, INVALID_HANDLE_VALUE},
    Security::{Cryptography::CERT_TRUST_IS_UNTRUSTED_ROOT, WinTrust::*},
};

pub fn signer(path: &Path, file: &File, channel: Channel) -> Result<[u8; 32], Problem> {
    let name = super::wide(path);
    let mut info = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: name.as_ptr(),
        hFile: file.as_raw_handle(),
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut info },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_DISABLE_MD2_MD4
            | match channel {
                Channel::Stable => WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT,
                Channel::Preview => WTD_CACHE_ONLY_URL_RETRIEVAL,
            },
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: The name, file and both structures live through VERIFY and CLOSE.
    unsafe {
        let status = WinVerifyTrustEx(INVALID_HANDLE_VALUE, &mut action, &mut data);
        let result = certificate(data.hWVTStateData, status, channel);
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrustEx(INVALID_HANDLE_VALUE, &mut action, &mut data);
        result
    }
}

/// SAFETY: state belongs to a live WinVerifyTrust verification. All borrowed
/// provider pointers are consumed before its matching CLOSE.
unsafe fn certificate(state: HANDLE, status: i32, channel: Channel) -> Result<[u8; 32], Problem> {
    let failure = || Problem::Signature(status as u32);
    if status != 0 && !(channel == Channel::Preview && status == CERT_E_UNTRUSTEDROOT) {
        return Err(failure());
    }
    if state.is_null() {
        return Err(Problem::Identity);
    }
    // SAFETY: Windows owns the verification state and the indicated chain,
    // including the encoded certificate. Check pointers before using them.
    unsafe {
        let provider = WTHelperProvDataFromStateData(state);
        let data = provider.as_ref().ok_or(Problem::Identity)?;
        let signer = WTHelperGetProvSignerFromChain(provider, 0, 0, 0);
        let chain = signer.as_ref().ok_or(Problem::Identity)?;
        let leaf = WTHelperGetProvCertFromChain(signer, 0)
            .as_ref()
            .ok_or(Problem::Identity)?;

        // A development signer can be its own untrusted root. Require an
        // intact signature and exactly that one chain error. The caller pins
        // the DER certificate to the running GUI, launcher and CLI as well.
        if status == CERT_E_UNTRUSTEDROOT {
            let context = chain.pChainContext.as_ref().ok_or_else(failure)?;
            if chain.csCertChain != 1
                || leaf.fSelfSigned == 0
                || context.TrustStatus.dwErrorStatus != CERT_TRUST_IS_UNTRUSTED_ROOT
                || data.padwTrustStepErrors.is_null()
                || data.cdwTrustStepErrors <= TRUSTERROR_STEP_FINAL_SIGPROV
            {
                return Err(failure());
            }
            let errors = std::slice::from_raw_parts(
                data.padwTrustStepErrors,
                data.cdwTrustStepErrors as usize,
            );
            if errors
                .iter()
                .any(|&error| error != 0 && error != CERT_E_UNTRUSTEDROOT as u32)
                || errors[TRUSTERROR_STEP_FINAL_SIGPROV as usize] != 0
            {
                return Err(failure());
            }
        }
        let cert = leaf.pCert.as_ref().ok_or(Problem::Identity)?;
        if cert.pbCertEncoded.is_null() || cert.cbCertEncoded == 0 {
            return Err(Problem::Identity);
        }
        let der = std::slice::from_raw_parts(cert.pbCertEncoded, cert.cbCertEncoded as usize);
        Ok(Sha256::digest(der).into())
    }
}
