use crate::win::Task;
use std::path::Path;
use windows::core::{Interface, HSTRING};
use windows::Win32::Storage::EnhancedStorage::PKEY_Title;
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PROPVARIANT};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
use windows::Win32::System::Variant::VT_LPWSTR;
use windows::Win32::UI::Shell::Common::{IObjectArray, IObjectCollection};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{
    DestinationList, EnumerableObjectCollection, ICustomDestinationList, IShellLinkW, SHStrDupW, ShellLink,
};

pub const TASKS: [(Task, &str); 5] = [
    (Task::OpenDrive, "Open drive"),
    (Task::BackUp, "Back up now"),
    (Task::LockVaults, "Lock all vaults"),
    (Task::Uploads, "Uploads"),
    (Task::Health, "Health"),
];

fn with_com<T>(f: impl FnOnce() -> windows::core::Result<T>) -> windows::core::Result<T> {
    let init = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let result = f();
    if init {
        unsafe { CoUninitialize() };
    }
    result
}

unsafe fn task_link(exe: &Path, task: Task, title: &str) -> windows::core::Result<IShellLinkW> {
    let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
    link.SetPath(&HSTRING::from(exe.as_os_str()))?;
    link.SetArguments(&HSTRING::from(format!("--{}", task.flag())))?;
    link.SetIconLocation(&HSTRING::from(exe.as_os_str()), 0)?;
    link.SetDescription(&HSTRING::from(title))?;
    let store: IPropertyStore = link.cast()?;
    let mut value = PROPVARIANT::default();
    (*value.Anonymous.Anonymous).vt = VT_LPWSTR;
    (*value.Anonymous.Anonymous).Anonymous.pwszVal = SHStrDupW(&HSTRING::from(title))?;
    let set = store.SetValue(&PKEY_Title, &value).and_then(|_| store.Commit());
    let _ = PropVariantClear(&mut value);
    set?;
    Ok(link)
}

pub fn set(exe: &Path) -> Result<(), String> {
    with_com(|| unsafe {
        let list: ICustomDestinationList = CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER)?;
        let mut slots = 0u32;
        let _removed: IObjectArray = list.BeginList(&mut slots)?;
        let tasks: IObjectCollection = CoCreateInstance(&EnumerableObjectCollection, None, CLSCTX_INPROC_SERVER)?;
        for (task, title) in TASKS {
            tasks.AddObject(&task_link(exe, task, title)?)?;
        }
        list.AddUserTasks(&tasks.cast::<IObjectArray>()?)?;
        list.CommitList()
    })
    .map_err(|e| e.message())
}

pub fn clear() -> Result<(), String> {
    with_com(|| unsafe {
        let list: ICustomDestinationList = CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER)?;
        list.DeleteList(None)
    })
    .map_err(|e| e.message())
}
