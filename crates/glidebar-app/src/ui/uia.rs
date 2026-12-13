//! Native Windows UI Automation (UIA) provider tree for the Direct2D UI.
//!
//! Exposes every control with its exact `AutomationId`, `Name`, `ControlType`,
//! `BoundingRectangle`, `IsOffscreen`, `IsEnabled`, and interaction patterns
//! (`Invoke`, `Toggle`, `RangeValue`, `SelectionItem`) so screen readers,
//! keyboard navigation tools, and `tests/Test-Panel.ps1` work seamlessly.

use crate::ui::layout::{ControlId, ControlKind, Layout, Page, RectF};
use glidebar_core::distribution::CURRENT_VERSION;
use glidebar_core::preferences::Preferences;
use glidebar_core::updater::TitlebarUpgradeState;
use std::ffi::c_void;
use std::sync::{Arc, RwLock};
use windows::core::{implement, BOOL, BSTR, Error, IUnknown, IUnknownImpl, Result};
use windows::Win32::Foundation::{E_INVALIDARG, HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
use windows::Win32::System::Variant::{VARIANT, VT_I4};
use windows::Win32::UI::Accessibility::{
    IInvokeProvider, IInvokeProvider_Impl, IRangeValueProvider, IRangeValueProvider_Impl,
    IRawElementProviderFragment, IRawElementProviderFragmentRoot,
    IRawElementProviderFragmentRoot_Impl, IRawElementProviderFragment_Impl,
    IRawElementProviderSimple, IRawElementProviderSimple_Impl, ISelectionItemProvider,
    ISelectionItemProvider_Impl, IToggleProvider, IToggleProvider_Impl, NavigateDirection,
    NavigateDirection_FirstChild, NavigateDirection_LastChild, NavigateDirection_NextSibling,
    NavigateDirection_Parent, NavigateDirection_PreviousSibling, ProviderOptions,
    ProviderOptions_ServerSideProvider, ProviderOptions_UseComThreading, ToggleState,
    ToggleState_Off, ToggleState_On, UiaAppendRuntimeId, UiaHostProviderFromHwnd,
    UiaReturnRawElementProvider, UiaRect, UIA_AutomationIdPropertyId, UIA_ButtonControlTypeId,
    UIA_CheckBoxControlTypeId, UIA_ControlTypePropertyId, UIA_InvokePatternId,
    UIA_IsContentElementPropertyId, UIA_IsControlElementPropertyId, UIA_IsEnabledPropertyId,
    UIA_IsKeyboardFocusablePropertyId, UIA_IsOffscreenPropertyId, UIA_LiveSettingPropertyId,
    UIA_NamePropertyId, UIA_RadioButtonControlTypeId, UIA_RangeValuePatternId,
    UIA_SelectionItemPatternId, UIA_SliderControlTypeId, UIA_TextControlTypeId,
    UIA_TogglePatternId, UIA_WindowControlTypeId,
};
use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_APP};

pub const WM_UIA_ACTION: u32 = WM_APP + 20;

/// Synchronous action dispatched from UIA providers to the Win32 UI thread.
pub enum UiaAction {
    Invoke(ControlId),
    Toggle(ControlId),
    SetSlider(ControlId, i32),
    SelectTab(ControlId),
    Focus(ControlId),
}

/// Thread-safe snapshot of UI layout and values consulted by UIA queries.
#[derive(Clone)]
pub struct UiaSnapshot {
    pub hwnd_raw: isize,
    pub dpi: f32,
    pub layout: Layout,
    pub prefs: Preferences,
    pub enabled_checked: bool,
    pub enabled_interactive: bool,
    pub motion_locked: bool,
    pub check_enabled: bool,
    pub runtime_check_enabled: bool,
    pub runtime_install_enabled: bool,
    pub window_disabled: bool,
    pub status_title: String,
    pub status_hint: String,
    pub save_state: String,
    pub update_state: String,
    pub runtime_version: String,
    pub runtime_state: String,
    pub titlebar_upgrade_state: TitlebarUpgradeState,
    pub update_dialog_body: String,
}

impl UiaSnapshot {
    pub fn hwnd(&self) -> HWND {
        HWND(self.hwnd_raw as *mut c_void)
    }

    pub fn control_name(&self, id: ControlId) -> String {
        match id {
            ControlId::MotionTab => "任务栏".to_string(),
            ControlId::UpdatesTab => "设置".to_string(),
            ControlId::TitlebarUpgrade => self.titlebar_upgrade_state.label(),
            ControlId::UpdateDialogBody => self.update_dialog_body.clone(),
            ControlId::UpdateDialogConfirm => "升级".to_string(),
            ControlId::UpdateDialogCancel => "取消".to_string(),
            ControlId::UpdateDialogClose => "关闭".to_string(),
            ControlId::Version => format!("v{CURRENT_VERSION}"),
            ControlId::Exit => "退出 GlideBar".to_string(),
            ControlId::Status => self.status_title.clone(),
            ControlId::Hint => self.status_hint.clone(),
            ControlId::Enabled => "启用 GlideBar".to_string(),
            ControlId::Reset => "恢复默认".to_string(),
            ControlId::Edge => "底部触发距离".to_string(),
            ControlId::EdgeReading => format!("{} 像素", self.prefs.edge),
            ControlId::Show => "展开时间".to_string(),
            ControlId::ShowReading => format!("{} 毫秒", self.prefs.show),
            ControlId::Hide => "收起时间".to_string(),
            ControlId::HideReading => format!("{} 毫秒", self.prefs.hide),
            ControlId::Leave => "离开后等待".to_string(),
            ControlId::LeaveReading => format!("{} 毫秒", self.prefs.leave),
            ControlId::Fullscreen => "允许在全屏窗口上方显示".to_string(),
            ControlId::SaveState => self.save_state.clone(),
            ControlId::CurrentVersion => format!("GlideBar  {CURRENT_VERSION}"),
            ControlId::UpdateState => self.update_state.clone(),
            ControlId::Check => "检查更新".to_string(),
            ControlId::Install => "更新并重启".to_string(),
            ControlId::Automatic => "自动更新".to_string(),
            ControlId::Releases => "查看发布记录".to_string(),
            ControlId::RuntimeVersion => self.runtime_version.clone(),
            ControlId::RuntimeState => self.runtime_state.clone(),
            ControlId::RuntimeCheck => "检查运行时".to_string(),
            ControlId::RuntimeInstall => "更新运行时".to_string(),
            ControlId::PresetFast => "疾速".to_string(),
            ControlId::PresetBalanced => "均衡".to_string(),
            ControlId::PresetSmooth => "丝滑".to_string(),
            ControlId::ThemeSystem => "跟随系统".to_string(),
            ControlId::ThemeLight => "亮色".to_string(),
            ControlId::ThemeDark => "暗色".to_string(),
        }
    }

    pub fn is_control_enabled(&self, id: ControlId) -> bool {
        if self.window_disabled {
            return false;
        }
        match id {
            ControlId::TitlebarUpgrade => self.titlebar_upgrade_state.is_enabled(),
            ControlId::Enabled => self.enabled_interactive,
            ControlId::Reset
            | ControlId::PresetFast
            | ControlId::PresetBalanced
            | ControlId::PresetSmooth
            | ControlId::Edge
            | ControlId::Show
            | ControlId::Hide
            | ControlId::Leave
            | ControlId::Fullscreen => !self.motion_locked,
            ControlId::Check => self.check_enabled,
            ControlId::RuntimeCheck => self.runtime_check_enabled,
            ControlId::RuntimeInstall => self.runtime_install_enabled,
            _ => true,
        }
    }

    pub fn is_switch_checked(&self, id: ControlId) -> bool {
        match id {
            ControlId::Enabled => self.enabled_checked,
            ControlId::Fullscreen => self.prefs.fullscreen,
            ControlId::Automatic => self.prefs.automatic,
            _ => false,
        }
    }

    pub fn is_tab_selected(&self, id: ControlId) -> bool {
        match id {
            ControlId::MotionTab => self.layout.page == Page::Motion,
            ControlId::UpdatesTab => self.layout.page == Page::Updates,
            _ => false,
        }
    }

    pub fn screen_rect(&self, dip: RectF) -> UiaRect {
        let scale = self.dpi / 96.0;
        let mut tl = POINT {
            x: (dip.left * scale).round() as i32,
            y: (dip.top * scale).round() as i32,
        };
        let mut br = POINT {
            x: (dip.right * scale).round() as i32,
            y: (dip.bottom * scale).round() as i32,
        };
        unsafe {
            let _ = ClientToScreen(self.hwnd(), &mut tl);
            let _ = ClientToScreen(self.hwnd(), &mut br);
        }
        UiaRect {
            left: tl.x as f64,
            top: tl.y as f64,
            width: (br.x - tl.x).max(0) as f64,
            height: (br.y - tl.y).max(0) as f64,
        }
    }
}

fn dispatch_uia_action(snapshot: &Arc<RwLock<UiaSnapshot>>, action: UiaAction) {
    let hwnd = {
        let Ok(s) = snapshot.read() else {
            return;
        };
        s.hwnd()
    };
    if hwnd.is_invalid() {
        return;
    }
    let boxed = Box::into_raw(Box::new(action));
    unsafe {
        let _ = SendMessageW(hwnd, WM_UIA_ACTION, Some(WPARAM(0)), Some(LPARAM(boxed as isize)));
    }
}

/// Handles `WM_GETOBJECT` for `UiaRootObjectId`, returning the UIA root provider.
pub fn handle_get_object(
    hwnd: HWND,
    wparam: WPARAM,
    lparam: LPARAM,
    snapshot: Arc<RwLock<UiaSnapshot>>,
) -> windows::Win32::Foundation::LRESULT {
    let root: IRawElementProviderSimple = WindowUiaProvider { snapshot }.into();
    unsafe { UiaReturnRawElementProvider(hwnd, wparam, lparam, &root) }
}

fn make_runtime_id(id: i32) -> Result<*mut SAFEARRAY> {
    unsafe {
        let sa = SafeArrayCreateVector(VT_I4, 0, 2);
        if sa.is_null() {
            return Err(Error::from_win32());
        }
        let values = [UiaAppendRuntimeId as i32, id];
        for (i, v) in values.iter().enumerate() {
            let idx = i as i32;
            SafeArrayPutElement(sa, &idx, v as *const i32 as *const c_void)?;
        }
        Ok(sa)
    }
}

// ============================================================================
// Root Window Provider
// ============================================================================

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IRawElementProviderFragmentRoot
)]
struct WindowUiaProvider {
    snapshot: Arc<RwLock<UiaSnapshot>>,
}

impl WindowUiaProvider {
    fn child_provider(&self, id: ControlId) -> IRawElementProviderFragment {
        ControlUiaProvider {
            id,
            snapshot: Arc::clone(&self.snapshot),
        }
        .into()
    }
}

impl IRawElementProviderSimple_Impl for WindowUiaProvider_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading)
    }

    fn GetPatternProvider(&self, _patternid: windows::Win32::UI::Accessibility::UIA_PATTERN_ID) -> Result<IUnknown> {
        Err(Error::empty())
    }

    fn GetPropertyValue(
        &self,
        propertyid: windows::Win32::UI::Accessibility::UIA_PROPERTY_ID,
    ) -> Result<VARIANT> {
        if propertyid == UIA_ControlTypePropertyId {
            return Ok(VARIANT::from(UIA_WindowControlTypeId.0 as i32));
        }
        if propertyid == UIA_NamePropertyId {
            return Ok(VARIANT::from(BSTR::from("GlideBar")));
        }
        if propertyid == UIA_IsControlElementPropertyId || propertyid == UIA_IsContentElementPropertyId
        {
            return Ok(VARIANT::from(true));
        }
        Ok(VARIANT::default())
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        let hwnd = self.snapshot.read().map(|s| s.hwnd()).unwrap_or_default();
        unsafe { UiaHostProviderFromHwnd(hwnd) }
    }
}

impl IRawElementProviderFragment_Impl for WindowUiaProvider_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let Ok(s) = self.snapshot.read() else {
            return Err(Error::empty());
        };
        let list = s.layout.visible_controls();
        match direction {
            d if d == NavigateDirection_FirstChild => {
                if let Some(&first) = list.first() {
                    Ok(self.child_provider(first))
                } else {
                    Err(Error::empty())
                }
            }
            d if d == NavigateDirection_LastChild => {
                if let Some(&last) = list.last() {
                    Ok(self.child_provider(last))
                } else {
                    Err(Error::empty())
                }
            }
            _ => Err(Error::empty()),
        }
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        let Ok(s) = self.snapshot.read() else {
            return Ok(UiaRect::default());
        };
        Ok(s.screen_rect(RectF::xywh(0.0, 0.0, s.layout.width, s.layout.height)))
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        Ok(())
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(self.to_interface())
    }
}

impl IRawElementProviderFragmentRoot_Impl for WindowUiaProvider_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
        let Ok(s) = self.snapshot.read() else {
            return Err(Error::empty());
        };
        let mut pt = POINT {
            x: x.round() as i32,
            y: y.round() as i32,
        };
        unsafe {
            let _ = windows::Win32::Graphics::Gdi::ScreenToClient(s.hwnd(), &mut pt);
        }
        let scale = (s.dpi / 96.0).max(0.5);
        let dx = pt.x as f32 / scale;
        let dy = pt.y as f32 / scale;
        if let Some(id) = s.layout.hit_test_any(dx, dy) {
            return Ok(self.child_provider(id));
        }
        Ok(self.to_interface())
    }

    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        Ok(self.to_interface())
    }
}

// ============================================================================
// Child Control Provider
// ============================================================================

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IInvokeProvider,
    IToggleProvider,
    IRangeValueProvider,
    ISelectionItemProvider
)]
struct ControlUiaProvider {
    id: ControlId,
    snapshot: Arc<RwLock<UiaSnapshot>>,
}

impl ControlUiaProvider {
    fn root_fragment(&self) -> IRawElementProviderFragment {
        WindowUiaProvider {
            snapshot: Arc::clone(&self.snapshot),
        }
        .into()
    }

    fn root_provider(&self) -> IRawElementProviderFragmentRoot {
        WindowUiaProvider {
            snapshot: Arc::clone(&self.snapshot),
        }
        .into()
    }

    fn sibling(&self, id: ControlId) -> IRawElementProviderFragment {
        ControlUiaProvider {
            id,
            snapshot: Arc::clone(&self.snapshot),
        }
        .into()
    }
}

impl IRawElementProviderSimple_Impl for ControlUiaProvider_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading)
    }

    fn GetPatternProvider(
        &self,
        patternid: windows::Win32::UI::Accessibility::UIA_PATTERN_ID,
    ) -> Result<IUnknown> {
        let kind = self.id.kind();
        if patternid == UIA_InvokePatternId && kind == ControlKind::Button {
            return Ok(self.to_interface::<IInvokeProvider>().into());
        }
        if patternid == UIA_TogglePatternId && kind == ControlKind::Switch {
            return Ok(self.to_interface::<IToggleProvider>().into());
        }
        if patternid == UIA_RangeValuePatternId && kind == ControlKind::Slider {
            return Ok(self.to_interface::<IRangeValueProvider>().into());
        }
        if patternid == UIA_SelectionItemPatternId && kind == ControlKind::RadioTab {
            return Ok(self.to_interface::<ISelectionItemProvider>().into());
        }
        Err(Error::empty())
    }

    fn GetPropertyValue(
        &self,
        propertyid: windows::Win32::UI::Accessibility::UIA_PROPERTY_ID,
    ) -> Result<VARIANT> {
        let Ok(s) = self.snapshot.read() else {
            return Ok(VARIANT::default());
        };
        if propertyid == UIA_AutomationIdPropertyId {
            return Ok(VARIANT::from(BSTR::from(self.id.automation_id())));
        }
        if propertyid == UIA_NamePropertyId {
            return Ok(VARIANT::from(BSTR::from(s.control_name(self.id))));
        }
        if propertyid == UIA_ControlTypePropertyId {
            let ct = match self.id.kind() {
                ControlKind::RadioTab => UIA_RadioButtonControlTypeId.0,
                ControlKind::Button => UIA_ButtonControlTypeId.0,
                ControlKind::Switch => UIA_CheckBoxControlTypeId.0,
                ControlKind::Slider => UIA_SliderControlTypeId.0,
                ControlKind::Text => UIA_TextControlTypeId.0,
            };
            return Ok(VARIANT::from(ct as i32));
        }
        if propertyid == UIA_IsControlElementPropertyId || propertyid == UIA_IsContentElementPropertyId
        {
            return Ok(VARIANT::from(true));
        }
        if propertyid == UIA_IsEnabledPropertyId {
            return Ok(VARIANT::from(s.is_control_enabled(self.id)));
        }
        if propertyid == UIA_IsOffscreenPropertyId {
            return Ok(VARIANT::from(!s.layout.is_onscreen(self.id)));
        }
        if propertyid == UIA_IsKeyboardFocusablePropertyId {
            return Ok(VARIANT::from(
                self.id.is_interactive() && s.is_control_enabled(self.id),
            ));
        }
        if propertyid == UIA_LiveSettingPropertyId && self.id == ControlId::UpdateState {
            return Ok(VARIANT::from(1i32)); // Polite
        }
        if propertyid == windows::Win32::UI::Accessibility::UIA_HelpTextPropertyId {
            if let Some(spec) = self.id.slider_spec() {
                return Ok(VARIANT::from(BSTR::from(spec.tooltip)));
            }
        }
        Ok(VARIANT::default())
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        Err(Error::empty())
    }
}

impl IRawElementProviderFragment_Impl for ControlUiaProvider_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let Ok(s) = self.snapshot.read() else {
            return Err(Error::empty());
        };
        if direction == NavigateDirection_Parent {
            return Ok(self.root_fragment());
        }
        let list = s.layout.visible_controls();
        let Some(pos) = list.iter().position(|&c| c == self.id) else {
            return Err(Error::empty());
        };
        if direction == NavigateDirection_NextSibling {
            if let Some(&next) = list.get(pos + 1) {
                return Ok(self.sibling(next));
            }
        } else if direction == NavigateDirection_PreviousSibling && pos > 0 {
            if let Some(&prev) = list.get(pos - 1) {
                return Ok(self.sibling(prev));
            }
        }
        Err(Error::empty())
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        make_runtime_id(self.id as i32)
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        let Ok(s) = self.snapshot.read() else {
            return Ok(UiaRect::default());
        };
        let Some(r) = s.layout.rect_of(self.id) else {
            return Ok(UiaRect::default());
        };
        Ok(s.screen_rect(r))
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        if self.id.is_interactive() {
            dispatch_uia_action(&self.snapshot, UiaAction::Focus(self.id));
        }
        Ok(())
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(self.root_provider())
    }
}

impl IInvokeProvider_Impl for ControlUiaProvider_Impl {
    fn Invoke(&self) -> Result<()> {
        dispatch_uia_action(&self.snapshot, UiaAction::Invoke(self.id));
        Ok(())
    }
}

impl IToggleProvider_Impl for ControlUiaProvider_Impl {
    fn Toggle(&self) -> Result<()> {
        dispatch_uia_action(&self.snapshot, UiaAction::Toggle(self.id));
        Ok(())
    }

    fn ToggleState(&self) -> Result<ToggleState> {
        let Ok(s) = self.snapshot.read() else {
            return Ok(ToggleState_Off);
        };
        Ok(if s.is_switch_checked(self.id) {
            ToggleState_On
        } else {
            ToggleState_Off
        })
    }
}

impl IRangeValueProvider_Impl for ControlUiaProvider_Impl {
    fn SetValue(&self, val: f64) -> Result<()> {
        let Some(spec) = self.id.slider_spec() else {
            return Err(Error::from(E_INVALIDARG));
        };
        if !val.is_finite() {
            return Err(Error::from(E_INVALIDARG));
        }
        let rounded = val.round() as i32;
        if rounded < spec.min || rounded > spec.max {
            return Err(Error::from(E_INVALIDARG));
        }
        dispatch_uia_action(&self.snapshot, UiaAction::SetSlider(self.id, rounded));
        Ok(())
    }

    fn Value(&self) -> Result<f64> {
        let Ok(s) = self.snapshot.read() else {
            return Ok(0.0);
        };
        Ok(self.id.slider_value(&s.prefs).unwrap_or(0) as f64)
    }

    fn IsReadOnly(&self) -> Result<BOOL> {
        let Ok(s) = self.snapshot.read() else {
            return Ok(BOOL(1));
        };
        Ok(BOOL(if s.is_control_enabled(self.id) { 0 } else { 1 }))
    }

    fn Maximum(&self) -> Result<f64> {
        Ok(self.id.slider_spec().map(|sp| sp.max as f64).unwrap_or(0.0))
    }

    fn Minimum(&self) -> Result<f64> {
        Ok(self.id.slider_spec().map(|sp| sp.min as f64).unwrap_or(0.0))
    }

    fn LargeChange(&self) -> Result<f64> {
        Ok(self
            .id
            .slider_spec()
            .map(|sp| sp.large_step as f64)
            .unwrap_or(1.0))
    }

    fn SmallChange(&self) -> Result<f64> {
        Ok(self
            .id
            .slider_spec()
            .map(|sp| sp.small_step as f64)
            .unwrap_or(1.0))
    }
}

impl ISelectionItemProvider_Impl for ControlUiaProvider_Impl {
    fn Select(&self) -> Result<()> {
        dispatch_uia_action(&self.snapshot, UiaAction::SelectTab(self.id));
        Ok(())
    }

    fn AddToSelection(&self) -> Result<()> {
        self.Select()
    }

    fn RemoveFromSelection(&self) -> Result<()> {
        Ok(())
    }

    fn IsSelected(&self) -> Result<BOOL> {
        let Ok(s) = self.snapshot.read() else {
            return Ok(BOOL(0));
        };
        Ok(BOOL(if s.is_tab_selected(self.id) { 1 } else { 0 }))
    }

    fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
        Ok(WindowUiaProvider {
            snapshot: Arc::clone(&self.snapshot),
        }
        .into())
    }
}
