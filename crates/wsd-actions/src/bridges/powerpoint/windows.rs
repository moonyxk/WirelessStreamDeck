use std::mem::ManuallyDrop;
use std::ptr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Instant;
use windows::Win32::Foundation::{CloseHandle, HANDLE, VARIANT_FALSE, VARIANT_TRUE};
use windows::Win32::Media::Audio::{CoRegisterMessageFilter, IMessageFilter, IMessageFilter_Impl};
use windows::Win32::Media::HTASK;
use windows::Win32::System::Com::{
    CLSIDFromProgID, COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize,
    CoWaitForMultipleHandles, DISPATCH_FLAGS, DISPATCH_METHOD, DISPATCH_PROPERTYGET,
    DISPATCH_PROPERTYPUT, DISPPARAMS, IDispatch, INTERFACEINFO, PENDINGMSG_CANCELCALL,
    PENDINGMSG_WAITDEFPROCESS, SERVERCALL_ISHANDLED, SERVERCALL_REJECTED, SERVERCALL_RETRYLATER,
};
use windows::Win32::System::Ole::{DISPID_PROPERTYPUT, GetActiveObject};
use windows::Win32::System::Threading::CreateEventW;
use windows::Win32::System::Variant::{
    VARENUM, VARIANT, VARIANT_0, VARIANT_0_0, VARIANT_0_0_0, VT_BOOL, VT_DISPATCH, VT_I4,
    VT_UNKNOWN, VariantClear,
};
use windows::core::{ComObject, GUID, HSTRING, IUnknown, Interface, PCWSTR};

use super::{
    PointerMode, PowerPointBackend, PowerPointRequest, PowerPointState, ScreenMode, success,
};

const MAX_SHOW_WINDOWS: i32 = 32;
const PENDING_CALL_TIMEOUT_MS: u32 = 8_000;
const RETRY_DELAYS_MS: [u32; 3] = [50, 100, 200];
static CLOCK_STARTED: LazyLock<Instant> = LazyLock::new(Instant::now);
static IID_NULL: GUID = GUID::zeroed();

const DISP_E_UNKNOWNNAME: i32 = 0x8002_0006u32 as i32;
const DISP_E_MEMBERNOTFOUND: i32 = 0x8002_0003u32 as i32;
const MK_E_UNAVAILABLE: i32 = 0x8004_01E3u32 as i32;
const RPC_E_CALL_REJECTED: i32 = 0x8001_0001u32 as i32;
const RPC_E_SERVER_DIED: i32 = 0x8001_0007u32 as i32;
const RPC_E_DISCONNECTED: i32 = 0x8001_0108u32 as i32;
const RPC_E_CALL_CANCELED: i32 = 0x8001_0002u32 as i32;
const RPC_E_RETRYLATER: i32 = 0x8001_010Au32 as i32;
const RPC_S_SERVER_UNAVAILABLE: i32 = 0x8007_06BAu32 as i32;
const CO_E_OBJNOTCONNECTED: i32 = 0x8004_01FDu32 as i32;

#[windows::core::implement(IMessageFilter)]
struct BoundedMessageFilter {
    deadline_ms: Arc<AtomicU64>,
}

#[allow(non_snake_case)]
impl IMessageFilter_Impl for BoundedMessageFilter_Impl {
    fn HandleInComingCall(
        &self,
        _dwcalltype: u32,
        _htaskcaller: HTASK,
        _dwtickcount: u32,
        _lpinterfaceinfo: *const INTERFACEINFO,
    ) -> u32 {
        SERVERCALL_ISHANDLED.0 as u32
    }

    fn RetryRejectedCall(&self, _htaskcallee: HTASK, dwtickcount: u32, dwrejecttype: u32) -> u32 {
        if request_expired(&self.deadline_ms)
            || dwrejecttype != SERVERCALL_REJECTED.0 as u32
                && dwrejecttype != SERVERCALL_RETRYLATER.0 as u32
        {
            return 0;
        }
        retry_delay(dwtickcount)
    }

    fn MessagePending(&self, _htaskcallee: HTASK, dwtickcount: u32, _dwpendingtype: u32) -> u32 {
        if !request_expired(&self.deadline_ms) && dwtickcount < PENDING_CALL_TIMEOUT_MS {
            PENDINGMSG_WAITDEFPROCESS.0 as u32
        } else {
            PENDINGMSG_CANCELCALL.0 as u32
        }
    }
}

fn retry_delay(elapsed_ms: u32) -> u32 {
    match elapsed_ms {
        0..=49 => 50,
        50..=149 => 100,
        150..=799 => 200,
        _ => 0,
    }
}

fn clock_millis() -> u64 {
    u64::try_from(CLOCK_STARTED.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn request_expired(deadline_ms: &AtomicU64) -> bool {
    let deadline = deadline_ms.load(Ordering::Acquire);
    deadline != 0 && clock_millis() >= deadline
}

fn remaining_millis(deadline_ms: &AtomicU64) -> u32 {
    u32::try_from(
        deadline_ms
            .load(Ordering::Acquire)
            .saturating_sub(clock_millis()),
    )
    .unwrap_or(u32::MAX)
}

pub(super) struct WindowsBackend {
    com_initialized: bool,
    message_filter_registered: bool,
    wait_event: Option<HANDLE>,
    request_deadline_ms: Option<Arc<AtomicU64>>,
    _message_filter: Option<ComObject<BoundedMessageFilter>>,
}

impl WindowsBackend {
    pub(super) fn new() -> Self {
        let initialization = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if initialization.is_err() {
            return Self {
                com_initialized: false,
                message_filter_registered: false,
                wait_event: None,
                request_deadline_ms: None,
                _message_filter: None,
            };
        }

        let wait_event = match unsafe { CreateEventW(None, false, false, None) } {
            Ok(event) => event,
            Err(_) => {
                unsafe {
                    CoUninitialize();
                }
                return Self {
                    com_initialized: false,
                    message_filter_registered: false,
                    wait_event: None,
                    request_deadline_ms: None,
                    _message_filter: None,
                };
            }
        };
        let request_deadline_ms = Arc::new(AtomicU64::new(0));
        let filter = ComObject::new(BoundedMessageFilter {
            deadline_ms: request_deadline_ms.clone(),
        });
        let message_filter = filter.to_interface::<IMessageFilter>();
        if unsafe { CoRegisterMessageFilter(&message_filter, None) }.is_err() {
            unsafe {
                let _ = CloseHandle(wait_event);
                CoUninitialize();
            }
            return Self {
                com_initialized: false,
                message_filter_registered: false,
                wait_event: None,
                request_deadline_ms: None,
                _message_filter: None,
            };
        }
        Self {
            com_initialized: true,
            message_filter_registered: true,
            wait_event: Some(wait_event),
            request_deadline_ms: Some(request_deadline_ms),
            _message_filter: Some(filter),
        }
    }
}

impl Drop for WindowsBackend {
    fn drop(&mut self) {
        if self.message_filter_registered {
            unsafe {
                let _ = CoRegisterMessageFilter(None, None);
            }
        }
        self._message_filter.take();
        if let Some(event) = self.wait_event.take() {
            unsafe {
                let _ = CloseHandle(event);
            }
        }
        if self.com_initialized {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

impl PowerPointBackend for WindowsBackend {
    fn call(&mut self, request: PowerPointRequest) -> Result<String, String> {
        if !self.com_initialized {
            return Err("PowerPoint COM automation could not be initialized".into());
        }
        let Some(deadline) = self.request_deadline_ms.as_ref() else {
            return Err("PowerPoint COM automation could not be initialized".into());
        };
        deadline.store(
            clock_millis().saturating_add(u64::from(PENDING_CALL_TIMEOUT_MS)),
            Ordering::Release,
        );
        let _deadline_guard = DeadlineGuard(deadline.clone());
        match request {
            PowerPointRequest::State => self.state().and_then(PowerPointState::json),
            PowerPointRequest::Start { from } => {
                self.start(from)?;
                success()
            }
            PowerPointRequest::End => {
                self.require_view()?.exit()?;
                success()
            }
            PowerPointRequest::Next => {
                self.require_view()?.method_void("Next")?;
                success()
            }
            PowerPointRequest::Previous => {
                self.require_view()?.method_void("Previous")?;
                success()
            }
            PowerPointRequest::Goto { slide } => {
                let view = self.require_view()?;
                let total = view.slide_total()?;
                validate_slide(slide, total)?;
                view.goto(slide)?;
                success()
            }
            PowerPointRequest::Screen(mode) => {
                let view = self.require_view()?;
                view.put_i32("State", screen_state_value(mode))?;
                success()
            }
            PowerPointRequest::Pointer(PointerMode::Laser) => {
                let view = self.require_view()?;
                view.put_bool("LaserPointerEnabled", true)
                    .map_err(|error| {
                        if error == ComError::MissingMember {
                            "laser pointer control is unavailable in this PowerPoint version".into()
                        } else {
                            public_com_error(error)
                        }
                    })?;
                success()
            }
            PowerPointRequest::Pointer(mode) => {
                let view = self.require_view()?;
                match view.put_bool("LaserPointerEnabled", false) {
                    Ok(()) | Err(ComError::MissingMember) => {}
                    Err(error) => return Err(public_com_error(error)),
                }
                view.put_i32(
                    "PointerType",
                    match mode {
                        PointerMode::Arrow => 1,
                        PointerMode::Pen => 2,
                        PointerMode::Laser => unreachable!("laser is handled above"),
                    },
                )?;
                success()
            }
        }
    }
}

impl WindowsBackend {
    fn state(&self) -> Result<PowerPointState, String> {
        let application = self.active_application()?;
        let Some(window) = self.active_show(&application)? else {
            return Ok(PowerPointState::stopped());
        };
        self.show_view(&window)?.state()
    }

    fn start(&self, from: Option<u32>) -> Result<(), String> {
        let application = self.active_application()?;
        if let Some(window) = self.active_show(&application)? {
            if let Some(slide) = from {
                let view = self.show_view(&window)?;
                validate_slide(slide, view.total)?;
                view.goto(slide)?;
            }
            return Ok(());
        }

        let presentations = self
            .property_dispatch(&application, "Presentations")
            .map_err(public_com_error)?;
        if self
            .property_i32(&presentations, "Count")
            .map_err(public_com_error)?
            <= 0
        {
            return Err("no active presentation is open in Microsoft PowerPoint".into());
        }
        let presentation = self
            .property_dispatch(&application, "ActivePresentation")
            .map_err(|error| match error {
                ComError::MissingMember | ComError::Other => {
                    "no active presentation is open in Microsoft PowerPoint".into()
                }
                other => public_com_error(other),
            })?;
        let total = self.dispatch(&presentation).slide_count()?;
        if total == 0 {
            return Err("the active PowerPoint presentation has no slides".into());
        }
        if let Some(slide) = from {
            validate_slide(slide, total)?;
        }

        let settings = self
            .property_dispatch(&presentation, "SlideShowSettings")
            .map_err(public_com_error)?;
        if from.is_none() {
            self.put_i32(&settings, "RangeType", 1)?;
        }
        let window = self
            .method_dispatch(&settings, "Run", &[])
            .map_err(public_com_error)?;
        if let Some(slide) = from {
            self.show_view(&window)?.goto(slide)?;
        }
        Ok(())
    }

    fn require_view(&self) -> Result<ShowView<'_>, String> {
        let application = self.active_application()?;
        let window = self
            .active_show(&application)?
            .ok_or_else(|| "no PowerPoint slide show is running".to_owned())?;
        self.show_view(&window)
    }

    fn show_view(&self, window: &IDispatch) -> Result<ShowView<'_>, String> {
        let presentation = self
            .property_dispatch(window, "Presentation")
            .map_err(public_com_error)?;
        let total = self.dispatch(&presentation).slide_count()?;
        let view = self
            .property_dispatch(window, "View")
            .map_err(public_com_error)?;
        Ok(ShowView {
            automation: self,
            value: view,
            total,
        })
    }

    fn active_application(&self) -> Result<IDispatch, String> {
        let prog_id = HSTRING::from("PowerPoint.Application");
        let clsid = self
            .retry(|| unsafe {
                CLSIDFromProgID(PCWSTR::from_raw(prog_id.as_ptr()))
                    .map_err(|error| dispatch_error("CLSIDFromProgID", error))
            })
            .map_err(|_| "Microsoft PowerPoint is not available on this computer".to_owned())?;
        let mut unknown: Option<IUnknown> = None;
        self.retry(|| unsafe {
            GetActiveObject(&clsid, None, &mut unknown)
                .map_err(|error| dispatch_error("GetActiveObject", error))
        })
        .map_err(|error| match error {
            ComError::Unavailable => "Microsoft PowerPoint is not running".into(),
            other => public_com_error(other),
        })?;
        unknown
            .and_then(|unknown| unknown.cast::<IDispatch>().ok())
            .ok_or_else(|| "Microsoft PowerPoint could not be automated".into())
    }

    fn active_show(&self, application: &IDispatch) -> Result<Option<IDispatch>, String> {
        let windows = self
            .property_dispatch(application, "SlideShowWindows")
            .map_err(public_com_error)?;
        let count = self
            .property_i32(&windows, "Count")
            .map_err(public_com_error)?;
        if count == 0 {
            return Ok(None);
        }
        if count < 0 {
            return Err("PowerPoint returned an invalid slide show state".into());
        }
        let inspect = count.min(MAX_SHOW_WINDOWS);
        for index in 1..=inspect {
            let window = self
                .item_dispatch(&windows, index)
                .map_err(public_com_error)?;
            match self.property_nonzero(&window, "Active") {
                Ok(true) => return Ok(Some(window)),
                Ok(false) | Err(ComError::MissingMember) => {}
                Err(error) => return Err(public_com_error(error)),
            }
        }
        self.item_dispatch(&windows, 1)
            .map(Some)
            .map_err(public_com_error)
    }

    fn dispatch<'a>(&'a self, value: &'a IDispatch) -> Dispatch<'a> {
        Dispatch {
            automation: self,
            value: value.clone(),
        }
    }

    fn property_dispatch(
        &self,
        target: &IDispatch,
        property: &'static str,
    ) -> Result<IDispatch, ComError> {
        self.invoke(target, property, DISPATCH_PROPERTYGET, &mut [])
            .and_then(|mut value| value.as_dispatch(property).ok_or(ComError::Other))
    }

    fn property_i32(&self, target: &IDispatch, property: &'static str) -> Result<i32, ComError> {
        self.invoke(target, property, DISPATCH_PROPERTYGET, &mut [])
            .and_then(|value| value.as_i32())
    }

    fn property_nonzero(
        &self,
        target: &IDispatch,
        property: &'static str,
    ) -> Result<bool, ComError> {
        self.invoke(target, property, DISPATCH_PROPERTYGET, &mut [])
            .and_then(|value| value.as_nonzero())
    }

    fn put_i32(
        &self,
        target: &IDispatch,
        property: &'static str,
        value: i32,
    ) -> Result<(), String> {
        self.invoke(
            target,
            property,
            DISPATCH_PROPERTYPUT,
            &mut [Variant::i32(value)],
        )
        .map(|_| ())
        .map_err(public_com_error)
    }

    fn put_bool(
        &self,
        target: &IDispatch,
        property: &'static str,
        value: bool,
    ) -> Result<(), ComError> {
        self.invoke(
            target,
            property,
            DISPATCH_PROPERTYPUT,
            &mut [Variant::boolean(value)],
        )
        .map(|_| ())
    }

    fn method_dispatch(
        &self,
        target: &IDispatch,
        method: &'static str,
        arguments: &[Variant],
    ) -> Result<IDispatch, ComError> {
        let mut arguments = arguments.iter().map(Variant::duplicate).collect::<Vec<_>>();
        self.invoke(target, method, DISPATCH_METHOD, &mut arguments)
            .and_then(|mut value| value.as_dispatch(method).ok_or(ComError::Other))
    }

    fn item_dispatch(&self, target: &IDispatch, index: i32) -> Result<IDispatch, ComError> {
        let property = self.invoke(
            target,
            "Item",
            DISPATCH_PROPERTYGET,
            &mut [Variant::i32(index)],
        );
        match property {
            Ok(mut value) => {
                if let Some(dispatch) = value.as_dispatch("Item") {
                    return Ok(dispatch);
                }
            }
            Err(error @ (ComError::Busy | ComError::Disconnected | ComError::Unavailable)) => {
                return Err(error);
            }
            Err(ComError::MissingMember | ComError::Other) => {}
        }
        self.invoke(target, "Item", DISPATCH_METHOD, &mut [Variant::i32(index)])
            .and_then(|mut value| value.as_dispatch("Item").ok_or(ComError::Other))
    }

    fn method_void(
        &self,
        target: &IDispatch,
        method: &'static str,
        arguments: &[Variant],
    ) -> Result<(), String> {
        let mut arguments = arguments.iter().map(Variant::duplicate).collect::<Vec<_>>();
        self.invoke(target, method, DISPATCH_METHOD, &mut arguments)
            .map(|_| ())
            .map_err(public_com_error)
    }

    fn invoke(
        &self,
        target: &IDispatch,
        member: &'static str,
        flags: DISPATCH_FLAGS,
        arguments: &mut [Variant],
    ) -> Result<Variant, ComError> {
        let dispid = self.member_id(target, member)?;
        let property_put = flags.0 & DISPATCH_PROPERTYPUT.0 != 0;
        let mut named_argument = DISPID_PROPERTYPUT;
        let mut raw_arguments = arguments
            .iter_mut()
            .map(|argument| unsafe { ptr::read(&argument.value) })
            .collect::<Vec<_>>();
        let parameters = DISPPARAMS {
            rgvarg: if raw_arguments.is_empty() {
                ptr::null_mut()
            } else {
                raw_arguments.as_mut_ptr()
            },
            rgdispidNamedArgs: if property_put {
                &mut named_argument
            } else {
                ptr::null_mut()
            },
            cArgs: raw_arguments.len() as u32,
            cNamedArgs: u32::from(property_put),
        };

        let result = self.retry(|| {
            let mut result = Variant::empty();
            unsafe {
                target.Invoke(
                    dispid,
                    iid_null_ptr(),
                    0,
                    flags,
                    &parameters,
                    Some(&mut result.value),
                    None,
                    None,
                )
            }
            .map_err(|error| dispatch_error(member, error))
            .map(|()| result)
        });
        if let Ok(value) = &result {
            log::debug!(
                "PowerPoint COM {member} flags=0x{:04x} returned variant type {}",
                flags.0,
                unsafe { value.variant_type().0 }
            );
        }
        result
    }

    fn member_id(&self, target: &IDispatch, member: &'static str) -> Result<i32, ComError> {
        let wide = member
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>();
        let names = [PCWSTR::from_raw(wide.as_ptr())];
        let mut dispid = 0;
        self.retry(|| unsafe {
            target
                .GetIDsOfNames(iid_null_ptr(), names.as_ptr(), 1, 0, &mut dispid)
                .map_err(|error| dispatch_error(member, error))
                .map(|()| dispid)
        })
    }

    fn retry<T>(&self, mut operation: impl FnMut() -> Result<T, ComError>) -> Result<T, ComError> {
        let mut attempt = 0;
        loop {
            if self.request_expired() {
                return Err(ComError::Busy);
            }
            match operation() {
                Ok(value) => return Ok(value),
                Err(error) if is_retryable(error) && attempt < RETRY_DELAYS_MS.len() => {
                    self.wait(RETRY_DELAYS_MS[attempt]);
                    attempt += 1;
                }
                Err(error) => return Err(error),
            }
        }
    }

    fn wait(&self, milliseconds: u32) {
        if let Some(event) = self.wait_event {
            let remaining = self
                .request_deadline_ms
                .as_ref()
                .map_or(milliseconds, |deadline| {
                    remaining_millis(deadline).min(milliseconds)
                });
            if remaining > 0 {
                let _ = unsafe { CoWaitForMultipleHandles(0, remaining, &[event]) };
            }
        }
    }

    fn request_expired(&self) -> bool {
        self.request_deadline_ms
            .as_ref()
            .is_some_and(|deadline| request_expired(deadline))
    }
}

struct DeadlineGuard(Arc<AtomicU64>);

impl Drop for DeadlineGuard {
    fn drop(&mut self) {
        self.0.store(0, Ordering::Release);
    }
}

struct Dispatch<'a> {
    automation: &'a WindowsBackend,
    value: IDispatch,
}

impl Dispatch<'_> {
    fn slide_count(&self) -> Result<u32, String> {
        let slides = self
            .automation
            .property_dispatch(&self.value, "Slides")
            .map_err(public_com_error)?;
        self.automation
            .property_i32(&slides, "Count")
            .map_err(public_com_error)?
            .try_into()
            .map_err(|_| "PowerPoint returned an invalid presentation slide count".to_owned())
    }
}

struct ShowView<'a> {
    automation: &'a WindowsBackend,
    value: IDispatch,
    total: u32,
}

impl ShowView<'_> {
    fn state(&self) -> Result<PowerPointState, String> {
        let slide = self
            .property_i32("CurrentShowPosition")?
            .try_into()
            .map_err(|_| "PowerPoint returned an invalid slide state".to_owned())?;
        if slide == 0 || slide > self.total {
            return Err("PowerPoint returned an invalid slide state".into());
        }
        Ok(PowerPointState {
            running: true,
            slide,
            total: self.total,
        })
    }

    fn slide_total(&self) -> Result<u32, String> {
        Ok(self.total)
    }

    fn property_i32(&self, property: &'static str) -> Result<i32, String> {
        self.automation
            .property_i32(&self.value, property)
            .map_err(public_com_error)
    }

    fn method_void(&self, method: &'static str) -> Result<(), String> {
        self.automation.method_void(&self.value, method, &[])
    }

    fn goto(&self, slide: u32) -> Result<(), String> {
        self.automation
            .method_void(&self.value, "GotoSlide", &[Variant::i32(slide as i32)])
    }

    fn exit(&self) -> Result<(), String> {
        self.method_void("Exit")
    }

    fn put_i32(&self, property: &'static str, value: i32) -> Result<(), String> {
        self.automation.put_i32(&self.value, property, value)
    }

    fn put_bool(&self, property: &'static str, value: bool) -> Result<(), ComError> {
        self.automation.put_bool(&self.value, property, value)
    }
}

struct Variant {
    value: VARIANT,
}

impl Variant {
    fn empty() -> Self {
        Self {
            value: VARIANT::default(),
        }
    }

    fn i32(value: i32) -> Self {
        Self {
            value: VARIANT {
                Anonymous: VARIANT_0 {
                    Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                        vt: VT_I4,
                        wReserved1: 0,
                        wReserved2: 0,
                        wReserved3: 0,
                        Anonymous: VARIANT_0_0_0 { lVal: value },
                    }),
                },
            },
        }
    }

    fn boolean(value: bool) -> Self {
        Self {
            value: VARIANT {
                Anonymous: VARIANT_0 {
                    Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                        vt: VT_BOOL,
                        wReserved1: 0,
                        wReserved2: 0,
                        wReserved3: 0,
                        Anonymous: VARIANT_0_0_0 {
                            boolVal: if value { VARIANT_TRUE } else { VARIANT_FALSE },
                        },
                    }),
                },
            },
        }
    }

    fn duplicate(&self) -> Self {
        unsafe {
            match self.variant_type() {
                VT_I4 => Self::i32(self.variant_data().lVal),
                VT_BOOL => Self::boolean(self.variant_data().boolVal.0 != 0),
                _ => Self::empty(),
            }
        }
    }

    fn as_i32(&self) -> Result<i32, ComError> {
        unsafe {
            if self.variant_type() == VT_I4 {
                Ok(self.variant_data().lVal)
            } else {
                Err(ComError::Other)
            }
        }
    }

    fn as_nonzero(&self) -> Result<bool, ComError> {
        unsafe {
            match self.variant_type() {
                VT_BOOL => Ok(self.variant_data().boolVal.0 != 0),
                VT_I4 => Ok(self.variant_data().lVal != 0),
                _ => Err(ComError::Other),
            }
        }
    }

    fn as_dispatch(&mut self, member: &str) -> Option<IDispatch> {
        unsafe {
            let variant_type = self.variant_type();
            if !is_dispatch_variant(variant_type) {
                log::debug!(
                    "PowerPoint COM {member} returned unsupported variant type {}",
                    variant_type.0
                );
                return None;
            }
            match variant_type {
                VT_DISPATCH => (*self.variant_data().pdispVal).as_ref().cloned(),
                VT_UNKNOWN => (*self.variant_data().punkVal)
                    .as_ref()
                    .and_then(|unknown| unknown.cast::<IDispatch>().ok()),
                _ => None,
            }
        }
    }

    unsafe fn variant_type(&self) -> VARENUM {
        unsafe { (*self.value.Anonymous.Anonymous).vt }
    }

    unsafe fn variant_data(&self) -> &VARIANT_0_0_0 {
        unsafe { &(*self.value.Anonymous.Anonymous).Anonymous }
    }
}

impl Drop for Variant {
    fn drop(&mut self) {
        unsafe {
            let _ = VariantClear(&mut self.value);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ComError {
    Busy,
    Disconnected,
    Unavailable,
    MissingMember,
    Other,
}

fn com_error(error: windows::core::Error) -> ComError {
    let hresult = error.code().0;
    match hresult {
        RPC_E_CALL_REJECTED | RPC_E_RETRYLATER | RPC_E_CALL_CANCELED => ComError::Busy,
        RPC_E_SERVER_DIED
        | RPC_E_DISCONNECTED
        | RPC_S_SERVER_UNAVAILABLE
        | CO_E_OBJNOTCONNECTED => ComError::Disconnected,
        MK_E_UNAVAILABLE => ComError::Unavailable,
        DISP_E_UNKNOWNNAME | DISP_E_MEMBERNOTFOUND => ComError::MissingMember,
        _ => ComError::Other,
    }
}

fn dispatch_error(member: &str, error: windows::core::Error) -> ComError {
    log::debug!(
        "PowerPoint COM {member} failed with HRESULT 0x{:08x}",
        error.code().0
    );
    com_error(error)
}

fn iid_null_ptr() -> *const GUID {
    &IID_NULL
}

fn is_dispatch_variant(variant_type: VARENUM) -> bool {
    matches!(variant_type, VT_DISPATCH | VT_UNKNOWN)
}

fn is_retryable(error: ComError) -> bool {
    matches!(error, ComError::Busy)
}

fn public_com_error(error: ComError) -> String {
    match error {
        ComError::Busy => "Microsoft PowerPoint is busy; try again".into(),
        ComError::Disconnected => {
            "Microsoft PowerPoint is unavailable; reopen the presentation and try again".into()
        }
        ComError::Unavailable => "Microsoft PowerPoint is not running".into(),
        ComError::MissingMember => {
            "this PowerPoint operation is unavailable in the installed version".into()
        }
        ComError::Other => "PowerPoint automation failed".into(),
    }
}

fn screen_state_value(mode: ScreenMode) -> i32 {
    match mode {
        ScreenMode::Normal => 1,
        ScreenMode::Black => 3,
        ScreenMode::White => 4,
    }
}

fn validate_slide(slide: u32, total: u32) -> Result<(), String> {
    if slide == 0 || slide > total {
        Err(format!(
            "slide number is out of range; presentation has {total} slides"
        ))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::thread;
    use std::time::Duration;

    use super::{
        RETRY_DELAYS_MS, ScreenMode, Variant, iid_null_ptr, is_dispatch_variant, retry_delay,
        screen_state_value,
    };
    use crate::AppBridge;
    use crate::bridges::powerpoint::PowerPointBridge;
    use windows::Win32::System::Variant::{VT_DISPATCH, VT_I4, VT_UNKNOWN};

    #[test]
    fn com_retry_schedule_is_bounded() {
        assert_eq!(RETRY_DELAYS_MS, [50, 100, 200]);
        assert_eq!(retry_delay(0), 50);
        assert_eq!(retry_delay(50), 100);
        assert_eq!(retry_delay(150), 200);
        assert_eq!(retry_delay(800), 0);
    }

    #[test]
    fn screen_enums_match_powerpoint_values() {
        assert_eq!(screen_state_value(ScreenMode::Normal), 1);
        assert_eq!(screen_state_value(ScreenMode::Black), 3);
        assert_eq!(screen_state_value(ScreenMode::White), 4);
    }

    #[test]
    fn automation_variants_preserve_numeric_values() {
        let value = Variant::i32(42);
        assert_eq!(value.as_i32(), Ok(42));
        let value = Variant::boolean(true);
        assert_eq!(value.as_nonzero(), Ok(true));
    }

    #[test]
    fn dispatch_calls_pass_a_non_null_iid_null_reference() {
        let pointer = iid_null_ptr();
        assert!(!pointer.is_null());
        assert_eq!(unsafe { *pointer }, windows::core::GUID::zeroed());
    }

    #[test]
    fn dispatch_variants_accept_dispatch_and_unknown_interfaces() {
        assert!(is_dispatch_variant(VT_DISPATCH));
        assert!(is_dispatch_variant(VT_UNKNOWN));
        assert!(!is_dispatch_variant(VT_I4));
    }

    #[test]
    #[ignore = "requires a running Microsoft PowerPoint presentation"]
    fn powerpoint_live_state_probe() {
        let bridge = PowerPointBridge::new().unwrap();
        let state = bridge
            .call("state", "{}")
            .expect("PowerPoint must be running for the live probe");
        let value: serde_json::Value = serde_json::from_str(&state).unwrap();
        println!("PowerPoint live state: {value}");
        if value["running"] == false {
            assert_eq!(
                value,
                serde_json::json!({"running": false, "slide": 0, "total": 0})
            );
        }
        assert!(value.get("running").is_some());
        assert!(value.get("slide").is_some());
        assert!(value.get("total").is_some());
        assert_eq!(value.as_object().unwrap().len(), 3);
    }

    #[test]
    #[ignore = "requires a running PowerPoint presentation with at least 5 slides"]
    fn powerpoint_live_workflow() {
        let bridge = PowerPointBridge::new().unwrap();
        let mut state = live_state(&bridge);
        println!("PowerPoint workflow initial state: {state}");
        assert!(live_object(&state).contains_key("running"));
        if state["running"] == true {
            live_success(&bridge, "end", "{}");
            settle_office();
            state = live_state(&bridge);
            assert_eq!(
                state,
                serde_json::json!({"running": false, "slide": 0, "total": 0})
            );
        }

        live_success(&bridge, "start", r#"{"from":2}"#);
        settle_office();
        assert_live_state(&bridge, true, 2, 5);

        live_success(&bridge, "next", "{}");
        settle_office();
        assert_live_state(&bridge, true, 3, 5);

        live_success(&bridge, "previous", "{}");
        settle_office();
        assert_live_state(&bridge, true, 2, 5);

        live_success(&bridge, "goto", r#"{"n":4}"#);
        settle_office();
        assert_live_state(&bridge, true, 4, 5);

        for mode in ["black", "white", "normal"] {
            let arguments = serde_json::json!({"mode": mode});
            live_success(&bridge, "screen", &arguments.to_string());
            settle_office();
            assert_live_state(&bridge, true, 4, 5);
        }

        for mode in ["pen", "laser", "arrow"] {
            let arguments = serde_json::json!({"mode": mode});
            live_success(&bridge, "pointer", &arguments.to_string());
            settle_office();
            assert_live_state(&bridge, true, 4, 5);
        }

        live_success(&bridge, "end", "{}");
        settle_office();
        let final_state = live_state(&bridge);
        assert_eq!(
            final_state,
            serde_json::json!({"running": false, "slide": 0, "total": 0})
        );
        println!("PowerPoint workflow final state: {final_state}");
    }

    fn live_success(bridge: &impl AppBridge, method: &str, arguments: &str) {
        let result = bridge
            .call(method, arguments)
            .unwrap_or_else(|error| panic!("{method} failed: {error}"));
        assert_eq!(result, r#"{"ok":true}"#, "{method} returned {result}");
        println!("PowerPoint workflow {method} {arguments}: {result}");
    }

    fn assert_live_state(bridge: &impl AppBridge, running: bool, slide: u32, minimum_total: u32) {
        let state = live_state(bridge);
        let value = live_object(&state);
        assert_eq!(value["running"].as_bool(), Some(running));
        assert_eq!(value["slide"].as_u64(), Some(u64::from(slide)));
        assert!(
            value["total"].as_u64().unwrap_or(0) >= u64::from(minimum_total),
            "PowerPoint total slides are too low: {state}"
        );
        assert_eq!(value.len(), 3);
        println!("PowerPoint workflow state: {state}");
    }

    fn live_state(bridge: &impl AppBridge) -> serde_json::Value {
        let state = bridge
            .call("state", "{}")
            .expect("PowerPoint state query failed");
        serde_json::from_str(&state).expect("PowerPoint state was not JSON")
    }

    fn live_object(state: &serde_json::Value) -> &serde_json::Map<String, serde_json::Value> {
        state
            .as_object()
            .expect("PowerPoint state was not a JSON object")
    }

    fn settle_office() {
        thread::sleep(Duration::from_millis(100));
    }
}
