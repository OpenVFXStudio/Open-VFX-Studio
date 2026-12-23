//! The five Windows functions behind [`crate::check`], and the one behind [`crate::decode`], declared by hand from
//! Microsoft's documentation (wintrust.h, wincrypt.h, stringapiset.h). The only unsafe code in OVS.
#![allow(unsafe_code)]
use std::ffi::c_void;
use std::fs::File;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::ptr;

use crate::Refusal;

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);

/// `WINTRUST_ACTION_GENERIC_VERIFY_V2`: the Authenticode check.
static GENERIC_VERIFY_V2: Guid = Guid(
    0x00AA_C56B,
    0xCD44,
    0x11D0,
    [0x8C, 0xC2, 0x00, 0xC0, 0x4F, 0xC2, 0x95, 0xEE],
);

/// `WINTRUST_FILE_INFO`
#[repr(C)]
struct FileInfo {
    size: u32,
    path: *const u16,
    file: *mut c_void,
    known_subject: *const Guid,
}

/// `WINTRUST_DATA`, whose union holds the file.
#[repr(C)]
struct TrustData {
    size: u32,
    policy_callback: *mut c_void,
    sip_client: *mut c_void,
    ui_choice: u32,
    revocation: u32,
    union_choice: u32,
    file: *mut FileInfo,
    state_action: u32,
    state: *mut c_void,
    url_reference: *mut u16,
    provider_flags: u32,
    ui_context: u32,
    signature_settings: *mut c_void,
}

/// The start of `CRYPT_PROVIDER_CERT`: only `pCert` is read.
#[repr(C)]
struct ProviderCert {
    size: u32,
    cert: *const c_void,
}

const UI_NONE: u32 = 2;
const CHOICE_FILE: u32 = 1;
const STATE_VERIFY: u32 = 1;
const STATE_CLOSE: u32 = 2;
/// No revocation lookup. Asking whether a certificate was withdrawn goes to the maker's authority over the network: it
/// can hang for a minute behind a firewall, and offline it would refuse a good program. What it would add is small here:
/// Windows keeps its own list of certificates known to be stolen, updated with Windows, and that list is still applied.
/// So the check answers from this computer alone, in the time it takes to read the file.
const REVOKE_NONE: u32 = 0;
const REVOCATION_CHECK_NONE: u32 = 0x10;
/// And nothing else in the check may go to the network either (such as fetching a missing certificate).
const CACHE_ONLY: u32 = 0x1000;
/// `TRUST_E_NOSIGNATURE`, `TRUST_E_SUBJECT_FORM_UNKNOWN`, `TRUST_E_PROVIDER_UNKNOWN`: nothing there to check.
const NOT_SIGNED: [u32; 3] = [0x800B_0100, 0x800B_0003, 0x800B_0001];

#[link(name = "wintrust", kind = "raw-dylib")]
unsafe extern "system" {
    fn WinVerifyTrust(window: *mut c_void, action: *const Guid, data: *mut TrustData) -> i32;
    fn WTHelperProvDataFromStateData(state: *mut c_void) -> *mut c_void;
    fn WTHelperGetProvSignerFromChain(
        provider: *mut c_void,
        signer: u32,
        counter_signer: i32,
        counter_index: u32,
    ) -> *mut c_void;
    fn WTHelperGetProvCertFromChain(signer: *mut c_void, index: u32) -> *mut ProviderCert;
}

#[link(name = "crypt32", kind = "raw-dylib")]
unsafe extern "system" {
    fn CertGetNameStringW(
        cert: *const c_void,
        kind: u32,
        flags: u32,
        parameter: *const c_void,
        name: *mut u16,
        size: u32,
    ) -> u32;
}

pub fn publisher_of(path: &Path, held: &File) -> Result<String, Refusal> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut file = FileInfo {
        size: size_of::<FileInfo>() as u32,
        path: wide.as_ptr(),
        file: held.as_raw_handle(),
        known_subject: ptr::null(),
    };
    let mut data = TrustData {
        size: size_of::<TrustData>() as u32,
        policy_callback: ptr::null_mut(),
        sip_client: ptr::null_mut(),
        ui_choice: UI_NONE,
        revocation: REVOKE_NONE,
        union_choice: CHOICE_FILE,
        file: &raw mut file,
        state_action: STATE_VERIFY,
        state: ptr::null_mut(),
        url_reference: ptr::null_mut(),
        provider_flags: REVOCATION_CHECK_NONE | CACHE_ONLY,
        ui_context: 0,
        signature_settings: ptr::null_mut(),
    };
    // SAFETY: `data` and what it points at (`file`, `wide`, the open handle of `held`) are laid out as documented and
    // live until after the closing call below. The first argument is INVALID_HANDLE_VALUE: no window, no questions.
    let status = unsafe {
        WinVerifyTrust(
            ptr::without_provenance_mut(usize::MAX),
            &raw const GENERIC_VERIFY_V2,
            &raw mut data,
        )
    } as u32;
    let answer = match status {
        0 => signer_organisation(data.state).ok_or(Refusal::Nameless),
        s if NOT_SIGNED.contains(&s) => Err(Refusal::Unsigned),
        s => Err(Refusal::NotValid(s)),
    };
    data.state_action = STATE_CLOSE;
    // SAFETY: as above; this frees the state the first call made, which nothing uses any more (`answer` is our own copy).
    unsafe {
        WinVerifyTrust(
            ptr::without_provenance_mut(usize::MAX),
            &raw const GENERIC_VERIFY_V2,
            &raw mut data,
        )
    };
    answer
}

/// The organisation in the certificate of the first signer, the one the check above accepted.
fn signer_organisation(state: *mut c_void) -> Option<String> {
    if state.is_null() {
        return None;
    }
    // SAFETY: `state` comes from a successful verify call and is not closed yet. Each function takes the pointer the one
    // before it returned, checked for null, and the certificate stays valid until the state is closed.
    let cert = unsafe {
        let provider = WTHelperProvDataFromStateData(state);
        if provider.is_null() {
            return None;
        }
        let signer = WTHelperGetProvSignerFromChain(provider, 0, 0, 0);
        if signer.is_null() {
            return None;
        }
        let first = WTHelperGetProvCertFromChain(signer, 0);
        if first.is_null() {
            return None;
        }
        (*first).cert
    };
    if cert.is_null() {
        return None;
    }
    /// `CERT_NAME_ATTR_TYPE`: one named part of the subject.
    const ATTRIBUTE: u32 = 3;
    /// `szOID_ORGANIZATION_NAME`
    const ORGANISATION: &[u8] = b"2.5.4.10\0";
    let mut name = [0u16; 512];
    // SAFETY: `cert` is valid (above), the parameter is a NUL-ended ASCII string as this kind asks for, and the size given
    // is that of the buffer.
    let n = unsafe {
        CertGetNameStringW(
            cert,
            ATTRIBUTE,
            0,
            ORGANISATION.as_ptr().cast(),
            name.as_mut_ptr(),
            name.len() as u32,
        )
    } as usize;
    // The count includes the ending NUL; 1 is an empty name. A name that filled the buffer may be cut: not one of ours.
    if n <= 1 || n >= name.len() {
        return None;
    }
    String::from_utf16(&name[..n - 1]).ok()
}

#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    fn MultiByteToWideChar(
        code_page: u32,
        flags: u32,
        bytes: *const u8,
        len: i32,
        wide: *mut u16,
        size: i32,
    ) -> i32;
}

pub fn decode(code_page: u32, bytes: &[u8]) -> Option<String> {
    /// Bytes that are no letter there are an error, not a question mark.
    const ERR_INVALID_CHARS: u32 = 8;
    if bytes.is_empty() {
        return Some(String::new());
    }
    let len = i32::try_from(bytes.len()).ok()?;
    // No letter of these code pages takes more UTF-16 units than bytes.
    let mut wide = vec![0u16; bytes.len()];
    // SAFETY: `bytes` and `wide` live through the call, and the sizes given are theirs (the same number, checked above).
    let n = unsafe {
        MultiByteToWideChar(
            code_page,
            ERR_INVALID_CHARS,
            bytes.as_ptr(),
            len,
            wide.as_mut_ptr(),
            len,
        )
    };
    let wide = wide.get(..usize::try_from(n).ok()?)?;
    (!wide.is_empty()).then(|| String::from_utf16(wide).ok())?
}
