//! File version and product strings from the signed Setup PE resource.
use super::{Problem, SetupInfo, Version, wide};
use std::{path::Path, ptr};
use windows_sys::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW,
};

pub fn read(path: &Path, signer: [u8; 32]) -> Result<SetupInfo, Problem> {
    let name = wide(path);
    // SAFETY: A terminated path, and then a DWORD-aligned buffer of at least
    // the size Windows reports. Do not execute or load the file as a DLL.
    let data = unsafe {
        let size = GetFileVersionInfoSizeW(name.as_ptr(), ptr::null_mut());
        if size == 0 || size > 1024 * 1024 {
            return Err(Problem::Identity);
        }
        let mut data = vec![0u32; size.div_ceil(4) as usize];
        if GetFileVersionInfoW(name.as_ptr(), 0, size, data.as_mut_ptr().cast()) == 0 {
            return Err(Problem::Identity);
        }
        data
    };
    let query = |key: &str| {
        let mut value = ptr::null_mut();
        let mut len = 0;
        // SAFETY: This is the complete version block. Returned pointers
        // borrow that block and are used only while it is alive below.
        let ok = unsafe {
            VerQueryValueW(
                data.as_ptr().cast(),
                wide(key).as_ptr(),
                &mut value,
                &mut len,
            )
        };
        if ok == 0 || value.is_null() || len == 0 {
            return Err(Problem::Identity);
        }
        Ok((value, len as usize))
    };
    let (root, size) = query(r"\")?;
    let (translation, bytes) = query(r"\VarFileInfo\Translation")?;
    if size < size_of::<VS_FIXEDFILEINFO>() || bytes < 4 {
        return Err(Problem::Identity);
    }
    // SAFETY: Both byte counts cover the indicated structures.
    let fixed = unsafe { root.cast::<VS_FIXEDFILEINFO>().read_unaligned() };
    let [lang, page] = unsafe { translation.cast::<[u16; 2]>().read_unaligned() };
    let field = |name: &str| {
        let (value, len) = query(&format!(r"\StringFileInfo\{lang:04X}{page:04X}\{name}"))?;
        // SAFETY: For strings VerQueryValueW counts WCHARs, including NUL.
        let text = unsafe { std::slice::from_raw_parts(value.cast::<u16>(), len) };
        String::from_utf16(text.strip_suffix(&[0]).ok_or(Problem::Identity)?)
            .map_err(|_| Problem::Identity)
    };
    let (high, low) = (fixed.dwFileVersionMS, fixed.dwFileVersionLS);
    Ok(SetupInfo {
        version: Version([
            (high >> 16) as u16,
            high as u16,
            (low >> 16) as u16,
            low as u16,
        ]),
        company: field("CompanyName")?,
        product: field("ProductName")?,
        description: field("FileDescription")?,
        signer,
    })
}
