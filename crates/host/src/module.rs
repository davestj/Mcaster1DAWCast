//! Loading the code of a VST3 plugin.

use std::path::Path;

use anyhow::{Context, Result, ensure};
use vst3::Steinberg::IPluginFactory;

type Factory = unsafe extern "system" fn() -> *mut IPluginFactory;

#[cfg(target_os = "macos")]
pub type Module = objc2_core_foundation::CFRetained<objc2_core_foundation::CFBundle>;

/// # Safety
/// Runs the plugin's own code. The module must outlive all that comes from the factory.
#[cfg(target_os = "macos")]
pub unsafe fn load(path: &Path) -> Result<(Module, *mut IPluginFactory)> {
    use objc2_core_foundation::{CFBundle, CFString, CFURL};
    unsafe {
        let url = CFURL::from_directory_path(path).context("bad plugin path")?;
        let bundle = CFBundle::new(None, Some(&url)).context("not a plugin bundle")?;
        ensure!(bundle.load_executable(), "macOS would not load {}", path.display());
        let symbol = |n: &str| bundle.function_pointer_for_name(Some(&CFString::from_str(n)));
        let entry = symbol("bundleEntry");
        if !entry.is_null() {
            let entry: unsafe extern "C" fn(*const CFBundle) -> bool = std::mem::transmute(entry);
            ensure!(entry(&*bundle), "the plugin refused to start");
        }
        let get = symbol("GetPluginFactory");
        ensure!(!get.is_null(), "no VST3 factory in {}", path.display());
        let get: Factory = std::mem::transmute(get);
        Ok((bundle, get()))
    }
}

/// Never unloaded: the process ends with its plugin.
#[cfg(not(target_os = "macos"))]
pub struct Module;

/// # Safety
/// Runs the plugin's own code.
#[cfg(target_os = "linux")]
pub unsafe fn load(path: &Path) -> Result<(Module, *mut IPluginFactory)> {
    use std::ffi::{CStr, CString, c_void};
    use std::os::unix::ffi::OsStrExt;
    let file = program(path).with_context(|| format!("{} isn't made for this kind of computer", path.display()))?;
    let name = CString::new(file.as_os_str().as_bytes())?;
    unsafe {
        let library = libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
        if library.is_null() {
            let why = libc::dlerror();
            let why = if why.is_null() { "unknown error".into() } else { CStr::from_ptr(why).to_string_lossy().into_owned() };
            anyhow::bail!("Linux would not load it: {why}");
        }
        let entry = libc::dlsym(library, c"ModuleEntry".as_ptr());
        if !entry.is_null() {
            let entry: unsafe extern "C" fn(*mut c_void) -> bool = std::mem::transmute(entry);
            ensure!(entry(library), "the plugin refused to start");
        }
        let get = libc::dlsym(library, c"GetPluginFactory".as_ptr());
        ensure!(!get.is_null(), "no VST3 factory in {}", path.display());
        let get: Factory = std::mem::transmute(get);
        Ok((Module, get()))
    }
}

/// # Safety
/// Runs the plugin's own code.
#[cfg(windows)]
pub unsafe fn load(path: &Path) -> Result<(Module, *mut IPluginFactory)> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::LibraryLoader::*;
    let file = program(path).with_context(|| format!("{} isn't made for this kind of computer", path.display()))?;
    let file = std::path::absolute(file)?;
    let name: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        // Libraries beside the plugin come first.
        let library = LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH);
        ensure!(!library.is_null(), "Windows would not load it: {}", std::io::Error::last_os_error());
        if let Some(start) = GetProcAddress(library, c"InitDll".as_ptr().cast()) {
            let start: unsafe extern "system" fn() -> bool = std::mem::transmute(start);
            ensure!(start(), "the plugin refused to start");
        }
        let get = GetProcAddress(library, c"GetPluginFactory".as_ptr().cast());
        let get = get.with_context(|| format!("no VST3 factory in {}", path.display()))?;
        let get: Factory = std::mem::transmute(get);
        Ok((Module, get()))
    }
}

/// The part of a bundle that runs on this kind of computer.
#[cfg(target_os = "linux")]
pub fn program(bundle: &Path) -> Option<std::path::PathBuf> {
    let named = inside(bundle, &format!("{}-linux", std::env::consts::ARCH), "so");
    // Some are in a folder with a wrong name, such as Debian's LSP on ARM. The file itself tells.
    named.or_else(|| {
        let folders = std::fs::read_dir(bundle.join("Contents")).ok()?.flatten().map(|e| e.file_name());
        let mut files = folders.filter_map(|f| f.to_str().filter(|f| f.ends_with("-linux")).and_then(|f| inside(bundle, f, "so")));
        let own = processor(Path::new("/proc/self/exe"))?;
        files.find(|f| processor(f) == Some(own))
    })
}

/// Word length and processor from the head of a Linux program.
#[cfg(target_os = "linux")]
fn processor(file: &Path) -> Option<[u8; 3]> {
    let mut head = [0; 20];
    std::io::Read::read_exact(&mut std::fs::File::open(file).ok()?, &mut head).ok()?;
    head.starts_with(b"\x7fELF").then_some([head[4], head[18], head[19]])
}

/// The part of a bundle that runs on this kind of computer. Older plugins are a single file.
#[cfg(windows)]
pub fn program(bundle: &Path) -> Option<std::path::PathBuf> {
    if bundle.is_file() {
        return Some(bundle.into());
    }
    let kind = if cfg!(target_arch = "aarch64") { "arm64-win" } else { "x86_64-win" };
    inside(bundle, kind, "vst3")
}

#[cfg(not(target_os = "macos"))]
fn inside(bundle: &Path, kind: &str, extension: &str) -> Option<std::path::PathBuf> {
    let folder = bundle.join("Contents").join(kind);
    let named = folder.join(bundle.file_stem()?).with_added_extension(extension);
    if named.is_file() {
        return Some(named);
    }
    let mut files = std::fs::read_dir(folder).ok()?.flatten().map(|e| e.path());
    files.find(|f| f.extension().is_some_and(|e| e == extension))
}
