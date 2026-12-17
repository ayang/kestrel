//! Best-effort activation of the already-existing Wayland window.
//!
//! `winit` 0.30 can apply an activation token only while creating a window and
//! ignores `set_visible`/`set_minimized(false)` on Wayland. GlobalShortcuts
//! supplies an `activation_token` with its Activated signal; applying it to the
//! current `wl_surface` lets the compositor restore and focus the launcher when
//! it was minimized.

use std::ffi::c_void;

use eframe::Frame;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use wayland_client::{
    backend::ObjectId,
    globals::{registry_queue_init, GlobalListContents},
    protocol::{wl_registry::WlRegistry, wl_surface::WlSurface},
    Connection, Dispatch, Proxy, QueueHandle,
};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;

struct ActivationState;

impl Dispatch<WlRegistry, GlobalListContents> for ActivationState {
    fn event(
        _state: &mut Self,
        _proxy: &WlRegistry,
        _event: <WlRegistry as Proxy>::Event,
        _data: &GlobalListContents,
        _connection: &Connection,
        _queue_handle: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<XdgActivationV1, ()> for ActivationState {
    fn event(
        _state: &mut Self,
        _proxy: &XdgActivationV1,
        _event: <XdgActivationV1 as Proxy>::Event,
        _data: &(),
        _connection: &Connection,
        _queue_handle: &QueueHandle<Self>,
    ) {
    }
}

fn activate_surface(display: *mut c_void, surface: *mut c_void, token: &str) -> Result<(), String> {
    if token.trim().is_empty() {
        return Err("empty Wayland activation token".into());
    }
    unsafe {
        // Wrap the compositor connection owned by winit without taking
        // ownership of its wl_display. A private queue avoids stealing events
        // from winit while this one-shot roundtrip runs on the UI thread.
        let backend = wayland_backend::sys::client::Backend::from_foreign_display(display.cast());
        let connection = Connection::from_backend(backend);
        let (globals, mut queue) = registry_queue_init::<ActivationState>(&connection)
            .map_err(|error| error.to_string())?;
        let queue_handle = queue.handle();
        let activation: XdgActivationV1 = globals
            .bind(&queue_handle, 1..=1, ())
            .map_err(|error| error.to_string())?;
        let id = ObjectId::from_ptr(WlSurface::interface(), surface.cast())
            .map_err(|error| error.to_string())?;
        let surface_proxy =
            WlSurface::from_id(&connection, id).map_err(|error| error.to_string())?;
        activation.activate(token.to_owned(), &surface_proxy);
        activation.destroy();
        queue
            .roundtrip(&mut ActivationState)
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// Apply a GlobalShortcuts activation token to the current Wayland surface.
///
/// On non-Wayland windows this is a no-op, because the normal focus path
/// already handles those platforms.
pub fn activate_existing_window(frame: &Frame, token: &str) -> Result<(), String> {
    let display_handle = frame.display_handle().map_err(|error| error.to_string())?;
    let window_handle = frame.window_handle().map_err(|error| error.to_string())?;
    let RawDisplayHandle::Wayland(display) = display_handle.as_raw() else {
        return Ok(());
    };
    let RawWindowHandle::Wayland(surface) = window_handle.as_raw() else {
        return Ok(());
    };
    activate_surface(display.display.as_ptr(), surface.surface.as_ptr(), token)
}
