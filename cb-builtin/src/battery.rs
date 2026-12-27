//! Reads `/sys/class/power_supply` to get the charge of every battery, including
//! the batteries in wireless peripherals.

use std::{fs, path::Path, time::Duration};

use cb_bar::{Layout, Module, TextLayout, Updater};
use cb_core::{Color, Render, Text, oklch};
use kurbo::Rect;

/// Below this percentage, a discharging battery is drawn in red.
const LOW_PERCENT: u32 = 15;

struct Reading {
  name:     String,
  serial:   Option<String>,
  /// True for the battery powering this machine, false for peripherals.
  system:   bool,
  percent:  u32,
  charging: bool,
}

fn read_battery(path: &Path) -> Option<Reading> {
  let attr = |name| fs::read_to_string(path.join(name)).ok().map(|s| s.trim().to_string());

  if attr("type")? != "Battery" {
    return None;
  }

  // Disconnected peripherals stick around with `online` set to 0. System
  // batteries don't have this file.
  if attr("online").as_deref() == Some("0") {
    return None;
  }

  Some(Reading {
    name:     path.file_name()?.to_str()?.to_string(),
    serial:   attr("serial_number").filter(|s| !s.is_empty()),
    system:   attr("scope").as_deref() != Some("Device"),
    percent:  attr("capacity")?.parse().ok()?,
    charging: attr("status").as_deref() == Some("Charging"),
  })
}

/// Returns all connected batteries, with system batteries first.
fn read_batteries() -> Vec<Reading> {
  let Ok(entries) = fs::read_dir("/sys/class/power_supply") else { return vec![] };

  let mut batteries: Vec<_> =
    entries.filter_map(|entry| read_battery(&entry.ok()?.path())).collect();
  batteries.sort_by(|a, b| b.system.cmp(&a.system).then_with(|| a.name.cmp(&b.name)));

  // A device can show up more than once, so only keep the first of each serial.
  let mut seen = vec![];
  batteries.retain(|b| match &b.serial {
    Some(serial) if seen.contains(serial) => false,
    Some(serial) => {
      seen.push(serial.clone());
      true
    }
    None => true,
  });

  batteries
}

#[derive(Clone)]
pub struct Battery {
  pub primary:   Color,
  pub secondary: Color,
}
struct BatteryModule {
  spec:  Battery,
  icons: Vec<Icon>,
}

struct Icon {
  x:       f64,
  percent: u32,
  color:   Color,
  text:    TextLayout,
}

impl From<Battery> for Box<dyn Module> {
  fn from(spec: Battery) -> Self { Box::new(BatteryModule { spec, icons: vec![] }) }
}

impl Module for BatteryModule {
  fn updater(&self) -> Updater<'_> { Updater::Every(Duration::from_secs(5)) }

  fn layout(&mut self, layout: &mut Layout) {
    self.icons.clear();

    for battery in read_batteries() {
      layout.pad(5.0);

      // Reserve space for the icon, which is drawn in `render`.
      let x = layout.width();
      layout.pad(14.0);

      let color = if !battery.charging && battery.percent <= LOW_PERCENT {
        oklch(0.65, 0.22, 25.0)
      } else {
        self.spec.primary
      };

      let mut text = Text::new();
      text.push(&battery.percent.to_string(), color);
      text.push(if battery.charging { "%+" } else { "%" }, self.spec.secondary);
      let text = layout.layout_text(text, color);

      self.icons.push(Icon { x, percent: battery.percent, color, text });

      layout.pad(5.0);
    }
  }

  fn render(&self, render: &mut Render) {
    for icon in &self.icons {
      let body = Rect::new(icon.x + 1.0, 11.0, icon.x + 9.0, 24.0);
      let cap = Rect::new(icon.x + 3.0, 9.0, icon.x + 7.0, 11.0);

      let height = (body.height() - 3.0) * f64::from(icon.percent.min(100)) / 100.0;
      let level = Rect::new(body.x0 + 1.5, body.y1 - 1.5 - height, body.x1 - 1.5, body.y1 - 1.5);

      render.stroke_with_width(&body, self.spec.secondary, 1.5);
      render.fill(&cap, self.spec.secondary);
      render.fill(&level, icon.color);

      render.draw(&icon.text);
    }
  }
}
