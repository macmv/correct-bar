//! Reads `/sys/devices/system/cpu/cpu*/cpufreq` to get the current cpu
//! frequency.

use std::{fs, time::Duration};

use cb_bar::{Layout, Module, TextLayout, Updater};
use cb_core::{Color, Render, Text};

/// Returns the average current frequency of all cpus, in GHz.
fn read_ghz() -> Option<f64> {
  let mut total_khz = 0.0;
  let mut count = 0;

  for entry in fs::read_dir("/sys/devices/system/cpu").ok()? {
    let path = entry.ok()?.path();
    let name = path.file_name()?.to_str()?;
    let is_cpu = name.strip_prefix("cpu").is_some_and(|n| n.parse::<u32>().is_ok());
    if !is_cpu {
      continue;
    }

    if let Ok(s) = fs::read_to_string(path.join("cpufreq/scaling_cur_freq")) {
      if let Ok(khz) = s.trim().parse::<f64>() {
        total_khz += khz;
        count += 1;
      }
    }
  }

  if count == 0 { None } else { Some(total_khz / count as f64 / 1_000_000.0) }
}

#[derive(Clone)]
pub struct CpuFreq {
  pub primary:   Color,
  pub secondary: Color,
}
struct CpuFreqModule {
  spec: CpuFreq,
  text: Option<TextLayout>,
}

impl From<CpuFreq> for Box<dyn Module> {
  fn from(spec: CpuFreq) -> Self { Box::new(CpuFreqModule { spec, text: None }) }
}

impl Module for CpuFreqModule {
  fn updater(&self) -> Updater<'_> { Updater::Every(Duration::from_secs(1)) }
  fn layout(&mut self, layout: &mut Layout) {
    layout.pad(5.0);

    self.text = read_ghz().map(|ghz| {
      let mut text = Text::new();
      text.push(&format!("{ghz:.2}"), self.spec.primary);
      text.push("GHz", self.spec.secondary);

      layout.layout_text(text, self.spec.primary)
    });

    layout.pad(5.0);
  }

  fn render(&self, render: &mut Render) {
    if let Some(text) = &self.text {
      render.draw(text);
    }
  }
}
