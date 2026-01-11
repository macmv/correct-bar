use std::sync::{Arc, atomic::AtomicBool};

use cb_bar::{Module, TextLayout};
use cb_core::{Color, Waker};
use dbus::{
  blocking::stdintf::org_freedesktop_dbus::Properties, message::MatchRule, strings::Interface,
};
use parking_lot::Mutex;

use crate::{Dirty, UpdateGroup};

pub struct Player {
  pub primary:   Color,
  pub secondary: Color,
}
struct PlayerModule {
  spec: Player,

  dirty: Dirty,
  song:  Option<TextLayout>,
}

impl From<Player> for Box<dyn cb_bar::Module> {
  fn from(spec: Player) -> Self {
    Box::new(PlayerModule { spec, dirty: UPDATERS.lock().add(), song: None })
  }
}

static STATE: Mutex<PlayerState> = Mutex::new(PlayerState { song: None });
static UPDATERS: Mutex<UpdateGroup> = Mutex::new(UpdateGroup::new());

struct PlayerState {
  song: Option<String>,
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

      let mut rule = MatchRule::new_signal("org.freedesktop.NetworkManager", "StateChanged");
      rule.path = Some("/org/freedesktop/NetworkManager".into());
      rule.sender = Some("org.freedesktop.NetworkManager".into());
      rule.interface = Some(Interface::from_slice("org.freedesktop.NetworkManager").unwrap());

      let primary_connection: dbus::Path =
        nm.get("org.freedesktop.NetworkManager", "PrimaryConnection").unwrap();

      let primary = conn.with_proxy("org.freedesktop.NetworkManager", primary_connection, timeout);

      let network: Option<String> =
        primary.get("org.freedesktop.NetworkManager.Connection.Active", "Id").ok();

      STATE.lock().song = network;
      UPDATERS.lock().mark_dirty();
      waker.wake();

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

          let song: Option<String> =
            primary.get("org.freedesktop.NetworkManager.Connection.Active", "Id").ok();

          {
            let mut state = STATE.lock();
            state.song = song;
          }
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

impl Module for PlayerModule {
  fn updater(&self) -> cb_bar::Updater<'_> { cb_bar::Updater::Atomic(self.dirty.get()) }

  fn layout(&mut self, layout: &mut cb_bar::Layout) {
    setup(layout.waker);
    self.dirty.clear();

    layout.pad(30.0);

    {
      let state = STATE.lock();
      if let Some(net) = &state.song {
        self.song = Some(layout.layout_text(net, self.spec.primary));
      } else {
        self.song = None;
      }
    }

    layout.pad(5.0);
  }
  fn render(&self, render: &mut cb_core::Render) {
    if let Some(net) = &self.song {
      render.draw(net);
    }
  }
}
