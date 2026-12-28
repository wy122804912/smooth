//! The read side of Shell Jump Lists. These interface versions are private to Windows 10/11.
//! Only request their exact IIDs. On incompatible systems the caller uses the public API.
use crate::util::{take, text};
use std::ffi::c_void;
use windows::core::*;
use windows::Win32::Foundation::E_INVALIDARG;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::{Common::IObjectArray, DestinationList, SHLoadIndirectString, KDC_FREQUENT, KDC_RECENT, KNOWNDESTCATEGORY};

const LIMIT: u32 = 32;
const AUTOMATIC: GUID = GUID::from_u128(0xf0ae1542_f497_484b_a175_a20db09144ba);

pub(crate) enum Category {
    Pinned,
    Recent,
    Frequent,
    Custom(String),
    Tasks,
}

pub(crate) struct Group {
    pub kind: Category,
    pub items: Vec<IUnknown>,
}

// Only the prefix is needed. The second field is an allocated string for custom groups
// and a KNOWNDESTCATEGORY for built-in groups. Leave the rest to the Shell.
#[repr(C)]
#[derive(Default)]
struct RawCategory {
    kind: i32,
    detail: PWSTR,
    reserved: [u64; 30],
}

#[interface("507101cd-f6ad-46c8-8e20-eeb9e6bac47f")]
unsafe trait IDestinationList: IUnknown {
    fn reserved1(&self) -> HRESULT;
    fn set_id(&self, id: PCWSTR) -> HRESULT;
    fn reserved3(&self) -> HRESULT;
    fn category_count(&self, count: *mut u32) -> HRESULT;
    fn category(&self, index: u32, flags: u32, out: *mut RawCategory) -> HRESULT;
    fn reserved6(&self) -> HRESULT;
    fn destinations(&self, index: u32, iid: *const GUID, out: *mut *mut c_void) -> HRESULT;
}

#[interface("e9c5ef8d-fd41-4f72-ba87-eb03bad5817c")]
unsafe trait IAutomaticDestinationList: IUnknown {
    fn initialize(&self, id: PCWSTR, shortcut: PCWSTR, extra: PCWSTR) -> HRESULT;
    fn reserved2(&self) -> HRESULT;
    fn list(&self, kind: i32, limit: u32, flags: u32, iid: *const GUID, out: *mut *mut c_void) -> HRESULT;
}

fn category(list: &IDestinationList, index: u32) -> Option<Category> {
    let mut raw = RawCategory::default();
    unsafe { list.category(index, 1, &mut raw).ok().ok()? };
    match raw.kind {
        0 => {
            let name = take(raw.detail);
            let mut buf = [0; 512];
            let name = if name.starts_with('@') && unsafe { SHLoadIndirectString(&HSTRING::from(&name), &mut buf, None) }.is_ok() { text(&buf) } else { name };
            Some(Category::Custom(name))
        }
        1 => match KNOWNDESTCATEGORY(raw.detail.0 as usize as i32) {
            KDC_RECENT => Some(Category::Recent),
            KDC_FREQUENT => Some(Category::Frequent),
            _ => None,
        },
        2 => Some(Category::Tasks),
        _ => None,
    }
}

fn group(kind: Category, index: u32, list: &IDestinationList, automatic: Option<&IAutomaticDestinationList>) -> Option<Group> {
    // Automatic list IDs differ from the KNOWNDESTCATEGORY values.
    let source = match kind {
        Category::Pinned => Some(0),
        Category::Recent => Some(1),
        Category::Frequent => Some(2),
        Category::Custom(_) | Category::Tasks => None,
    };
    let mut raw = std::ptr::null_mut();
    unsafe {
        match source {
            Some(n) => automatic?.list(n, LIMIT, 1, &IObjectArray::IID, &mut raw),
            None => list.destinations(index, &IObjectArray::IID, &mut raw),
        }
        .ok()
        .ok()?;
        let entries: IObjectArray = Type::from_abi(raw).ok()?;
        let count = entries.GetCount().ok()?.min(LIMIT);
        let items: Vec<_> = (0..count).filter_map(|n| entries.GetAt::<IUnknown>(n).ok()).collect();
        (!items.is_empty()).then_some(Group { kind, items })
    }
}

fn automatic(id: PCWSTR) -> Result<IAutomaticDestinationList> {
    unsafe {
        let source: IAutomaticDestinationList = CoCreateInstance(&AUTOMATIC, None, CLSCTX_INPROC_SERVER)?;
        source.initialize(id, PCWSTR::null(), PCWSTR::null()).ok()?;
        Ok(source)
    }
}

/// Use on an initialized COM thread. The returned objects stay in the calling apartment.
pub(crate) fn read(id: &str, history: bool) -> Result<Vec<Group>> {
    if id.is_empty() || id.contains('\0') {
        return Err(E_INVALIDARG.into());
    }
    let id = HSTRING::from(id);
    let mut count = 0;
    let list: IDestinationList = unsafe {
        let list: IDestinationList = CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER)?;
        list.set_id(PCWSTR(id.as_ptr())).ok()?;
        list.category_count(&mut count).ok()?;
        list
    };
    let auto = if history { automatic(PCWSTR(id.as_ptr())).ok() } else { None };
    let mut groups = vec![];
    let mut append = |kind, index| groups.extend(group(kind, index, &list, auto.as_ref()));
    if history {
        append(Category::Pinned, 0);
        if count == 0 {
            append(Category::Recent, 0);
        }
    }
    // The shell puts application tasks last even if they were registered first.
    let mut tasks = None;
    for index in 0..count.min(LIMIT) {
        match category(&list, index) {
            Some(Category::Tasks) => tasks = tasks.or(Some(index)),
            Some(kind) if history => append(kind, index),
            _ => {}
        }
    }
    if let Some(index) = tasks {
        append(Category::Tasks, index);
    }
    Ok(groups)
}
