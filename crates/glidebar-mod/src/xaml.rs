//! Minimal WinRT `Windows.UI.Xaml` COM interfaces and `Windows.UI.Composition`
//! animation driver for the Windows 11 native XAML taskbar.
//!
//! All WinRT IIDs and vtable slot offsets match the official Windows 10/11 SDK
//! `Windows.UI.Xaml` ABI contract.

use glidebar_core::motion::{Motion, Sample};
use std::ffi::c_void;
use std::ptr;
use windows::Foundation::TimeSpan;
use windows::UI::Composition::{
    CompositionEasingFunction, Compositor, ICompositionAnimationBase, Vector3KeyFrameAnimation,
    Visual,
};
use windows::Win32::System::WinRT::{RoActivateInstance, RoGetActivationFactory};
use windows_core::{GUID, HRESULT, HSTRING, IInspectable, IUnknown, Interface, Result};
use windows_numerics::{Vector2, Vector3};

// Official immutable WinRT interface IIDs from Windows.UI.Xaml.winmd:
const IID_IFRAMEWORK_ELEMENT: GUID = GUID::from_u128(0xa391d09b_4a99_4b7c_9d8d_6fa5d01f6fbf);
const IID_IUI_ELEMENT: GUID = GUID::from_u128(0x676d0be9_b65c_41c6_ba40_58cf87f201c1);
const IID_IUI_ELEMENT9: GUID = GUID::from_u128(0xb4a04776_4e88_50ca_8f2b_08940d6c5f94);
const IID_IUI_ELEMENT10: GUID = GUID::from_u128(0xd531c629_ad2c_5f6b_adcf_fb87287d18d7);
const IID_IXAML_ROOT: GUID = GUID::from_u128(0x34b50756_1696_5b6d_8e9b_c71464ccad5a);
const IID_IELEMENT_COMPOSITION_PREVIEW_STATICS: GUID =
    GUID::from_u128(0x08c92b38_ec99_4c55_bc85_a1c180b27646);

// Vtable layouts (IUnknown = 3 slots, IInspectable = 3 more -> slot 6 is first method).
// Method indices below are relative to the start of the full vtable:
//   IInspectable ends at slot 5.
//   IUIElement:  Opacity = slot 6+3 = 9, SetOpacity = slot 6+4 = 10
//   IUIElement9: Translation = slot 6+4 = 10, SetTranslation = slot 6+5 = 11,
//                StartAnimation = slot 6+22 = 28, StopAnimation = slot 6+23 = 29
//   IUIElement10: XamlRoot = slot 6+2 = 8
//   IXamlRoot: Content = slot 6+0 = 6
//   IElementCompositionPreviewStatics: GetElementVisual = slot 6+0 = 6

/// Queries a raw COM pointer for `iid`, returning an owning `IUnknown`.
unsafe fn query_raw(raw: *mut c_void, iid: &GUID) -> Option<IUnknown> {
    if raw.is_null() {
        return None;
    }
    let vtbl = *(raw as *const *const usize);
    let qi: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT =
        std::mem::transmute(*vtbl);
    let mut out: *mut c_void = ptr::null_mut();
    if qi(raw, iid, &mut out).is_ok() && !out.is_null() {
        Some(IUnknown::from_raw(out))
    } else {
        None
    }
}

/// Queries an owned `IUnknown` for `iid`.
unsafe fn query_iface(obj: &IUnknown, iid: &GUID) -> Option<IUnknown> {
    query_raw(obj.as_raw(), iid)
}

#[inline]
unsafe fn vtable_slot<F: Copy>(obj: &IUnknown, index: usize) -> F {
    let raw = obj.as_raw();
    let vtbl = *(raw as *const *const usize);
    std::mem::transmute_copy(&*vtbl.add(index))
}

/// Reference-counted wrapper over a WinRT `Windows.UI.Xaml.UIElement` exposing
/// `Opacity`, `Translation`, `StartAnimation`, and `StopAnimation`.
#[derive(Clone)]
pub struct XamlUiElement {
    identity: IUnknown,
    ui_element: IUnknown,
    ui_element9: IUnknown,
}

impl XamlUiElement {
    /// Extracts the `XamlRoot.Content` root `UIElement` from a raw `IUnknown*`
    /// pointing to the taskbar's `FrameworkElement`.
    pub unsafe fn from_framework_element_raw(source: *mut c_void) -> Option<Self> {
        // Verify source implements IFrameworkElement (mirrors C++ QueryInterface<FrameworkElement>)
        let frame = query_raw(source, &IID_IFRAMEWORK_ELEMENT)?;
        let elem10 = query_iface(&frame, &IID_IUI_ELEMENT10)?;

        // IUIElement10::XamlRoot (slot 8)
        let get_xaml_root: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT =
            vtable_slot(&elem10, 8);
        let mut root_raw: *mut c_void = ptr::null_mut();
        if get_xaml_root(elem10.as_raw(), &mut root_raw).is_err() || root_raw.is_null() {
            return None;
        }
        let xaml_root = IUnknown::from_raw(root_raw);
        let xaml_root_iface = query_iface(&xaml_root, &IID_IXAML_ROOT)?;

        // IXamlRoot::Content (slot 6)
        let get_content: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT =
            vtable_slot(&xaml_root_iface, 6);
        let mut content_raw: *mut c_void = ptr::null_mut();
        if get_content(xaml_root_iface.as_raw(), &mut content_raw).is_err() || content_raw.is_null()
        {
            return None;
        }
        let content = IUnknown::from_raw(content_raw);
        Self::from_unknown(&content)
    }

    unsafe fn from_unknown(obj: &IUnknown) -> Option<Self> {
        let identity = query_iface(obj, &IUnknown::IID)?;
        let ui_element = query_iface(obj, &IID_IUI_ELEMENT)?;
        let ui_element9 = query_iface(obj, &IID_IUI_ELEMENT9)?;
        Some(Self {
            identity,
            ui_element,
            ui_element9,
        })
    }

    /// Compares canonical COM identity (`IUnknown*`).
    pub fn same_as(&self, other: &Self) -> bool {
        self.identity.as_raw() == other.identity.as_raw()
    }

    pub fn opacity(&self) -> f64 {
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *mut f64) -> HRESULT =
                vtable_slot(&self.ui_element, 9);
            let mut val = 1.0f64;
            let _ = f(self.ui_element.as_raw(), &mut val);
            val
        }
    }

    pub fn set_opacity(&self, value: f64) {
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, f64) -> HRESULT =
                vtable_slot(&self.ui_element, 10);
            let _ = f(self.ui_element.as_raw(), value);
        }
    }

    pub fn translation(&self) -> Vector3 {
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *mut Vector3) -> HRESULT =
                vtable_slot(&self.ui_element9, 10);
            let mut val = Vector3::default();
            let _ = f(self.ui_element9.as_raw(), &mut val);
            val
        }
    }

    pub fn set_translation(&self, value: Vector3) {
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, Vector3) -> HRESULT =
                vtable_slot(&self.ui_element9, 11);
            let _ = f(self.ui_element9.as_raw(), value);
        }
    }

    pub fn start_animation(&self, animation: &Vector3KeyFrameAnimation) {
        let Ok(base): Result<ICompositionAnimationBase> = animation.cast() else {
            return;
        };
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT =
                vtable_slot(&self.ui_element9, 28);
            let _ = f(self.ui_element9.as_raw(), base.as_raw());
        }
    }

    pub fn stop_animation(&self, animation: &Vector3KeyFrameAnimation) {
        let Ok(base): Result<ICompositionAnimationBase> = animation.cast() else {
            return;
        };
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT =
                vtable_slot(&self.ui_element9, 29);
            let _ = f(self.ui_element9.as_raw(), base.as_raw());
        }
    }
}

/// Acquires the taskbar thread's `Windows.UI.Composition.Compositor` via
/// `ElementCompositionPreview::GetElementVisual(Border()).Compositor()`.
pub unsafe fn acquire_compositor() -> Option<Compositor> {
    let border_class = HSTRING::from("Windows.UI.Xaml.Controls.Border");
    let border_insp: IInspectable = RoActivateInstance(&border_class).ok()?;
    let border_ui = query_raw(border_insp.as_raw(), &IID_IUI_ELEMENT)?;

    let preview_class = HSTRING::from("Windows.UI.Xaml.Hosting.ElementCompositionPreview");
    let statics: IUnknown =
        RoGetActivationFactory(&preview_class).ok()?;
    let statics_iface = query_iface(&statics, &IID_IELEMENT_COMPOSITION_PREVIEW_STATICS)?;

    // IElementCompositionPreviewStatics::GetElementVisual (slot 6)
    let get_visual: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *mut *mut c_void,
    ) -> HRESULT = vtable_slot(&statics_iface, 6);
    let mut visual_raw: *mut c_void = ptr::null_mut();
    if get_visual(statics_iface.as_raw(), border_ui.as_raw(), &mut visual_raw).is_err()
        || visual_raw.is_null()
    {
        return None;
    }
    let visual = Visual::from_raw(visual_raw);
    visual.Compositor().ok()
}

/// Owns the bound XAML root element, its baseline transform/opacity, and active
/// Composition translation animation.
pub struct TaskbarVisual {
    root: XamlUiElement,
    compositor: Compositor,
    animation: Option<Vector3KeyFrameAnimation>,
    base: Vector3,
    opacity: f64,
}

impl TaskbarVisual {
    pub unsafe fn bind(root: XamlUiElement) -> Option<Self> {
        let base = root.translation();
        let opacity = root.opacity();
        let compositor = acquire_compositor()?;
        Some(Self {
            root,
            compositor,
            animation: None,
            base,
            opacity,
        })
    }

    pub fn matches(&self, element: &XamlUiElement) -> bool {
        self.root.same_as(element)
    }

    pub fn stop_animation(&mut self) {
        if let Some(anim) = self.animation.take() {
            self.root.stop_animation(&anim);
        }
    }

    pub fn rest(&mut self, hidden: bool) {
        self.stop_animation();
        self.root.set_translation(self.base);
        self.root
            .set_opacity(if hidden { 0.0 } else { self.opacity });
    }

    pub fn reset(&mut self) {
        self.stop_animation();
        self.root.set_translation(self.base);
        self.root.set_opacity(self.opacity);
    }

    /// Starts a Composition `Vector3KeyFrameAnimation` matching `motion` from `sample`.
    pub fn play(&mut self, motion: &Motion, sample: Sample, travel: f32) {
        self.stop_animation();
        let offset = |p: f64| Vector3 {
            X: self.base.X,
            Y: self.base.Y + travel * (p as f32),
            Z: self.base.Z,
        };

        let Ok(anim) = self.compositor.CreateVector3KeyFrameAnimation() else {
            return;
        };
        let _ = anim.SetTarget(&HSTRING::from("Translation"));
        let _ = anim.InsertKeyFrame(0.0, offset(sample.position));

        if motion.brake_ms > 0.0 && motion.travel_ms > 0.0 {
            let (c1, c2) = Motion::brake_bezier_controls();
            if let Ok(ease) = self.compositor.CreateCubicBezierEasingFunction(
                Vector2 { X: c1[0], Y: c1[1] },
                Vector2 { X: c2[0], Y: c2[1] },
            ) {
                if let Ok(ease_base) = ease.cast::<CompositionEasingFunction>() {
                    let progress = (motion.brake_ms / motion.duration()) as f32;
                    let _ = anim.InsertKeyFrameWithEasingFunction(
                        progress,
                        offset(motion.turn),
                        &ease_base,
                    );
                }
            }
        }

        let (t1, t2) = motion.travel_bezier_controls();
        if let Ok(ease) = self.compositor.CreateCubicBezierEasingFunction(
            Vector2 { X: t1[0], Y: t1[1] },
            Vector2 { X: t2[0], Y: t2[1] },
        ) {
            if let Ok(ease_base) = ease.cast::<CompositionEasingFunction>() {
                let _ =
                    anim.InsertKeyFrameWithEasingFunction(1.0, offset(motion.target), &ease_base);
            } else {
                let _ = anim.InsertKeyFrame(1.0, offset(motion.target));
            }
        } else {
            let _ = anim.InsertKeyFrame(1.0, offset(motion.target));
        }

        // TimeSpan is in 100-nanosecond ticks (1 ms = 10_000 ticks, min 1 ms).
        let micros = (motion.duration() * 1000.0).round().max(1000.0) as i64;
        let _ = anim.SetDuration(TimeSpan {
            Duration: micros * 10,
        });

        // Nudge base translation slightly so an idle XAML tree commits the animation.
        let mut initial = offset(sample.position);
        initial.Y += 0.01;
        self.root.set_translation(initial);
        self.root.set_opacity(self.opacity);
        self.root.start_animation(&anim);
        self.animation = Some(anim);
    }
}

impl Drop for TaskbarVisual {
    fn drop(&mut self) {
        self.reset();
    }
}
