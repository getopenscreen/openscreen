//! Native Windows UI Automation (UIA) COM provider (`#[cfg(windows)]`)
//! exposing the `openscreen-win` editor controls (`IRawElementProviderSimple`).

#[cfg(windows)]
use windows::core::{implement, Result as WinResult, BSTR, VARIANT};
#[cfg(windows)]
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
#[cfg(windows)]
use windows::Win32::UI::Accessibility::{
    IRawElementProviderSimple, IRawElementProviderSimple_Impl, ProviderOptions,
    ProviderOptions_ServerSideProvider, UiaHostProviderFromHwnd, UiaReturnRawElementProvider,
    UIA_AutomationIdPropertyId, UIA_ControlTypePropertyId, UIA_NamePropertyId, UIA_PATTERN_ID,
    UIA_PROPERTY_ID, UIA_WindowControlTypeId,
};

#[cfg(windows)]
#[implement(IRawElementProviderSimple)]
pub struct EditorRootUiaProvider {
    hwnd: HWND,
    title: String,
    automation_id: String,
}

#[cfg(windows)]
impl EditorRootUiaProvider {
    pub fn new(hwnd: HWND, title: impl Into<String>, automation_id: impl Into<String>) -> Self {
        Self {
            hwnd,
            title: title.into(),
            automation_id: automation_id.into(),
        }
    }
}

#[cfg(windows)]
impl IRawElementProviderSimple_Impl for EditorRootUiaProvider_Impl {
    fn ProviderOptions(&self) -> WinResult<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, _pattern_id: UIA_PATTERN_ID) -> WinResult<windows::core::IUnknown> {
        Err(windows::core::Error::empty())
    }

    fn GetPropertyValue(&self, property_id: UIA_PROPERTY_ID) -> WinResult<VARIANT> {
        if property_id == UIA_NamePropertyId {
            return Ok(VARIANT::from(BSTR::from(self.title.as_str())));
        }
        if property_id == UIA_AutomationIdPropertyId {
            return Ok(VARIANT::from(BSTR::from(self.automation_id.as_str())));
        }
        if property_id == UIA_ControlTypePropertyId {
            return Ok(VARIANT::from(UIA_WindowControlTypeId.0));
        }
        Ok(VARIANT::default())
    }

    fn HostRawElementProvider(&self) -> WinResult<IRawElementProviderSimple> {
        unsafe { UiaHostProviderFromHwnd(self.hwnd) }
    }
}

#[cfg(windows)]
pub fn handle_wm_getobject(
    hwnd: HWND,
    wparam: WPARAM,
    lparam: LPARAM,
    title: &str,
) -> Option<LRESULT> {
    // UIA RootObjectId is -25 (0xFFFFFFE7 as i32/isize).
    const UIA_ROOT_OBJECT_ID: isize = -25;
    if lparam.0 != UIA_ROOT_OBJECT_ID {
        return None;
    }
    let provider: IRawElementProviderSimple =
        EditorRootUiaProvider::new(hwnd, title, "openscreen.editor.root").into();
    let lres = unsafe { UiaReturnRawElementProvider(hwnd, wparam, lparam, &provider) };
    Some(lres)
}
