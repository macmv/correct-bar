use std::sync::{Arc, atomic::AtomicBool};

use cb_bar::{Module, TextLayout};
use cb_core::{Color, Waker};
use dbus::{
  blocking::stdintf::org_freedesktop_dbus::Properties, message::MatchRule, strings::Interface,
};
use kurbo::{Point, Vec2};
use parking_lot::Mutex;

use crate::{Dirty, UpdateGroup};

pub struct NetworkManager {
  pub primary:   Color,
  pub secondary: Color,
}
struct NetworkManagerModule {
  spec: NetworkManager,

  dirty:   Dirty,
  network: Option<TextLayout>,
}

impl From<NetworkManager> for Box<dyn cb_bar::Module> {
  fn from(spec: NetworkManager) -> Self {
    Box::new(NetworkManagerModule { spec, dirty: UPDATERS.lock().add(), network: None })
  }
}

static STATE: Mutex<NetworkState> =
  Mutex::new(NetworkState { connectivity: NmState::Unknown, network: None });
static UPDATERS: Mutex<UpdateGroup> = Mutex::new(UpdateGroup::new());

struct NetworkState {
  connectivity: NmState,
  network:      Option<String>,
}

fn setup(waker: &Arc<Waker>) {
  static SETUP: AtomicBool = AtomicBool::new(false);

  if !SETUP.swap(true, std::sync::atomic::Ordering::SeqCst) {
    let waker = waker.clone();
    std::thread::spawn(move || {
      use dbus::blocking::{Connection, Proxy};

      let timeout = std::time::Duration::from_secs(5);

      let conn = Connection::new_system().unwrap();
      let nm = Proxy::new(
        "org.freedesktop.NetworkManager",
        "/org/freedesktop/NetworkManager",
        timeout,
        &conn,
      );

      let (devices,): (Vec<dbus::Path>,) =
        nm.method_call("org.freedesktop.NetworkManager", "GetDevices", ()).unwrap();

      let mut rule = MatchRule::new_signal("org.freedesktop.NetworkManager", "StateChanged");
      rule.path = Some("/org/freedesktop/NetworkManager".into());
      rule.sender = Some("org.freedesktop.NetworkManager".into());
      rule.interface = Some(Interface::from_slice("org.freedesktop.NetworkManager").unwrap());

      conn
        .add_match(rule, move |(new_state,): (u32,), conn, _msg| {
          let nm = conn.with_proxy(
            "org.freedesktop.NetworkManager",
            "/org/freedesktop/NetworkManager",
            timeout,
          );

          let primary_connection: dbus::Path =
            nm.get("org.freedesktop.NetworkManager", "PrimaryConnection").unwrap();

          let primary =
            conn.with_proxy("org.freedesktop.NetworkManager", primary_connection, timeout);

          let network: Option<String> =
            primary.get("org.freedesktop.NetworkManager.Connection.Active", "Id").ok();

          {
            let mut state = STATE.lock();
            if let Ok(nm_state) = NmState::try_from(new_state) {
              state.connectivity = nm_state;
            }
            state.network = network;
          }
          UPDATERS.lock().mark_dirty();
          waker.wake();

          true
        })
        .unwrap();

      for dev_path in devices {
        let dev = conn.with_proxy("org.freedesktop.NetworkManager", &dev_path, timeout);

        // DeviceType: 2 == NM_DEVICE_TYPE_WIFI
        let dev_type: u32 = dev.get("org.freedesktop.NetworkManager.Device", "DeviceType").unwrap();
        if dev_type != 2 {
          continue;
        }

        println!("Wi-Fi device: {}", dev_path);

        // Wireless device: AccessPoints property -> ao
        let aps: Vec<dbus::Path> =
          dev.get("org.freedesktop.NetworkManager.Device.Wireless", "AccessPoints").unwrap();

        for ap_path in aps {
          let ap = conn.with_proxy("org.freedesktop.NetworkManager", ap_path, timeout);

          let ssid: Vec<u8> = ap.get("org.freedesktop.NetworkManager.AccessPoint", "Ssid").unwrap();
          let strength: u8 =
            ap.get("org.freedesktop.NetworkManager.AccessPoint", "Strength").unwrap();

          println!("  {:>3}%  {:?}", strength, String::from_utf8_lossy(&ssid));
        }
      }

      loop {
        conn.process(timeout).unwrap();
      }
    });
  }
}

#[derive(Debug)]
enum NmState {
  /// Networking state is unknown.
  Unknown       = 0,
  /// Networking is not enabled.
  Asleep        = 10,
  /// There is no active network connection.
  Disconnected  = 20,
  /// Network connections are being cleaned up.
  Disconnecting = 30,
  /// A network connection is being started.
  Connecting    = 40,
  /// There is only local IPv4 and/or IPv6 connectivity
  Local         = 50,
  /// There is only site-wide IPv4 and/or IPv6 connectivity
  Site          = 60,
  /// There is global IPv4 and/or IPv6 Internet connectivity.
  Global        = 70,
}

impl TryFrom<u32> for NmState {
  type Error = ();
  fn try_from(value: u32) -> Result<Self, Self::Error> {
    match value {
      0 => Ok(NmState::Unknown),
      10 => Ok(NmState::Asleep),
      20 => Ok(NmState::Disconnected),
      30 => Ok(NmState::Disconnecting),
      40 => Ok(NmState::Connecting),
      50 => Ok(NmState::Local),
      60 => Ok(NmState::Site),
      70 => Ok(NmState::Global),
      _ => Err(()),
    }
  }
}

impl Module for NetworkManagerModule {
  fn updater(&self) -> cb_bar::Updater<'_> { cb_bar::Updater::Atomic(self.dirty.get()) }

  fn layout(&mut self, layout: &mut cb_bar::Layout) {
    setup(layout.waker);
    self.dirty.clear();

    layout.pad(30.0);

    {
      let state = STATE.lock();
      if let Some(net) = &state.network {
        self.network = Some(layout.layout_text(net, self.spec.primary));
      } else {
        self.network = Some(layout.layout_text("disconnected", self.spec.secondary));
      }
    }

    layout.pad(5.0);
  }
  fn render(&self, render: &mut cb_core::Render) {
    let center = Point::new(15.0, 22.0);
    render.fill(&kurbo::Circle::new(center + (0.0, -1.0), 2.0), self.spec.primary);

    for radius in [6.0, 10.0] {
      render.stroke(
        &kurbo::Arc::new(
          center,
          Vec2::splat(radius),
          -45.0_f64.to_radians(),
          -90.0_f64.to_radians(),
          0.0,
        ),
        self.spec.primary,
      );
    }

    if let Some(net) = &self.network {
      render.draw(net);
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn foo() {
    let waker = Arc::new(Waker::new());
    setup(&waker);
    panic!();
  }
}
