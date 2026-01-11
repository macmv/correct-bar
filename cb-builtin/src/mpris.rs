use std::{
  collections::HashMap,
  sync::{Arc, atomic::AtomicBool},
};

use cb_bar::{Module, TextLayout};
use cb_core::{Color, Waker};
use dbus::{
  self, arg::RefArg, blocking::stdintf::org_freedesktop_dbus::Properties, message::MatchRule,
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

static STATE: Mutex<PlayerState> = Mutex::new(PlayerState { playing: false, song: None });
static UPDATERS: Mutex<UpdateGroup> = Mutex::new(UpdateGroup::new());

struct PlayerState {
  playing: bool,
  song:    Option<String>,
}

fn setup(waker: &Arc<Waker>) {
  static SETUP: AtomicBool = AtomicBool::new(false);

  if !SETUP.swap(true, std::sync::atomic::Ordering::SeqCst) {
    let waker = waker.clone();
    std::thread::spawn(move || {
      use dbus::blocking::{Connection, Proxy};

      let timeout = std::time::Duration::from_secs(5);

      // TODO: Add a selector or something?
      let path = "org.mpris.MediaPlayer2.firefox.instance_1_15";

      let conn = Connection::new_session().unwrap();
      let player = Proxy::new(path, "/org/mpris/MediaPlayer2", timeout, &conn);

      let status: String = player.get("org.mpris.MediaPlayer2.Player", "PlaybackStatus").unwrap();
      let meta: HashMap<String, dbus::arg::Variant<Box<dyn dbus::arg::RefArg>>> =
        player.get("org.mpris.MediaPlayer2.Player", "Metadata").unwrap();

      {
        let mut state = STATE.lock();
        state.playing = status == "Playing";
        state.song = meta.get("xesam:title").and_then(|v| v.as_str()).map(|v| v.to_owned());
      }
      UPDATERS.lock().mark_dirty();
      waker.wake();

      let mut rule = MatchRule::new();
      rule.msg_type = Some(dbus::MessageType::Signal);
      rule.interface = Some("org.freedesktop.DBus.Properties".into());
      rule.member = Some("PropertiesChanged".into());
      rule.path = Some("/org/mpris/MediaPlayer2".into());

      conn
        .add_match(rule, move |_: (), conn, _msg| {
          let player = Proxy::new(path, "/org/mpris/MediaPlayer2", timeout, conn);

          let status: String =
            player.get("org.mpris.MediaPlayer2.Player", "PlaybackStatus").unwrap();
          let meta: HashMap<String, dbus::arg::Variant<Box<dyn dbus::arg::RefArg>>> =
            player.get("org.mpris.MediaPlayer2.Player", "Metadata").unwrap();

          {
            let mut state = STATE.lock();
            state.playing = status == "Playing";
            state.song = meta.get("xesam:title").and_then(|v| v.as_str()).map(|v| v.to_owned());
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
        if state.playing {
          self.song = Some(layout.layout_text(net, self.spec.primary));
        } else {
          self.song = Some(layout.layout_text(net, self.spec.secondary));
        }
      } else {
        self.song = None;
      }
    }

    layout.pad(5.0);
  }
  fn render(&self, render: &mut cb_core::Render) {
    if let Some(song) = &self.song {
      render.draw(song);
    }
  }
}
