use std::{
  cell::Cell,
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

  dirty:        Dirty,
  render_dirty: Cell<bool>,

  playing: bool,
  song:    Option<TextLayout>,
  hover:   Option<Hover>,
}

impl From<Player> for Box<dyn cb_bar::Module> {
  fn from(spec: Player) -> Self {
    Box::new(PlayerModule {
      spec,
      dirty: UPDATERS.lock().add(),
      render_dirty: Cell::new(false),
      playing: false,
      song: None,
      hover: None,
    })
  }
}

static STATE: Mutex<PlayerState> =
  Mutex::new(PlayerState { path: String::new(), playing: false, song: None });
static UPDATERS: Mutex<UpdateGroup> = Mutex::new(UpdateGroup::new());

struct PlayerState {
  path: String,

  playing: bool,
  song:    Option<String>,
}

fn setup(waker: &Arc<Waker>) {
  static SETUP: AtomicBool = AtomicBool::new(false);

  if !SETUP.swap(true, std::sync::atomic::Ordering::SeqCst) {
    let waker = waker.clone();
    std::thread::spawn(move || {
      let timeout = std::time::Duration::from_secs(5);

      let conn = Connection::new_session().unwrap();

      STATE.lock().update_from(&conn);
      UPDATERS.lock().mark_dirty();
      waker.wake();

      let mut rule = MatchRule::new();
      rule.msg_type = Some(dbus::MessageType::Signal);
      rule.interface = Some("org.freedesktop.DBus.Properties".into());
      rule.member = Some("PropertiesChanged".into());
      rule.path = Some("/org/mpris/MediaPlayer2".into());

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

impl PlayerState {
  pub fn prev(&self) {
    let conn = Connection::new_session().unwrap();
    let player =
      Proxy::new(&self.path, "/org/mpris/MediaPlayer2", std::time::Duration::from_secs(5), &conn);
    let _: () = player.method_call("org.mpris.MediaPlayer2.Player", "Previous", ()).unwrap();
  }
  pub fn play_pause(&self) {
    let conn = Connection::new_session().unwrap();
    let player =
      Proxy::new(&self.path, "/org/mpris/MediaPlayer2", std::time::Duration::from_secs(5), &conn);
    let _: () = player.method_call("org.mpris.MediaPlayer2.Player", "PlayPause", ()).unwrap();
  }
  pub fn next(&self) {
    let conn = Connection::new_session().unwrap();
    let player =
      Proxy::new(&self.path, "/org/mpris/MediaPlayer2", std::time::Duration::from_secs(5), &conn);
    let _: () = player.method_call("org.mpris.MediaPlayer2.Player", "Next", ()).unwrap();
  }

  fn update_from(&mut self, conn: &Connection) {
    let timeout = std::time::Duration::from_secs(5);

    if self.path.is_empty() {
      let (names,): (Vec<String>,) = conn
        .with_proxy("org.freedesktop.DBus", "/org/freedesktop/DBus", timeout)
        .method_call("org.freedesktop.DBus", "ListNames", ())
        .unwrap();

      let Some(path) = names.into_iter().find(|n| n.starts_with("org.mpris.MediaPlayer2")) else {
        return;
      };
      eprintln!("connected to media player at {path}");
      self.path = path;
    }

    let player = Proxy::new(&self.path, "/org/mpris/MediaPlayer2", timeout, conn);

    let Some(status): Option<String> =
      player.get("org.mpris.MediaPlayer2.Player", "PlaybackStatus").ok()
    else {
      eprintln!("unable to get playback status, resetting active player");
      self.path.clear();
      return;
    };
    let meta: HashMap<String, dbus::arg::Variant<Box<dyn dbus::arg::RefArg>>> =
      player.get("org.mpris.MediaPlayer2.Player", "Metadata").unwrap();

    self.playing = status == "Playing";
    self.song = meta.get("xesam:title").and_then(|v| v.as_str()).map(|v| v.to_owned());
  }
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum Hover {
  Prev,
  PlayPause,
  Next,
}

impl Module for PlayerModule {
  fn updater(&self) -> cb_bar::Updater<'_> {
    if self.render_dirty.get() {
      cb_bar::Updater::Animation
    } else {
      cb_bar::Updater::Atomic(self.dirty.get())
    }
  }

  fn on_mouse(&mut self, cursor: kurbo::Point) {
    if cursor.x < 20.0 {
      self.hover = Some(Hover::Prev);
    } else if cursor.x < 35.0 {
      self.hover = Some(Hover::PlayPause);
    } else if cursor.x < 50.0 {
      self.hover = Some(Hover::Next);
    } else {
      self.hover = None;
    }
    self.render_dirty.set(true);
  }

  fn on_hover(&mut self, hover: bool) {
    if !hover {
      self.hover = None;
      self.render_dirty.set(true);
    }
  }

  fn on_click(&mut self, cursor: kurbo::Point) {
    self.on_mouse(cursor);
    match self.hover {
      Some(Hover::Prev) => STATE.lock().prev(),
      Some(Hover::PlayPause) => STATE.lock().play_pause(),
      Some(Hover::Next) => STATE.lock().next(),
      None => {}
    }
  }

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
    self.render_dirty.set(false);

    let height = 7.0;

    render.stroke(
      &simple_round(
        &(kurbo::Triangle::new((0.0, 0.0), (10.0, height), (10.0, -height)) + Vec2::new(5.0, 16.0)),
        0.1,
      ),
      if self.hover == Some(Hover::Prev) { self.spec.secondary } else { self.spec.primary },
    );
    render.stroke(
      &simple_round(
        &(kurbo::Triangle::new((0.0, 0.0), (-10.0, -height), (-10.0, height))
          + Vec2::new(50.0, 16.0)),
        0.1,
      ),
      if self.hover == Some(Hover::Next) { self.spec.secondary } else { self.spec.primary },
    );

    if self.playing {
      render.stroke(
        &kurbo::Line::new((25.0, 16.0 - height), (25.0, 16.0 + height)),
        if self.hover == Some(Hover::PlayPause) { self.spec.secondary } else { self.spec.primary },
      );
      render.stroke(
        &kurbo::Line::new((30.0, 16.0 - height), (30.0, 16.0 + height)),
        if self.hover == Some(Hover::PlayPause) { self.spec.secondary } else { self.spec.primary },
      );
    } else {
      render.stroke(
        &simple_round(
          &(kurbo::Triangle::new((0.0, 0.0), (-10.0, -height), (-10.0, height))
            + Vec2::new(33.0, 16.0)),
          0.1,
        ),
        if self.hover == Some(Hover::PlayPause) { self.spec.secondary } else { self.spec.primary },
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
