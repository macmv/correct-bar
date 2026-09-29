use std::{
  collections::HashMap,
  sync::{Arc, atomic::AtomicBool},
};

use cb_bar::{Module, TextLayout};
use cb_core::{Color, Text, Waker};
use dbus::{
  arg::{RefArg, Variant},
  blocking::Connection,
  message::MatchRule,
};
use kurbo::{BezPath, Point};
use parking_lot::Mutex;

use crate::{Dirty, UpdateGroup};

pub struct Bluetooth {
  pub primary:   Color,
  pub secondary: Color,
}
struct BluetoothModule {
  spec: Bluetooth,

  dirty:   Dirty,
  devices: Option<TextLayout>,
}

impl From<Bluetooth> for Box<dyn cb_bar::Module> {
  fn from(spec: Bluetooth) -> Self {
    Box::new(BluetoothModule { spec, dirty: UPDATERS.lock().add(), devices: None })
  }
}

static STATE: Mutex<BluetoothState> = Mutex::new(BluetoothState { connected: Vec::new() });
static UPDATERS: Mutex<UpdateGroup> = Mutex::new(UpdateGroup::new());

struct BluetoothState {
  /// The names of all connected devices.
  connected: Vec<String>,
}

type ManagedObjects =
  HashMap<dbus::Path<'static>, HashMap<String, HashMap<String, Variant<Box<dyn RefArg>>>>>;

impl BluetoothState {
  fn update_from(&mut self, conn: &Connection) {
    let timeout = std::time::Duration::from_secs(5);

    let bluez = conn.with_proxy("org.bluez", "/", timeout);
    let objects: Result<(ManagedObjects,), _> =
      bluez.method_call("org.freedesktop.DBus.ObjectManager", "GetManagedObjects", ());

    let Ok((objects,)) = objects else {
      self.connected.clear();
      return;
    };

    let mut connected = vec![];
    for (path, interfaces) in objects {
      let Some(device) = interfaces.get("org.bluez.Device1") else { continue };

      if device.get("Connected").and_then(|v| v.0.as_u64()) != Some(1) {
        continue;
      }

      let name = device
        .get("Alias")
        .or_else(|| device.get("Name"))
        .and_then(|v| v.0.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| path.to_string());
      connected.push(name);
    }

    connected.sort();
    self.connected = connected;
  }
}

fn setup(waker: &Arc<Waker>) {
  static SETUP: AtomicBool = AtomicBool::new(false);

  if !SETUP.swap(true, std::sync::atomic::Ordering::SeqCst) {
    let waker = waker.clone();
    std::thread::spawn(move || {
      let timeout = std::time::Duration::from_secs(5);

      let conn = Connection::new_system().unwrap();

      STATE.lock().update_from(&conn);
      UPDATERS.lock().mark_dirty();
      waker.wake();

      let mut rule = MatchRule::new();
      rule.msg_type = Some(dbus::MessageType::Signal);
      rule.interface = Some("org.freedesktop.DBus.Properties".into());
      rule.member = Some("PropertiesChanged".into());
      rule.path = Some("/org/bluez".into());
      rule.path_is_namespace = true;

      conn
        .add_match(rule, move |_: (), conn, _msg| {
          STATE.lock().update_from(conn);
          UPDATERS.lock().mark_dirty();
          waker.wake();

          true
        })
        .unwrap();

      loop {
        conn.process(timeout).unwrap();
      }
    });
  }
}

impl Module for BluetoothModule {
  fn updater(&self) -> cb_bar::Updater<'_> { cb_bar::Updater::Atomic(self.dirty.get()) }

  fn layout(&mut self, layout: &mut cb_bar::Layout) {
    setup(layout.waker);
    self.dirty.clear();

    layout.pad(20.0);

    {
      let state = STATE.lock();
      if state.connected.is_empty() {
        self.devices = None;
      } else {
        let mut text = Text::new();
        for (i, name) in state.connected.iter().enumerate() {
          if i != 0 {
            text.push(", ", self.spec.secondary);
          }
          text.push(name, self.spec.primary);
        }
        self.devices = Some(layout.layout_text(text, self.spec.primary));
      }
    }

    layout.pad(5.0);
  }

  fn render(&self, render: &mut cb_core::Render) {
    let center = Point::new(10.0, 17.0);

    let mut rune = BezPath::new();
    rune.move_to(center + (-3.0, 3.0));
    rune.line_to(center + (3.0, -3.0));
    rune.line_to(center + (0.0, -6.0));
    rune.line_to(center + (0.0, 6.0));
    rune.line_to(center + (3.0, 3.0));
    rune.line_to(center + (-3.0, -3.0));

    let color = if self.devices.is_some() { self.spec.primary } else { self.spec.secondary };
    render.stroke_with_width(&rune, color, 1.5);

    if let Some(devices) = &self.devices {
      render.draw(devices);
    }
  }
}
