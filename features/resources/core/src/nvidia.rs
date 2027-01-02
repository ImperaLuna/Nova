use crate::gpu::GpuReading;
use nova_resources_api::Vram;
use std::ffi::{CStr, CString, c_int, c_uint, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

// NVML instead of running nvidia-smi: with driver 595.104.02 and glibc 2.44 nvidia-smi crashed in the dynamic loader:
// https://linear.app/imperaluna/issue/IMP-104
const LIBRARY: &str = "libnvidia-ml.so.1";
const NIXOS_DRIVER_DIR: &str = "/run/opengl-driver/lib";
const SUCCESS: c_int = 0;
const TEMPERATURE_GPU: c_uint = 0;

pub fn library_paths() -> Vec<PathBuf> {
    vec![PathBuf::from(LIBRARY), Path::new(NIXOS_DRIVER_DIR).join(LIBRARY)]
}

type Device = *mut c_void;

#[repr(C)]
#[derive(Default)]
struct Utilization {
    gpu: c_uint,
    memory: c_uint,
}

#[repr(C)]
#[derive(Default)]
struct Memory {
    total: u64,
    free: u64,
    used: u64,
}

// The first version counts what the driver reserves as used, which nvidia-smi doesn't:
// https://docs.nvidia.com/deploy/nvml-api/latest/api/structnvmlMemory__v2__t.html
#[repr(C)]
#[derive(Default)]
struct MemoryV2 {
    version: c_uint,
    total: u64,
    reserved: u64,
    free: u64,
    used: u64,
}

const MEMORY_V2: c_uint = size_of::<MemoryV2>() as c_uint | (2 << 24);

type Start = unsafe extern "C" fn() -> c_int;
type DeviceByIndex = unsafe extern "C" fn(c_uint, *mut Device) -> c_int;
type GetUtilization = unsafe extern "C" fn(Device, *mut Utilization) -> c_int;
type GetTemperature = unsafe extern "C" fn(Device, c_uint, *mut c_uint) -> c_int;
type GetMemory = unsafe extern "C" fn(Device, *mut Memory) -> c_int;
type GetMemoryV2 = unsafe extern "C" fn(Device, *mut MemoryV2) -> c_int;

#[derive(Clone, Copy)]
struct Calls {
    init: Start,
    shutdown: Start,
    device_by_index: DeviceByIndex,
    utilization: GetUtilization,
    temperature: Option<GetTemperature>,
    memory: Option<GetMemory>,
    memory_v2: Option<GetMemoryV2>,
}

impl Calls {
    fn find(handle: *mut c_void) -> Option<Self> {
        // SAFETY: `handle` is open, and each type is NVML's documented signature for the name (nvml.h).
        unsafe {
            Some(Self {
                init: symbol(handle, c"nvmlInit_v2")?,
                shutdown: symbol(handle, c"nvmlShutdown")?,
                device_by_index: symbol(handle, c"nvmlDeviceGetHandleByIndex_v2")?,
                utilization: symbol(handle, c"nvmlDeviceGetUtilizationRates")?,
                temperature: symbol(handle, c"nvmlDeviceGetTemperature"),
                memory: symbol(handle, c"nvmlDeviceGetMemoryInfo"),
                memory_v2: symbol(handle, c"nvmlDeviceGetMemoryInfo_v2"),
            })
        }
    }
}

unsafe fn symbol<Call: Copy>(handle: *mut c_void, name: &CStr) -> Option<Call> {
    const { assert!(size_of::<Call>() == size_of::<*mut c_void>()) };
    // SAFETY: the caller's promise, and `name` ends in NUL.
    let found = unsafe { libc::dlsym(handle, name.as_ptr()) };
    // SAFETY: the caller's promise, and the sizes are equal.
    (!found.is_null()).then(|| unsafe { std::mem::transmute_copy::<*mut c_void, Call>(&found) })
}

// Starting NVML loads libcuda (about 19 MB), so the library is loaded only while resources are watched:
// https://linear.app/imperaluna/issue/IMP-151
pub struct Library {
    handle: *mut c_void,
    calls: Calls,
}

impl Library {
    pub fn open(paths: &[PathBuf]) -> Option<Self> {
        paths.iter().find_map(|path| Self::open_one(path))
    }

    fn open_one(path: &Path) -> Option<Self> {
        let name = CString::new(path.as_os_str().as_bytes()).ok()?;
        // SAFETY: a valid C string. The handle is closed only when the
        // `Library` holding the functions below is dropped.
        let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if handle.is_null() {
            return None;
        }
        let Some(calls) = Calls::find(handle) else {
            // SAFETY: opened above, and nothing from it is kept.
            unsafe { libc::dlclose(handle) };
            return None;
        };
        Some(Self { handle, calls })
    }

    pub fn start(self) -> Result<Nvml, String> {
        // SAFETY: no arguments; NVML counts starts and shutdowns.
        let status = unsafe { (self.calls.init)() };
        if status != SUCCESS {
            return Err(format!("nvmlInit_v2 returned {status}"));
        }
        let mut device: Device = std::ptr::null_mut();
        // SAFETY: NVML is started and `device` is a valid out pointer.
        let status = unsafe { (self.calls.device_by_index)(0, &raw mut device) };
        if status != SUCCESS {
            // SAFETY: balances the start above.
            unsafe { (self.calls.shutdown)() };
            return Err(format!("nvmlDeviceGetHandleByIndex_v2 returned {status}"));
        }
        Ok(Nvml { library: self, device })
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: opened in `open_one`; nothing outlives the `Library`.
        unsafe { libc::dlclose(self.handle) };
    }
}

pub struct Nvml {
    library: Library,
    device: Device,
}

// SAFETY: NVML's calls are thread-safe, the device handle is only an id
// NVML hands back to itself, and dlclose may run on any thread.
unsafe impl Send for Nvml {}
// SAFETY: as for `Nvml`: the handle is only passed back to dlsym and dlclose.
unsafe impl Send for Library {}

impl Nvml {
    pub fn read(&self) -> GpuReading {
        GpuReading { busy: self.busy(), temperature: self.temperature(), vram: self.vram() }
    }

    fn busy(&self) -> Option<f32> {
        let mut utilization = Utilization::default();
        // SAFETY: a device from this started NVML, and a valid out pointer.
        let status = unsafe { (self.library.calls.utilization)(self.device, &raw mut utilization) };
        (status == SUCCESS && utilization.gpu <= 100).then_some(utilization.gpu as f32)
    }

    fn temperature(&self) -> Option<f32> {
        let mut degrees: c_uint = 0;
        // SAFETY: a device from this started NVML, and a valid out pointer.
        let status = unsafe { (self.library.calls.temperature?)(self.device, TEMPERATURE_GPU, &raw mut degrees) };
        (status == SUCCESS).then_some(degrees as f32)
    }

    fn vram(&self) -> Option<Vram> {
        self.vram_v2().or_else(|| self.vram_v1())
    }

    fn vram_v2(&self) -> Option<Vram> {
        let mut memory = MemoryV2 { version: MEMORY_V2, ..MemoryV2::default() };
        // SAFETY: a device from this started NVML, and an out pointer to the struct its version names.
        let status = unsafe { (self.library.calls.memory_v2?)(self.device, &raw mut memory) };
        (status == SUCCESS).then_some(Vram { used: memory.used, total: memory.total })
    }

    fn vram_v1(&self) -> Option<Vram> {
        let mut memory = Memory::default();
        // SAFETY: a device from this started NVML, and a valid out pointer.
        let status = unsafe { (self.library.calls.memory?)(self.device, &raw mut memory) };
        (status == SUCCESS).then_some(Vram { used: memory.used, total: memory.total })
    }
}

impl Drop for Nvml {
    fn drop(&mut self) {
        // SAFETY: balances the start that made it, before `library` unloads.
        unsafe { (self.library.calls.shutdown)() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_library_means_no_reading() {
        let missing = std::env::temp_dir().join("novad-no-such-dir").join(LIBRARY);
        assert!(Library::open(&[missing]).is_none());
        assert!(Library::open(&[]).is_none());
    }

    #[test]
    fn reads_the_gpu_where_there_is_one() {
        let Some(library) = Library::open(&library_paths()) else { return };
        let nvml = library.start().unwrap();
        let reading = nvml.read();
        assert!(reading.busy.is_some_and(|busy| (0.0..=100.0).contains(&busy)));
        assert!(reading.temperature.is_some_and(|degrees| (1.0..150.0).contains(&degrees)));
        assert!(reading.vram.is_some_and(|vram| vram.used > 0 && vram.used < vram.total));
        drop(nvml);
        let library = Library::open(&library_paths()).unwrap();
        assert!(library.start().unwrap().read().busy.is_some());
    }
}
