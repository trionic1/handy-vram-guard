use crate::state::VramSnapshot;
use std::ffi::{c_void, CStr};
use std::ptr;

const BYTES_PER_MB: f64 = 1024.0 * 1024.0;
const PDH_FMT_LARGE: u32 = 0x0000_0400;
const PDH_MORE_DATA: u32 = 0x8000_07D2;
const PDH_CSTATUS_VALID_DATA: u32 = 0x0000_0000;
const PDH_CSTATUS_NEW_DATA: u32 = 0x0000_0001;
const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
const DXGI_ADAPTER_FLAG_SOFTWARE: u32 = 2;

#[repr(C)]
#[derive(Default)]
struct NvmlMemory {
    total: u64,
    free: u64,
    used: u64,
}

#[repr(C)]
struct PdhFmtCounterValueItemLarge {
    sz_name: *mut u16,
    c_status: u32,
    _pad: u32,
    large_value: i64,
}

#[repr(C)]
struct ProcessEntry32W {
    dw_size: u32,
    cnt_usage: u32,
    th32_process_id: u32,
    th32_default_heap_id: usize,
    th32_module_id: u32,
    cnt_threads: u32,
    th32_parent_process_id: u32,
    pc_pri_class_base: i32,
    dw_flags: u32,
    sz_exe_file: [u16; 260],
}

#[repr(C)]
struct DxgiAdapterDesc1 {
    description: [u16; 128],
    vendor_id: u32,
    device_id: u32,
    sub_sys_id: u32,
    revision: u32,
    dedicated_video_memory: usize,
    dedicated_system_memory: usize,
    shared_system_memory: usize,
    adapter_luid_low: u32,
    adapter_luid_high: i32,
    flags: u32,
}

#[repr(C)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

type NvmlInitV2Fn = unsafe extern "C" fn() -> i32;
type NvmlShutdownFn = unsafe extern "C" fn() -> i32;
type NvmlGetCountFn = unsafe extern "C" fn(*mut u32) -> i32;
type NvmlGetHandleFn = unsafe extern "C" fn(u32, *mut *mut c_void) -> i32;
type NvmlGetNameFn = unsafe extern "C" fn(*mut c_void, *mut u8, u32) -> i32;
type NvmlGetMemInfoFn = unsafe extern "C" fn(*mut c_void, *mut NvmlMemory) -> i32;

type PdhOpenQueryWFn = unsafe extern "system" fn(*const u16, usize, *mut isize) -> u32;
type PdhAddEnglishCounterWFn = unsafe extern "system" fn(isize, *const u16, usize, *mut isize) -> u32;
type PdhCollectQueryDataFn = unsafe extern "system" fn(isize) -> u32;
type PdhGetFormattedCounterArrayWFn = unsafe extern "system" fn(isize, u32, *mut u32, *mut u32, *mut c_void) -> u32;
type PdhCloseQueryFn = unsafe extern "system" fn(isize) -> u32;

type CreateDxgiFactory1Fn = unsafe extern "system" fn(*const Guid, *mut *mut c_void) -> i32;

extern "system" {
    fn LoadLibraryW(lpLibFileName: *const u16) -> *mut c_void;
    fn FreeLibrary(hLibModule: *mut c_void) -> i32;
    fn GetProcAddress(hModule: *mut c_void, lpProcName: *const i8) -> *const c_void;
    fn GetSystemDirectoryW(lpBuffer: *mut u16, uSize: u32) -> u32;
    fn CreateToolhelp32Snapshot(dwFlags: u32, th32ProcessID: u32) -> *mut c_void;
    fn Process32FirstW(hSnapshot: *mut c_void, lppe: *mut ProcessEntry32W) -> i32;
    fn Process32NextW(hSnapshot: *mut c_void, lppe: *mut ProcessEntry32W) -> i32;
    fn CloseHandle(hObject: *mut c_void) -> i32;
}

struct DxgiAdapter {
    name: String,
    dedicated_bytes: u64,
    luid_low: u32,
    luid_high: i32,
}

#[derive(Debug, Clone)]
pub struct GpuEntry {
    pub index: u32,
    pub name: String,
    pub provider: String,
}

pub struct VramMonitor {
    nvml_lib: *mut c_void,
    nvml_init: bool,
    nvml_shutdown: Option<NvmlShutdownFn>,
    nvml_get_count: Option<NvmlGetCountFn>,
    nvml_get_handle: Option<NvmlGetHandleFn>,
    nvml_get_name: Option<NvmlGetNameFn>,
    nvml_get_mem: Option<NvmlGetMemInfoFn>,

    pdh_lib: *mut c_void,
    pdh_open: Option<PdhOpenQueryWFn>,
    pdh_add: Option<PdhAddEnglishCounterWFn>,
    pdh_collect: Option<PdhCollectQueryDataFn>,
    pdh_array: Option<PdhGetFormattedCounterArrayWFn>,
    pdh_close: Option<PdhCloseQueryFn>,
    pdh_query: isize,
    pdh_proc_counter: isize,
    pdh_adapter_counter: isize,
    pdh_primed: bool,

    dxgi_adapters: Option<Vec<DxgiAdapter>>,
}

unsafe impl Send for VramMonitor {}

impl VramMonitor {
    pub fn new() -> Self {
        let mut s = Self {
            nvml_lib: ptr::null_mut(),
            nvml_init: false,
            nvml_shutdown: None,
            nvml_get_count: None,
            nvml_get_handle: None,
            nvml_get_name: None,
            nvml_get_mem: None,
            pdh_lib: ptr::null_mut(),
            pdh_open: None,
            pdh_add: None,
            pdh_collect: None,
            pdh_array: None,
            pdh_close: None,
            pdh_query: 0,
            pdh_proc_counter: 0,
            pdh_adapter_counter: 0,
            pdh_primed: false,
            dxgi_adapters: None,
        };
        s.init_nvml();
        s.init_pdh();
        s
    }

    pub fn list_gpus(&mut self) -> Vec<GpuEntry> {
        let mut out = Vec::new();
        if self.nvml_init {
            if let (Some(get_count), Some(get_handle), Some(get_name)) =
                (self.nvml_get_count, self.nvml_get_handle, self.nvml_get_name)
            {
                let mut count = 0u32;
                if unsafe { get_count(&mut count) } == 0 && count > 0 && count < 32 {
                    let mut buf = [0u8; 128];
                    for i in 0..count {
                        let mut dev = ptr::null_mut();
                        if unsafe { get_handle(i, &mut dev) } == 0
                            && unsafe { get_name(dev, buf.as_mut_ptr(), buf.len() as u32) } == 0
                        {
                            let name = CStr::from_bytes_until_nul(&buf)
                                .ok()
                                .and_then(|s| s.to_str().ok())
                                .unwrap_or("NVIDIA GPU")
                                .trim()
                                .to_string();
                            out.push(GpuEntry {
                                index: i,
                                name,
                                provider: "NVML".to_string(),
                            });
                        }
                    }
                }
            }
        }

        if out.is_empty() {
            let adapters = self.ensure_dxgi_adapters();
            for (idx, a) in adapters.iter().enumerate() {
                out.push(GpuEntry {
                    index: idx as u32,
                    name: a.name.clone(),
                    provider: "PDH+DXGI".to_string(),
                });
            }
        }
        out
    }

    pub fn sample(&mut self, gpu_index: u32, exclude_handy_vram: bool) -> VramSnapshot {
        let (gpu_name, provider, total_mb, used_mb, free_mb) =
            if let Some(v) = self.sample_nvml(gpu_index) {
                v
            } else if let Some(v) = self.sample_pdh_dxgi(gpu_index) {
                v
            } else {
                return VramSnapshot {
                    gpu_name: "Unavailable".into(),
                    provider: "None".into(),
                    total_mb: 0.0,
                    used_mb: 0.0,
                    free_mb: 0.0,
                    handy_used_mb: 0.0,
                    effective_used_mb: 0.0,
                    effective_free_mb: 0.0,
                    effective_used_pct: 0.0,
                };
            };

        let handy_pids = collect_handy_pids();
        let handy_mb = self.sample_handy_vram_mb(&handy_pids);
        let eff_used = if exclude_handy_vram {
            (used_mb - handy_mb).max(0.0)
        } else {
            used_mb
        };
        let eff_free = if total_mb > 0.0 {
            (total_mb - eff_used).clamp(0.0, total_mb)
        } else {
            free_mb.max(0.0)
        };
        let eff_pct = if total_mb > 0.0 {
            ((eff_used / total_mb) * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };

        VramSnapshot {
            gpu_name,
            provider,
            total_mb,
            used_mb,
            free_mb,
            handy_used_mb: handy_mb,
            effective_used_mb: eff_used,
            effective_free_mb: eff_free,
            effective_used_pct: eff_pct,
        }
    }

    fn init_nvml(&mut self) {
        unsafe {
            let mut sys_dir = [0u16; 260];
            let n = GetSystemDirectoryW(sys_dir.as_mut_ptr(), sys_dir.len() as u32) as usize;
            let mut lib = ptr::null_mut();
            if n > 0 && n < sys_dir.len() {
                let mut p: Vec<u16> = sys_dir[..n].to_vec();
                p.extend("\\nvml.dll\0".encode_utf16());
                lib = LoadLibraryW(p.as_ptr());
            }
            if lib.is_null() {
                let p: Vec<u16> = "nvml.dll\0".encode_utf16().collect();
                lib = LoadLibraryW(p.as_ptr());
            }
            if lib.is_null() {
                return;
            }
            self.nvml_lib = lib;

            macro_rules! load_fn {
                ($name:literal, $ty:ty) => {{
                    let p = GetProcAddress(lib, concat!($name, "\0").as_ptr() as *const i8);
                    if p.is_null() {
                        None
                    } else {
                        Some(std::mem::transmute::<*const c_void, $ty>(p))
                    }
                }};
            }

            let Some(init_fn) = load_fn!("nvmlInit_v2", NvmlInitV2Fn) else {
                return;
            };
            self.nvml_shutdown = load_fn!("nvmlShutdown", NvmlShutdownFn);
            self.nvml_get_count = load_fn!("nvmlDeviceGetCount_v2", NvmlGetCountFn);
            self.nvml_get_handle = load_fn!("nvmlDeviceGetHandleByIndex_v2", NvmlGetHandleFn);
            self.nvml_get_name = load_fn!("nvmlDeviceGetName", NvmlGetNameFn);
            self.nvml_get_mem = load_fn!("nvmlDeviceGetMemoryInfo", NvmlGetMemInfoFn);

            if init_fn() == 0 {
                self.nvml_init = true;
            }
        }
    }

    fn sample_nvml(&self, gpu_index: u32) -> Option<(String, String, f64, f64, f64)> {
        if !self.nvml_init {
            return None;
        }
        let get_count = self.nvml_get_count?;
        let get_handle = self.nvml_get_handle?;
        let get_name = self.nvml_get_name?;
        let get_mem = self.nvml_get_mem?;

        unsafe {
            let mut count = 0u32;
            if get_count(&mut count) != 0 || count == 0 {
                return None;
            }
            let idx = if gpu_index < count { gpu_index } else { 0 };
            let mut dev = ptr::null_mut();
            if get_handle(idx, &mut dev) != 0 {
                return None;
            }
            let mut mem = NvmlMemory::default();
            if get_mem(dev, &mut mem) != 0 || mem.total == 0 {
                return None;
            }
            let mut name_buf = [0u8; 128];
            let name = if get_name(dev, name_buf.as_mut_ptr(), name_buf.len() as u32) == 0 {
                CStr::from_bytes_until_nul(&name_buf)
                    .ok()
                    .and_then(|s| s.to_str().ok())
                    .unwrap_or("NVIDIA GPU")
                    .trim()
                    .to_string()
            } else {
                format!("NVIDIA GPU #{idx}")
            };

            let total_mb = (mem.total as f64) / BYTES_PER_MB;
            let used_mb = (mem.used as f64) / BYTES_PER_MB;
            let free_mb = (mem.free as f64) / BYTES_PER_MB;
            if total_mb.is_finite() && total_mb > 0.0 && used_mb.is_finite() && free_mb.is_finite() {
                Some((name, "NVML".into(), total_mb, used_mb, free_mb))
            } else {
                None
            }
        }
    }

    fn init_pdh(&mut self) {
        unsafe {
            if self.pdh_lib.is_null() {
                let p: Vec<u16> = "pdh.dll\0".encode_utf16().collect();
                self.pdh_lib = LoadLibraryW(p.as_ptr());
                if self.pdh_lib.is_null() {
                    return;
                }

                macro_rules! load_pdh {
                    ($name:literal, $ty:ty) => {{
                        let ptr = GetProcAddress(self.pdh_lib, concat!($name, "\0").as_ptr() as *const i8);
                        if ptr.is_null() {
                            None
                        } else {
                            Some(std::mem::transmute::<*const c_void, $ty>(ptr))
                        }
                    }};
                }

                self.pdh_open = load_pdh!("PdhOpenQueryW", PdhOpenQueryWFn);
                self.pdh_add = load_pdh!("PdhAddEnglishCounterW", PdhAddEnglishCounterWFn);
                self.pdh_collect = load_pdh!("PdhCollectQueryData", PdhCollectQueryDataFn);
                self.pdh_array = load_pdh!("PdhGetFormattedCounterArrayW", PdhGetFormattedCounterArrayWFn);
                self.pdh_close = load_pdh!("PdhCloseQuery", PdhCloseQueryFn);
            }

            let (Some(open), Some(add), Some(collect)) = (self.pdh_open, self.pdh_add, self.pdh_collect) else {
                return;
            };

            let mut q = 0isize;
            if open(ptr::null(), 0, &mut q) != 0 {
                return;
            }
            self.pdh_query = q;

            let proc_path: Vec<u16> = "\\GPU Process Memory(*)\\Dedicated Usage\0".encode_utf16().collect();
            let mut pc = 0isize;
            if add(q, proc_path.as_ptr(), 0, &mut pc) == 0 {
                self.pdh_proc_counter = pc;
            }

            let adp_path: Vec<u16> = "\\GPU Adapter Memory(*)\\Dedicated Usage\0".encode_utf16().collect();
            let mut ac = 0isize;
            if add(q, adp_path.as_ptr(), 0, &mut ac) == 0 {
                self.pdh_adapter_counter = ac;
            }

            if self.pdh_proc_counter != 0 || self.pdh_adapter_counter != 0 {
                self.pdh_primed = collect(q) == 0;
            }
        }
    }

    fn ensure_pdh_collected(&mut self) {
        if self.pdh_query == 0 {
            self.init_pdh();
        }
        let Some(collect) = self.pdh_collect else { return; };
        if self.pdh_query == 0 {
            return;
        }
        unsafe {
            if collect(self.pdh_query) != 0 {
                self.close_pdh_query();
                self.init_pdh();
                return;
            }
            if !self.pdh_primed {
                self.pdh_primed = collect(self.pdh_query) == 0;
            }
        }
    }

    fn read_pdh_array(&self, counter: isize) -> Vec<(String, i64)> {
        let mut out = Vec::new();
        let Some(get_arr) = self.pdh_array else { return out; };
        if counter == 0 {
            return out;
        }

        unsafe {
            let mut buf_size = 0u32;
            let mut count = 0u32;
            let status = get_arr(counter, PDH_FMT_LARGE, &mut buf_size, &mut count, ptr::null_mut());
            if status != PDH_MORE_DATA || buf_size == 0 {
                return out;
            }

            let mut buf = vec![0u8; buf_size as usize];
            let status = get_arr(
                counter,
                PDH_FMT_LARGE,
                &mut buf_size,
                &mut count,
                buf.as_mut_ptr() as *mut c_void,
            );
            if status != 0 || count == 0 || count > 16384 {
                return out;
            }

            let items = std::slice::from_raw_parts(
                buf.as_ptr() as *const PdhFmtCounterValueItemLarge,
                count as usize,
            );
            for item in items {
                if item.c_status != PDH_CSTATUS_VALID_DATA && item.c_status != PDH_CSTATUS_NEW_DATA {
                    continue;
                }
                if item.sz_name.is_null() {
                    continue;
                }
                let mut len = 0usize;
                while *item.sz_name.add(len) != 0 && len < 512 {
                    len += 1;
                }
                let name = String::from_utf16_lossy(std::slice::from_raw_parts(item.sz_name, len));
                out.push((name, item.large_value));
            }
        }
        out
    }

    fn sample_handy_vram_mb(&mut self, pids: &[u32]) -> f64 {
        if pids.is_empty() || self.pdh_proc_counter == 0 {
            return 0.0;
        }
        self.ensure_pdh_collected();
        let items = self.read_pdh_array(self.pdh_proc_counter);
        let mut total_bytes = 0i64;
        for (name, val) in items {
            if val <= 0 {
                continue;
            }
            for &pid in pids {
                let prefix = format!("pid_{pid}_");
                if name.len() >= prefix.len() && name[..prefix.len()].eq_ignore_ascii_case(&prefix) {
                    total_bytes += val;
                    break;
                }
            }
        }
        (total_bytes as f64) / BYTES_PER_MB
    }

    fn ensure_dxgi_adapters(&mut self) -> &[DxgiAdapter] {
        if self.dxgi_adapters.is_none() {
            self.dxgi_adapters = Some(enumerate_dxgi_adapters());
        }
        self.dxgi_adapters.as_deref().unwrap_or(&[])
    }

    fn sample_pdh_dxgi(&mut self, gpu_index: u32) -> Option<(String, String, f64, f64, f64)> {
        self.ensure_pdh_collected();
        let adapters = self.ensure_dxgi_adapters();
        if adapters.is_empty() {
            return None;
        }
        let idx = if (gpu_index as usize) < adapters.len() { gpu_index as usize } else { 0 };
        let name = adapters[idx].name.clone();
        let dedicated = adapters[idx].dedicated_bytes;
        let luid_low = adapters[idx].luid_low;
        let luid_high = adapters[idx].luid_high;
        if dedicated == 0 {
            return None;
        }

        let needle = format!("luid_0x{luid_high:08x}_0x{luid_low:08x}_");
        let mut used_bytes = 0i64;
        for (inst, val) in self.read_pdh_array(self.pdh_adapter_counter) {
            if inst.to_ascii_lowercase().contains(&needle) && val > used_bytes {
                used_bytes = val;
            }
        }

        let total_mb = (dedicated as f64) / BYTES_PER_MB;
        let used_mb = ((used_bytes as f64) / BYTES_PER_MB).clamp(0.0, total_mb);
        let free_mb = (total_mb - used_mb).max(0.0);
        Some((name, "PDH+DXGI".into(), total_mb, used_mb, free_mb))
    }

    fn close_pdh_query(&mut self) {
        if self.pdh_query != 0 {
            if let Some(close) = self.pdh_close {
                unsafe { close(self.pdh_query); }
            }
            self.pdh_query = 0;
            self.pdh_proc_counter = 0;
            self.pdh_adapter_counter = 0;
            self.pdh_primed = false;
        }
    }
}

impl Drop for VramMonitor {
    fn drop(&mut self) {
        self.close_pdh_query();
        if !self.pdh_lib.is_null() {
            unsafe { FreeLibrary(self.pdh_lib); }
            self.pdh_lib = ptr::null_mut();
        }
        if self.nvml_init {
            if let Some(sh) = self.nvml_shutdown {
                unsafe { sh(); }
            }
            self.nvml_init = false;
        }
        if !self.nvml_lib.is_null() {
            unsafe { FreeLibrary(self.nvml_lib); }
            self.nvml_lib = ptr::null_mut();
        }
    }
}

fn collect_handy_pids() -> Vec<u32> {
    let mut pids = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_null() || snap as isize == -1 {
            return pids;
        }

        let mut pe: ProcessEntry32W = std::mem::zeroed();
        pe.dw_size = std::mem::size_of::<ProcessEntry32W>() as u32;
        if Process32FirstW(snap, &mut pe) != 0 {
            loop {
                let len = pe.sz_exe_file.iter().position(|&c| c == 0).unwrap_or(pe.sz_exe_file.len());
                let exe = String::from_utf16_lossy(&pe.sz_exe_file[..len]);
                if exe.eq_ignore_ascii_case("handy.exe") {
                    pids.push(pe.th32_process_id);
                }
                if Process32NextW(snap, &mut pe) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    pids
}

fn enumerate_dxgi_adapters() -> Vec<DxgiAdapter> {
    let mut list = Vec::new();
    unsafe {
        let p: Vec<u16> = "dxgi.dll\0".encode_utf16().collect();
        let lib = LoadLibraryW(p.as_ptr());
        if lib.is_null() {
            return list;
        }
        let proc = GetProcAddress(lib, b"CreateDXGIFactory1\0".as_ptr() as *const i8);
        if proc.is_null() {
            FreeLibrary(lib);
            return list;
        }
        let create_factory: CreateDxgiFactory1Fn = std::mem::transmute(proc);
        // IID_IDXGIFactory1 = {770aae78-f26f-4dba-a829-253c83d1b387}
        let iid = Guid {
            data1: 0x770aae78,
            data2: 0xf26f,
            data3: 0x4dba,
            data4: [0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87],
        };

        let mut factory: *mut c_void = ptr::null_mut();
        if create_factory(&iid, &mut factory) >= 0 && !factory.is_null() {
            let vtbl = *(factory as *const *const usize);
            // IDXGIFactory1::EnumAdapters1 is slot 12
            let enum_adapters1: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
                std::mem::transmute(*vtbl.add(12));
            let release_factory: unsafe extern "system" fn(*mut c_void) -> u32 =
                std::mem::transmute(*vtbl.add(2));

            for idx in 0..16u32 {
                let mut adapter: *mut c_void = ptr::null_mut();
                if enum_adapters1(factory, idx, &mut adapter) < 0 || adapter.is_null() {
                    break;
                }
                let avtbl = *(adapter as *const *const usize);
                // IDXGIAdapter1::GetDesc1 is slot 10
                let get_desc1: unsafe extern "system" fn(*mut c_void, *mut DxgiAdapterDesc1) -> i32 =
                    std::mem::transmute(*avtbl.add(10));
                let release_adapter: unsafe extern "system" fn(*mut c_void) -> u32 =
                    std::mem::transmute(*avtbl.add(2));

                let mut desc: DxgiAdapterDesc1 = std::mem::zeroed();
                if get_desc1(adapter, &mut desc) >= 0 {
                    let is_sw = (desc.flags & DXGI_ADAPTER_FLAG_SOFTWARE) != 0;
                    let vram = desc.dedicated_video_memory as u64;
                    if !is_sw && vram > 0 {
                        let len = desc.description.iter().position(|&c| c == 0).unwrap_or(desc.description.len());
                        let name = String::from_utf16_lossy(&desc.description[..len]).trim().to_string();
                        list.push(DxgiAdapter {
                            name,
                            dedicated_bytes: vram,
                            luid_low: desc.adapter_luid_low,
                            luid_high: desc.adapter_luid_high,
                        });
                    }
                }
                release_adapter(adapter);
            }
            release_factory(factory);
        }
        FreeLibrary(lib);
    }
    list.sort_by(|a, b| b.dedicated_bytes.cmp(&a.dedicated_bytes));
    list
}
