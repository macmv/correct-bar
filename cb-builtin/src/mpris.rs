use std::{
  collections::HashMap,
  sync::{Arc, atomic::AtomicBool},
};

use cb_bar::{Module, TextLayout};
use cb_core::{Color, Waker};
use dbus::{
  self,
  arg::RefArg,
  blocking::{Connection, Proxy, stdintf::org_freedesktop_dbus::Properties},
  message::MatchRule,
};
use kurbo::{BezPath, Vec2};
use parking_lot::Mutex;

use crate::{Dirty, UpdateGroup};

pub struct Player {
  pub primary:   Color,
  pub secondary: Color,
}
struct PlayerModule {
  spec: Player,

  dirty:   Dirty,
  playing: bool,
  song:    Option<TextLayout>,
}

impl From<Player> for Box<dyn cb_bar::Module> {
  fn from(spec: Player) -> Self {
    Box::new(PlayerModule { spec, dirty: UPDATERS.lock().add(), playing: false, song: None })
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
      let timeout = std::time::Duration::from_secs(5);

      // TODO: Add a selector or something?
      let path = "org.mpris.MediaPlayer2.firefox.instance_1_15";

      let conn = Connection::new_session().unwrap();
      STATE.lock().update_from(path, &conn);
      UPDATERS.lock().mark_dirty();
      waker.wake();

      let mut rule = MatchRule::new();
      rule.msg_type = Some(dbus::MessageType::Signal);
      rule.interface = Some("org.freedesktop.DBus.Properties".into());
      rule.member = Some("PropertiesChanged".into());
      rule.path = Some("/org/mpris/MediaPlayer2".into());

      conn
        .add_match(rule, move |_: (), conn, _msg| {
          STATE.lock().update_from(path, conn);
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

impl PlayerState {
  fn update_from(&mut self, path: &str, conn: &Connection) {
    let player =
      Proxy::new(path, "/org/mpris/MediaPlayer2", std::time::Duration::from_secs(5), conn);

    let status: String = player.get("org.mpris.MediaPlayer2.Player", "PlaybackStatus").unwrap();
    let meta: HashMap<String, dbus::arg::Variant<Box<dyn dbus::arg::RefArg>>> =
      player.get("org.mpris.MediaPlayer2.Player", "Metadata").unwrap();

    self.playing = status == "Playing";
    self.song = meta.get("xesam:title").and_then(|v| v.as_str()).map(|v| v.to_owned());
  }
}

impl Module for PlayerModule {
  fn updater(&self) -> cb_bar::Updater<'_> { cb_bar::Updater::Atomic(self.dirty.get()) }

  fn layout(&mut self, layout: &mut cb_bar::Layout) {
    setup(layout.waker);
    self.dirty.clear();

    layout.pad(55.0);

    {
      let state = STATE.lock();
      self.playing = state.playing;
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
    let height = 7.0;

    render.stroke(
      &simple_round(
        &(kurbo::Triangle::new((0.0, 0.0), (10.0, height), (10.0, -height)) + Vec2::new(5.0, 16.0)),
        0.1,
      ),
      self.spec.primary,
    );
    render.stroke(
      &simple_round(
        &(kurbo::Triangle::new((0.0, 0.0), (-10.0, -height), (-10.0, height))
          + Vec2::new(50.0, 16.0)),
        0.1,
      ),
      self.spec.primary,
    );

    if self.playing {
      render
        .stroke(&kurbo::Line::new((25.0, 16.0 - height), (25.0, 16.0 + height)), self.spec.primary);
      render
        .stroke(&kurbo::Line::new((30.0, 16.0 - height), (30.0, 16.0 + height)), self.spec.primary);
    } else {
      render.stroke(
        &simple_round(
          &(kurbo::Triangle::new((0.0, 0.0), (-10.0, -height), (-10.0, height))
            + Vec2::new(33.0, 16.0)),
          0.1,
        ),
        self.spec.primary,
      );
    }

    if let Some(song) = &self.song {
      render.draw(song);
    }
  }
}

// This is a really dumb way of rounding a triangle, but it's way simpler than
// rounded caps.
fn simple_round(triangle: &kurbo::Triangle, roundness: f64) -> BezPath {
  let mut path = BezPath::new();
  path.move_to(triangle.b.lerp(triangle.a, roundness));
  path.quad_to(triangle.b, triangle.b.lerp(triangle.c, roundness));
  path.line_to(triangle.c.lerp(triangle.b, roundness));
  path.quad_to(triangle.c, triangle.c.lerp(triangle.a, roundness));
  path.line_to(triangle.a.lerp(triangle.c, roundness));
  path.quad_to(triangle.a, triangle.a.lerp(triangle.b, roundness));
  path.line_to(triangle.b.lerp(triangle.a, roundness));
  path
}
