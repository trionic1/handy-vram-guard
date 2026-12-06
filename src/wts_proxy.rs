use std::arch::global_asm;
use std::ffi::{c_void, CString};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Once;

pub const WTS_EXPORT_NAMES: [&str; 78] = [
    "EXPERIMENTAL_WTSCreateHeadlessSession",
    "EXPERIMENTAL_WTSStopHeadlessSession",
    "IsInteractiveUserSession",
    "QueryActiveSession",
    "QueryUserToken",
    "RegisterUsertokenForNoWinlogon",
    "WTSActiveSessionExists",
    "WTSCloseServer",
    "WTSCloudAuthClose",
    "WTSCloudAuthConvertAssertionToSerializedUserCredential",
    "WTSCloudAuthDuplicateSerializedUserCredential",
    "WTSCloudAuthGetServerNonce",
    "WTSCloudAuthNetworkLogonWithSerializedCredential",
    "WTSCloudAuthOpen",
    "WTSConnectSessionA",
    "WTSConnectSessionW",
    "WTSCreateListenerA",
    "WTSCreateListenerW",
    "WTSDisconnectSession",
    "WTSEnableChildSessions",
    "WTSEnumerateListenersA",
    "WTSEnumerateListenersW",
    "WTSEnumerateProcessesA",
    "WTSEnumerateProcessesExA",
    "WTSEnumerateProcessesExW",
    "WTSEnumerateProcessesW",
    "WTSEnumerateServersA",
    "WTSEnumerateServersW",
    "WTSEnumerateSessionsA",
    "WTSEnumerateSessionsExA",
    "WTSEnumerateSessionsExW",
    "WTSEnumerateSessionsW",
    "WTSFreeMemory",
    "WTSFreeMemoryExA",
    "WTSFreeMemoryExW",
    "WTSGetChildSessionId",
    "WTSGetListenerSecurityA",
    "WTSGetListenerSecurityW",
    "WTSIsChildSessionsEnabled",
    "WTSLogoffSession",
    "WTSOpenServerA",
    "WTSOpenServerExA",
    "WTSOpenServerExW",
    "WTSOpenServerW",
    "WTSQueryListenerConfigA",
    "WTSQueryListenerConfigW",
    "WTSQuerySessionInformationA",
    "WTSQuerySessionInformationW",
    "WTSQueryUserConfigA",
    "WTSQueryUserConfigW",
    "WTSQueryUserToken",
    "WTSRegisterSessionNotification",
    "WTSRegisterSessionNotificationEx",
    "WTSSendMessageA",
    "WTSSendMessageW",
    "WTSSetListenerSecurityA",
    "WTSSetListenerSecurityW",
    "WTSSetRenderHint",
    "WTSSetSessionInformationA",
    "WTSSetSessionInformationW",
    "WTSSetUserConfigA",
    "WTSSetUserConfigW",
    "WTSShutdownSystem",
    "WTSStartRemoteControlSessionA",
    "WTSStartRemoteControlSessionW",
    "WTSStopRemoteControlSession",
    "WTSTerminateProcess",
    "WTSUnRegisterSessionNotification",
    "WTSUnRegisterSessionNotificationEx",
    "WTSVirtualChannelClose",
    "WTSVirtualChannelOpen",
    "WTSVirtualChannelOpenEx",
    "WTSVirtualChannelPurgeInput",
    "WTSVirtualChannelPurgeOutput",
    "WTSVirtualChannelQuery",
    "WTSVirtualChannelRead",
    "WTSVirtualChannelWrite",
    "WTSWaitSystemEvent",
];

const ZERO_ATOMIC: AtomicUsize = AtomicUsize::new(0);

#[no_mangle]
pub static WTS_PTABLE: [AtomicUsize; 78] = [ZERO_ATOMIC; 78];

static RESOLVE_ONCE: Once = Once::new();

extern "system" {
    fn GetSystemDirectoryW(lpBuffer: *mut u16, uSize: u32) -> u32;
    fn LoadLibraryW(lpLibFileName: *const u16) -> *mut c_void;
    fn GetProcAddress(hModule: *mut c_void, lpProcName: *const i8) -> *const c_void;
}

#[no_mangle]
pub extern "C" fn wts_resolve_all() {
    RESOLVE_ONCE.call_once(|| unsafe {
        let mut sys_dir = [0u16; 260];
        let len = GetSystemDirectoryW(sys_dir.as_mut_ptr(), sys_dir.len() as u32) as usize;
        if len == 0 || len >= sys_dir.len() {
            return;
        }

        let mut path_utf16: Vec<u16> = sys_dir[..len].to_vec();
        for ch in "\\wtsapi32.dll\0".encode_utf16() {
            path_utf16.push(ch);
        }

        let hmod = LoadLibraryW(path_utf16.as_ptr());
        if hmod.is_null() {
            return;
        }

        for (i, name) in WTS_EXPORT_NAMES.iter().enumerate() {
            if let Ok(cname) = CString::new(*name) {
                let addr = GetProcAddress(hmod, cname.as_ptr());
                WTS_PTABLE[i].store(addr as usize, Ordering::Release);
            }
        }
    });
}

global_asm!(
    r#"
    .section .text
    wts_dispatch_stub:
        lea r10, [rip + WTS_PTABLE]
        mov r10, qword ptr [r10 + rax*8]
        test r10, r10
        jnz 1f

        push rax
        push rcx
        push rdx
        push r8
        push r9
        sub rsp, 0x60
        movdqu xmmword ptr [rsp + 0x20], xmm0
        movdqu xmmword ptr [rsp + 0x30], xmm1
        movdqu xmmword ptr [rsp + 0x40], xmm2
        movdqu xmmword ptr [rsp + 0x50], xmm3
        call wts_resolve_all
        movdqu xmm3, xmmword ptr [rsp + 0x50]
        movdqu xmm2, xmmword ptr [rsp + 0x40]
        movdqu xmm1, xmmword ptr [rsp + 0x30]
        movdqu xmm0, xmmword ptr [rsp + 0x20]
        add rsp, 0x60
        pop r9
        pop r8
        pop rdx
        pop rcx
        pop rax

        lea r10, [rip + WTS_PTABLE]
        mov r10, qword ptr [r10 + rax*8]
        test r10, r10
        jz 2f
    1:
        jmp r10
    2:
        xor eax, eax
        ret

    .macro WTS_STUB idx, name
        .globl \name
        \name:
            mov eax, \idx
            jmp wts_dispatch_stub
    .endm

    WTS_STUB 0,  EXPERIMENTAL_WTSCreateHeadlessSession
    WTS_STUB 1,  EXPERIMENTAL_WTSStopHeadlessSession
    WTS_STUB 2,  IsInteractiveUserSession
    WTS_STUB 3,  QueryActiveSession
    WTS_STUB 4,  QueryUserToken
    WTS_STUB 5,  RegisterUsertokenForNoWinlogon
    WTS_STUB 6,  WTSActiveSessionExists
    WTS_STUB 7,  WTSCloseServer
    WTS_STUB 8,  WTSCloudAuthClose
    WTS_STUB 9,  WTSCloudAuthConvertAssertionToSerializedUserCredential
    WTS_STUB 10, WTSCloudAuthDuplicateSerializedUserCredential
    WTS_STUB 11, WTSCloudAuthGetServerNonce
    WTS_STUB 12, WTSCloudAuthNetworkLogonWithSerializedCredential
    WTS_STUB 13, WTSCloudAuthOpen
    WTS_STUB 14, WTSConnectSessionA
    WTS_STUB 15, WTSConnectSessionW
    WTS_STUB 16, WTSCreateListenerA
    WTS_STUB 17, WTSCreateListenerW
    WTS_STUB 18, WTSDisconnectSession
    WTS_STUB 19, WTSEnableChildSessions
    WTS_STUB 20, WTSEnumerateListenersA
    WTS_STUB 21, WTSEnumerateListenersW
    WTS_STUB 22, WTSEnumerateProcessesA
    WTS_STUB 23, WTSEnumerateProcessesExA
    WTS_STUB 24, WTSEnumerateProcessesExW
    WTS_STUB 25, WTSEnumerateProcessesW
    WTS_STUB 26, WTSEnumerateServersA
    WTS_STUB 27, WTSEnumerateServersW
    WTS_STUB 28, WTSEnumerateSessionsA
    WTS_STUB 29, WTSEnumerateSessionsExA
    WTS_STUB 30, WTSEnumerateSessionsExW
    WTS_STUB 31, WTSEnumerateSessionsW
    WTS_STUB 32, WTSFreeMemory
    WTS_STUB 33, WTSFreeMemoryExA
    WTS_STUB 34, WTSFreeMemoryExW
    WTS_STUB 35, WTSGetChildSessionId
    WTS_STUB 36, WTSGetListenerSecurityA
    WTS_STUB 37, WTSGetListenerSecurityW
    WTS_STUB 38, WTSIsChildSessionsEnabled
    WTS_STUB 39, WTSLogoffSession
    WTS_STUB 40, WTSOpenServerA
    WTS_STUB 41, WTSOpenServerExA
    WTS_STUB 42, WTSOpenServerExW
    WTS_STUB 43, WTSOpenServerW
    WTS_STUB 44, WTSQueryListenerConfigA
    WTS_STUB 45, WTSQueryListenerConfigW
    WTS_STUB 46, WTSQuerySessionInformationA
    WTS_STUB 47, WTSQuerySessionInformationW
    WTS_STUB 48, WTSQueryUserConfigA
    WTS_STUB 49, WTSQueryUserConfigW
    WTS_STUB 50, WTSQueryUserToken
    WTS_STUB 51, WTSRegisterSessionNotification
    WTS_STUB 52, WTSRegisterSessionNotificationEx
    WTS_STUB 53, WTSSendMessageA
    WTS_STUB 54, WTSSendMessageW
    WTS_STUB 55, WTSSetListenerSecurityA
    WTS_STUB 56, WTSSetListenerSecurityW
    WTS_STUB 57, WTSSetRenderHint
    WTS_STUB 58, WTSSetSessionInformationA
    WTS_STUB 59, WTSSetSessionInformationW
    WTS_STUB 60, WTSSetUserConfigA
    WTS_STUB 61, WTSSetUserConfigW
    WTS_STUB 62, WTSShutdownSystem
    WTS_STUB 63, WTSStartRemoteControlSessionA
    WTS_STUB 64, WTSStartRemoteControlSessionW
    WTS_STUB 65, WTSStopRemoteControlSession
    WTS_STUB 66, WTSTerminateProcess
    WTS_STUB 67, WTSUnRegisterSessionNotification
    WTS_STUB 68, WTSUnRegisterSessionNotificationEx
    WTS_STUB 69, WTSVirtualChannelClose
    WTS_STUB 70, WTSVirtualChannelOpen
    WTS_STUB 71, WTSVirtualChannelOpenEx
    WTS_STUB 72, WTSVirtualChannelPurgeInput
    WTS_STUB 73, WTSVirtualChannelPurgeOutput
    WTS_STUB 74, WTSVirtualChannelQuery
    WTS_STUB 75, WTSVirtualChannelRead
    WTS_STUB 76, WTSVirtualChannelWrite
    WTS_STUB 77, WTSWaitSystemEvent
    "#
);
