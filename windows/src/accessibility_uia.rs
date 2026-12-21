//! UI Automation provider exposing ControlType, Name, and writable IValueProvider (A10).

use windows::core::{implement, IUnknown, Interface, BSTR, PCWSTR, VARIANT};
use windows_core::ComObjectInterface;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Accessibility::{
    IRawElementProviderSimple, IRawElementProviderSimple_Impl, IValueProvider,
    IValueProvider_Impl, ProviderOptions, ProviderOptions_ServerSideProvider,
    UiaHostProviderFromHwnd, UiaReturnRawElementProvider, UIA_ControlTypePropertyId,
    UIA_EditControlTypeId, UIA_IsEnabledPropertyId, UIA_NamePropertyId, UIA_PATTERN_ID,
    UIA_PROPERTY_ID, UIA_ValuePatternId, UiaRootObjectId,
};

use crate::window::{uia_get_text, uia_set_text};

#[implement(IRawElementProviderSimple, IValueProvider)]
pub struct EditorUiaProvider {
    hwnd: HWND,
}

impl EditorUiaProvider {
    pub fn new(hwnd: HWND) -> Self {
        Self { hwnd }
    }
}

impl IRawElementProviderSimple_Impl for EditorUiaProvider_Impl {
    fn ProviderOptions(&self) -> windows::core::Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, pattern_id: UIA_PATTERN_ID) -> windows::core::Result<IUnknown> {
        if pattern_id == UIA_ValuePatternId {
            let val = ComObjectInterface::<IValueProvider>::as_interface_ref(self).to_owned();
            return val.cast();
        }
        Err(windows::core::Error::empty())
    }

    fn GetPropertyValue(&self, property_id: UIA_PROPERTY_ID) -> windows::core::Result<VARIANT> {
        if property_id == UIA_ControlTypePropertyId {
            Ok(VARIANT::from(UIA_EditControlTypeId.0))
        } else if property_id == UIA_NamePropertyId {
            Ok(VARIANT::from(BSTR::from("轻写编辑区")))
        } else if property_id == UIA_IsEnabledPropertyId {
            Ok(VARIANT::from(true))
        } else {
            Ok(VARIANT::default())
        }
    }

    fn HostRawElementProvider(&self) -> windows::core::Result<IRawElementProviderSimple> {
        unsafe { UiaHostProviderFromHwnd(self.hwnd) }
    }
}

impl IValueProvider_Impl for EditorUiaProvider_Impl {
    fn SetValue(&self, val: &PCWSTR) -> windows::core::Result<()> {
        let s = if val.is_null() {
            String::new()
        } else {
            unsafe { val.to_string().unwrap_or_default() }
        };
        uia_set_text(&s);
        Ok(())
    }

    fn Value(&self) -> windows::core::Result<BSTR> {
        Ok(BSTR::from(uia_get_text()))
    }

    fn IsReadOnly(&self) -> windows::core::Result<BOOL> {
        Ok(BOOL(0))
    }
}

pub fn handle_wm_getobject(hwnd: HWND, wparam: WPARAM, lparam: isize) -> Option<LRESULT> {
    if lparam == UiaRootObjectId as isize {
        let provider: IRawElementProviderSimple = EditorUiaProvider::new(hwnd).into();
        let res = unsafe { UiaReturnRawElementProvider(hwnd, wparam, LPARAM(lparam), &provider) };
        Some(res)
    } else {
        None
    }
}
