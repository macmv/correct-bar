use std::{collections::HashMap, os::fd::AsRawFd, ptr::NonNull};

use cb_common::{Gpu, WindowId};
use wayland_client::{
  Connection, Dispatch, Proxy, QueueHandle, delegate_noop,
  protocol::{
    wl_callback, wl_compositor, wl_display, wl_output, wl_pointer, wl_registry, wl_seat,
    wl_shm_pool, wl_surface,
  },
};
use wayland_protocols::{
  wp::{
    fractional_scale::v1::client::{wp_fractional_scale_manager_v1, wp_fractional_scale_v1},
    viewporter::client::{wp_viewport, wp_viewporter},
  },
  xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base},
};
use wayland_protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1, zwlr_layer_surface_v1};
use wgpu::{
  SurfaceTargetUnsafe,
  rwh::{RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle},
};

struct AppData<A> {
  gpu: Gpu<A>,

  display:  Option<wl_display::WlDisplay>,
  monitors: HashMap<MonitorId, Monitor>,
  windows:  HashMap<WindowId, Window>,

  next_window_id: WindowId,

  compositor:       Option<wl_compositor::WlCompositor>,
  seat:             Option<wl_seat::WlSeat>,
  shell:            Option<zwlr_layer_shell_v1::ZwlrLayerShellV1>,
  wm_base:          Option<xdg_wm_base::XdgWmBase>,
  viewporter:       Option<wp_viewporter::WpViewporter>,
  fractional_scale: Option<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1>,

  pointer_surface: Option<wl_surface::WlSurface>,
}

#[derive(Copy, Clone, Debug, Eq, Hash, PartialEq)]
pub struct MonitorId(u32);

#[derive(Debug)]
struct Monitor {
  output: wl_output::WlOutput,

  bar: WindowId,
}

/// What a window is being used for. This decides which shell objects back the
/// `wl_surface`.
enum Role {
  Layer {
    monitor:       MonitorId,
    // Created once the layer shell is available.
    layer_surface: Option<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1>,
  },
}

struct Window {
  role:     Role,
  surface:  Option<wl_surface::WlSurface>,
  viewport: Option<wp_viewport::WpViewport>,

  // Logical size.
  width:  u32,
  height: u32,
  scale:  f64,
}

impl<A: cb_common::App + 'static> AppData<A> {
  fn on_change(&mut self, qh: &QueueHandle<AppData<A>>) {
    if let Some(shell) = &self.shell
      && let Some(compositor) = &self.compositor
      && let Some(viewporter) = &self.viewporter
    {
      for (id, window) in &mut self.windows {
        if window.surface.is_none() {
          window.surface = Some(compositor.create_surface(qh, *id));
          window.viewport =
            Some(viewporter.get_viewport(&window.surface.as_ref().unwrap(), qh, ()));

          if let Some(scale) = &self.fractional_scale {
            scale.get_fractional_scale(window.surface.as_ref().unwrap(), qh, *id);
          }
        }
      }

      for (id, window) in &mut self.windows {
        let Role::Layer { monitor, layer_surface } = &mut window.role;

        if layer_surface.is_none() {
          let monitor = self.monitors.get(monitor).unwrap();
          let surface = window.surface.as_ref().unwrap();

          let new_layer_surface = shell.get_layer_surface(
            surface,
            Some(&monitor.output),
            zwlr_layer_shell_v1::Layer::Background,
            "foo".into(),
            qh,
            *id,
          );

          new_layer_surface.set_size(0, 40);
          new_layer_surface.set_anchor(
            zwlr_layer_surface_v1::Anchor::Top
              | zwlr_layer_surface_v1::Anchor::Left
              | zwlr_layer_surface_v1::Anchor::Right,
          );
          new_layer_surface.set_margin(0, 0, 0, 0);
          new_layer_surface.set_exclusive_edge(zwlr_layer_surface_v1::Anchor::Top);
          new_layer_surface.set_exclusive_zone(30);

          surface.commit();

          *layer_surface = Some(new_layer_surface);
        }
      }
    }
  }
}

impl<A: cb_common::App> Dispatch<wl_surface::WlSurface, WindowId> for AppData<A> {
  fn event(
    state: &mut Self,
    surface: &wl_surface::WlSurface,
    event: wl_surface::Event,
    id: &WindowId,
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
    // Prefer fractional scales when available.
    if state.fractional_scale.is_some() {
      return;
    }

    match event {
      wl_surface::Event::PreferredBufferScale { factor } => {
        let Some(window) = state.windows.get_mut(id) else { return };

        if window.scale != factor as f64 {
          window.scale = factor as f64;
          state.gpu.set_size(*id, factor as f64, window.width, window.height);

          // NB: Do we need to edit the viewport here?

          surface.set_buffer_scale(factor);
          surface.commit();
          state.gpu.render_bar(*id);
        }
      }
      _ => {
        // println!("surface event: {:?}", event);
      }
    }
  }
}

impl<A: cb_common::App> Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, WindowId>
  for AppData<A>
{
  fn event(
    state: &mut Self,
    layer_surface: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
    event: zwlr_layer_surface_v1::Event,
    id: &WindowId,
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
    match event {
      zwlr_layer_surface_v1::Event::Configure { serial, width, height } => {
        layer_surface.ack_configure(serial);
        state.configure_window(*id, width, height);

        // TODO: Request a new frame with this:
        // window.surface.as_ref().unwrap().frame(qh, *id);
      }
      _ => {}
    }
  }
}

impl<A: cb_common::App> Dispatch<wl_callback::WlCallback, WindowId> for AppData<A> {
  fn event(
    state: &mut Self,
    _: &wl_callback::WlCallback,
    _: wl_callback::Event,
    id: &WindowId,
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
    println!("drawing!!");
    state.gpu.render_bar(*id);
  }
}

impl<A: cb_common::App> Dispatch<wp_fractional_scale_v1::WpFractionalScaleV1, WindowId>
  for AppData<A>
{
  fn event(
    state: &mut Self,
    _: &wp_fractional_scale_v1::WpFractionalScaleV1,
    event: wp_fractional_scale_v1::Event,
    id: &WindowId,
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
    match event {
      wp_fractional_scale_v1::Event::PreferredScale { scale } => {
        let scale = scale as f64 / 120.0;

        let Some(window) = state.windows.get_mut(id) else { return };
        let Some(viewport) = window.viewport.as_ref() else { return };

        if window.scale != scale {
          window.scale = scale;

          if window.width > 0 && window.height > 0 {
            state.gpu.set_size(*id, scale, window.width, window.height);

            viewport.set_destination(window.width as i32, window.height as i32);
            state.gpu.render_bar(*id);
          }
        }

        println!("fractional scale: {scale}");
      }
      _ => {}
    }
  }
}

impl<A: cb_common::App> Dispatch<wl_pointer::WlPointer, ()> for AppData<A> {
  fn event(
    state: &mut Self,
    _: &wl_pointer::WlPointer,
    event: wl_pointer::Event,
    _: &(),
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
    match event {
      wl_pointer::Event::Enter { surface, surface_x, surface_y, .. } => {
        state.pointer_surface = Some(surface);
        if let Some(bar) = state.pointer_bar() {
          state.gpu.move_mouse(bar, Some((surface_x, surface_y)));
        }
      }
      wl_pointer::Event::Leave { .. } => {
        if let Some(bar) = state.pointer_bar() {
          state.gpu.move_mouse(bar, None);
        }

        state.pointer_surface = None;
      }

      wl_pointer::Event::Button { state: s, .. } => {
        if matches!(s.into_result(), Ok(wl_pointer::ButtonState::Pressed)) {
          if let Some(bar) = state.pointer_bar() {
            state.gpu.click_mouse(bar);
          }
        }
      }

      wl_pointer::Event::Motion { surface_x, surface_y, .. } => {
        if let Some(bar) = state.pointer_bar() {
          state.gpu.move_mouse(bar, Some((surface_x, surface_y)));
        }
      }

      _ => {}
    }
  }
}

delegate_noop!(@<A> AppData<A>: ignore wl_output::WlOutput);
delegate_noop!(@<A> AppData<A>: ignore wl_shm_pool::WlShmPool);
delegate_noop!(@<A> AppData<A>: ignore wl_compositor::WlCompositor);
delegate_noop!(@<A> AppData<A>: ignore xdg_surface::XdgSurface);
delegate_noop!(@<A> AppData<A>: ignore xdg_toplevel::XdgToplevel);
delegate_noop!(@<A> AppData<A>: ignore zwlr_layer_shell_v1::ZwlrLayerShellV1);
delegate_noop!(@<A> AppData<A>: ignore wl_seat::WlSeat);
delegate_noop!(@<A> AppData<A>: ignore wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1);
delegate_noop!(@<A> AppData<A>: ignore wp_viewporter::WpViewporter);
delegate_noop!(@<A> AppData<A>: ignore wp_viewport::WpViewport);

impl<A: cb_common::App> Dispatch<xdg_wm_base::XdgWmBase, ()> for AppData<A> {
  fn event(
    _: &mut Self,
    wm_base: &xdg_wm_base::XdgWmBase,
    event: xdg_wm_base::Event,
    _: &(),
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
    if let xdg_wm_base::Event::Ping { serial } = event {
      wm_base.pong(serial);
    }
  }
}

impl<A: cb_common::App> AppData<A> {
  fn pointer_bar(&mut self) -> Option<WindowId> {
    let surface = self.pointer_surface.as_ref()?;

    for (id, m) in &self.windows {
      if m.surface.as_ref().is_some_and(|m| surface == m) {
        return Some(*id);
      }
    }

    None
  }

  fn create_window(&mut self, role: Role) -> WindowId {
    let id = self.next_window_id;
    self.next_window_id = WindowId::new(id.as_u32() + 1);
    self
      .windows
      .insert(id, Window { role, surface: None, viewport: None, width: 0, height: 0, scale: 1.0 });
    id
  }

  /// Applies a new logical size to a window, creating its wgpu surface on the
  /// first call. This is shared by every role, once the role's shell object has
  /// acked the configure.
  fn configure_window(&mut self, id: WindowId, width: u32, height: u32) {
    let Some(window) = self.windows.get_mut(&id) else { return };

    window.width = width;
    window.height = height;

    if let Some(viewport) = window.viewport.as_ref() {
      viewport.set_destination(width as i32, height as i32);
    }

    if self.gpu.bar(id).is_some() {
      self.gpu.set_size(id, window.scale, width, height);
    } else {
      unsafe {
        let raw_display = RawDisplayHandle::Wayland(WaylandDisplayHandle::new(
          NonNull::new_unchecked(self.display.as_ref().unwrap().id().as_ptr() as *mut _),
        ));
        let raw_window = RawWindowHandle::Wayland(WaylandWindowHandle::new(
          NonNull::new_unchecked(window.surface.as_ref().unwrap().id().as_ptr() as *mut _),
        ));

        let surface = self
          .gpu
          .instance()
          .create_surface_unsafe(SurfaceTargetUnsafe::RawHandle {
            raw_display_handle: raw_display,
            raw_window_handle:  raw_window,
          })
          .expect("create_surface failed");
        self.gpu.add_bar(id, surface, window.scale, width, height);
      }
    }

    self.gpu.render_bar(id);
  }
}

impl<A: cb_common::App + 'static> Dispatch<wl_registry::WlRegistry, ()> for AppData<A> {
  fn event(
    state: &mut Self,
    registry: &wl_registry::WlRegistry,
    event: wl_registry::Event,
    _: &(),
    _: &Connection,
    qh: &QueueHandle<Self>,
  ) {
    if let wl_registry::Event::Global { name, interface, version } = event {
      if interface == wl_output::WlOutput::interface().name {
        let monitor = MonitorId(name);
        let bar = state.create_window(Role::Layer { monitor, layer_surface: None });

        state
          .monitors
          .insert(monitor, Monitor { output: registry.bind(name, version, qh, ()), bar });
      } else if interface == wl_compositor::WlCompositor::interface().name {
        state.compositor = Some(registry.bind(name, version, qh, ()));
      } else if interface == wl_seat::WlSeat::interface().name {
        state.seat = Some(registry.bind(name, version, qh, ()));
        state.seat.as_ref().unwrap().get_pointer(qh, ());
      } else if interface == zwlr_layer_shell_v1::ZwlrLayerShellV1::interface().name {
        state.shell = Some(registry.bind(name, version, qh, ()));
      } else if interface == xdg_wm_base::XdgWmBase::interface().name {
        state.wm_base = Some(registry.bind(name, version.min(6), qh, ()));
      } else if interface == wp_viewporter::WpViewporter::interface().name {
        state.viewporter = Some(registry.bind(name, version, qh, ()));
      } else if interface
        == wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1::interface().name
      {
        state.fractional_scale = Some(registry.bind(name, version, qh, ()));
      }

      state.on_change(qh);
    }
  }
}

pub fn setup<A: cb_common::App + 'static>(config: A::Config) {
  let conn = Connection::connect_to_env().unwrap();

  let display = conn.display();
  let mut event_queue = conn.new_event_queue();

  let qh = event_queue.handle();
  display.get_registry(&qh, ());

  let mut app = AppData {
    gpu:              Gpu::<A>::new(config),
    monitors:         HashMap::new(),
    windows:          HashMap::new(),
    next_window_id:   WindowId::new(0),
    compositor:       None,
    shell:            None,
    wm_base:          None,
    seat:             None,
    viewporter:       None,
    fractional_scale: None,
    display:          None,
    pointer_surface:  None,
  };
  app.display = Some(display);

  loop {
    event_queue.dispatch_pending(&mut app).unwrap();

    if app.gpu.needs_render() {
      app.gpu.render();
    }

    event_queue.flush().unwrap();

    if let Some(guard) = event_queue.prepare_read() {
      blocking_read(guard, app.gpu.waker.as_deref(), Some(std::time::Duration::from_secs(1)))
        .unwrap();
    }
  }
}

// Copied from `wayland-client::conn::blocking_read`, so we can pass in a
// timeout.
fn blocking_read(
  guard: wayland_backend::client::ReadEventsGuard,
  waker: Option<&cb_common::Waker>,
  timeout: Option<std::time::Duration>,
) -> Result<usize, wayland_backend::client::WaylandError> {
  let mut fds: [libc::pollfd; 2] = unsafe { std::mem::zeroed() };

  fds[0].fd = guard.connection_fd().as_raw_fd();
  fds[0].events = libc::POLLIN | libc::POLLERR;
  let mut n_fds = 1;

  if let Some(waker) = waker {
    fds[1].fd = waker.fd().as_raw_fd();
    fds[1].events = libc::POLLIN | libc::POLLERR;
    n_fds = 2;
  }

  loop {
    let ret = unsafe {
      libc::poll(&mut fds as *mut _, n_fds, timeout.map(|t| t.as_millis() as _).unwrap_or(-1))
    };

    if ret == -1 {
      let err = std::io::Error::last_os_error();
      match err.kind() {
        std::io::ErrorKind::Interrupted => continue,
        _ => return Err(wayland_backend::client::WaylandError::Io(err)),
      }
    }

    break;
  }

  let mut res = Ok(0);

  let mut guard = Some(guard);
  for (i, fd) in fds.iter().enumerate() {
    if fd.revents == 0 {
      continue;
    }

    match i {
      0 => {
        res = match guard.take().unwrap().read() {
          Ok(n) => Ok(n),
          // if we are still "wouldblock", just return 0; the caller will retry.
          Err(wayland_backend::client::WaylandError::Io(e))
            if e.kind() == std::io::ErrorKind::WouldBlock =>
          {
            Ok(0)
          }
          Err(e) => Err(e),
        }
      }

      1 => waker.as_ref().unwrap().clear(),

      _ => unreachable!(),
    }
  }

  res
}
