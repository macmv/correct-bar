use std::{
  collections::HashMap,
  os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd},
  sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
  },
};

pub struct Gpu<A> {
  instance: wgpu::Instance,
  adapter:  wgpu::Adapter,
  device:   wgpu::Device,
  queue:    wgpu::Queue,

  windows: HashMap<WindowId, Window>,

  app:    A,
  cursor: Option<(f64, f64)>,

  pub waker: Option<Arc<Waker>>,
}

pub struct Waker {
  fd: OwnedFd,
}
impl Waker {
  pub fn new() -> Self {
    unsafe {
      let fd = libc::eventfd(0, 0);

      if fd < 0 {
        panic!("eventfd");
      }

      let flags = libc::fcntl(fd, libc::F_GETFL);
      libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);

      Waker { fd: OwnedFd::from_raw_fd(fd) }
    }
  }

  pub fn fd(&self) -> BorrowedFd<'_> { unsafe { BorrowedFd::borrow_raw(self.fd.as_raw_fd()) } }

  pub fn wake(&self) {
    unsafe {
      libc::write(self.fd.as_raw_fd(), &1_u64 as *const _ as *const libc::c_void, 8);
    }
  }

  pub fn clear(&self) {
    unsafe {
      libc::read(self.fd.as_raw_fd(), &mut 0_u64 as *mut _ as *mut libc::c_void, 8);
    }
  }
}

pub trait App {
  type Config;

  fn new(config: Self::Config, device: &wgpu::Device) -> Self;
  fn waker(&self) -> Option<Arc<Waker>>;
  fn create_window(
    &mut self,
    id: WindowId,
    kind: WindowKind,
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    scale: f64,
    width: u32,
    height: u32,
  );
  fn set_size(&mut self, id: WindowId, device: &wgpu::Device, factor: f64, width: u32, height: u32);
  fn dirty(&self, id: WindowId) -> bool;
  fn move_mouse(&mut self, id: WindowId, pos: Option<(f64, f64)>);
  fn click_mouse(&mut self, id: WindowId, pos: (f64, f64));
  fn draw(
    &mut self,
    id: WindowId,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    output: &wgpu::Texture,
  );
}

#[derive(Copy, Clone, Debug, Eq, Hash, PartialEq)]
pub struct WindowId(u32);

/// What a window is used for. The backend maps this to a shell role.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum WindowKind {
  Bar,
  Popup { parent: WindowId },
}

static NEXT_WINDOW_ID: AtomicU32 = AtomicU32::new(0);

pub struct Window {
  surface:        wgpu::Surface<'static>,
  surface_config: wgpu::SurfaceConfiguration,
}

impl WindowId {
  pub fn new(id: u32) -> Self { WindowId(id) }

  /// Allocates a fresh id. Ids are unique across the whole process, so the app
  /// and the backend can both allocate them.
  pub fn next() -> Self { WindowId(NEXT_WINDOW_ID.fetch_add(1, Ordering::Relaxed)) }
  pub fn as_u32(&self) -> u32 { self.0 }
}

impl<A: App> Gpu<A> {
  pub fn new(config: A::Config) -> Self {
    let instance = wgpu::Instance::new(&Default::default());

    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
      power_preference:       wgpu::PowerPreference::default(),
      compatible_surface:     None,
      force_fallback_adapter: false,
    }))
    .unwrap();

    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();

    let app = A::new(config, &device);
    let waker = app.waker();

    Gpu { instance, adapter, device, queue, windows: HashMap::new(), app, cursor: None, waker }
  }

  pub fn instance(&self) -> &wgpu::Instance { &self.instance }
  pub fn bar(&self, id: WindowId) -> Option<&Window> { self.windows.get(&id) }
  pub fn bar_mut(&mut self, id: WindowId) -> Option<&mut Window> { self.windows.get_mut(&id) }

  pub fn add_window(
    &mut self,
    id: WindowId,
    kind: WindowKind,
    surface: wgpu::Surface<'static>,
    scale: f64,
    width: u32,
    height: u32,
  ) {
    let surface_caps = surface.get_capabilities(&self.adapter);
    let surface_format = surface_caps
      .formats
      .iter()
      .copied()
      .find(|f| matches!(*f, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm))
      .expect("sRGB surface not supported");

    let config = wgpu::SurfaceConfiguration {
      usage:                         wgpu::TextureUsages::RENDER_ATTACHMENT,
      format:                        surface_format,
      width:                         (width as f64 * scale) as u32,
      height:                        (height as f64 * scale) as u32,
      present_mode:                  wgpu::PresentMode::AutoVsync,
      alpha_mode:                    if surface_caps
        .alpha_modes
        .contains(&wgpu::CompositeAlphaMode::PreMultiplied)
      {
        wgpu::CompositeAlphaMode::PreMultiplied
      } else {
        wgpu::CompositeAlphaMode::Opaque
      },
      view_formats:                  vec![],
      desired_maximum_frame_latency: 2,
    };

    surface.configure(&self.device, &config);

    self.windows.insert(id, Window { surface, surface_config: config });
    self.app.create_window(id, kind, &self.device, surface_format, scale, width, height);
  }

  pub fn move_mouse(&mut self, id: WindowId, pos: Option<(f64, f64)>) {
    self.cursor = pos;
    self.app.move_mouse(id, pos);
  }
  pub fn click_mouse(&mut self, id: WindowId) {
    if let Some(pos) = self.cursor {
      self.app.click_mouse(id, pos);
    }
  }

  pub fn needs_render(&self) -> bool { self.windows.keys().any(|id| self.app.dirty(*id)) }

  pub fn render(&mut self) {
    for (&id, bar) in &mut self.windows {
      if self.app.dirty(id)
        && let Ok(output) = bar.surface.get_current_texture()
      {
        self.app.draw(id, &self.device, &self.queue, &output.texture);
        output.present();
      }
    }
  }

  pub fn render_bar(&mut self, id: WindowId) {
    if let Some(window) = self.windows.get(&id) {
      let output = window.surface.get_current_texture().unwrap();

      self.app.draw(id, &self.device, &self.queue, &output.texture);
      output.present();
    }
  }

  pub fn set_size(&mut self, id: WindowId, scale: f64, width: u32, height: u32) {
    let Some(bar) = self.windows.get_mut(&id) else { return };

    bar.surface_config.width = (width as f64 * scale) as u32;
    bar.surface_config.height = (height as f64 * scale) as u32;

    bar.surface.configure(&self.device, &bar.surface_config);
    self.app.set_size(id, &self.device, scale, width, height);
  }
}
