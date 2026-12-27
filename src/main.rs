use cb_core::{oklch, Color};
use log::LevelFilter;

const GRAY: Color = Color::new([0.5, 0.0, 0.0, 1.0]);

fn main() {
  fern::Dispatch::new()
    .format(|out, message, record| {
      out.finish(format_args!(
        "{time} [{level}] {module} {message}",
        time = chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
        level = match record.level() {
          log::Level::Error => "\x1b[31mERROR\x1b[0m",
          log::Level::Warn => "\x1b[33mWARN\x1b[0m",
          log::Level::Info => "\x1b[32mINFO\x1b[0m",
          log::Level::Debug => "\x1b[34mDEBUG\x1b[0m",
          log::Level::Trace => "\x1b[35mTRACE\x1b[0m",
        },
        module = record.target(),
      ))
    })
    .level(LevelFilter::Debug)
    .level_for("naga", LevelFilter::Warn)
    .level_for("wgpu_core", LevelFilter::Warn)
    .level_for("wgpu_hal", LevelFilter::Warn)
    .level_for("sctk", LevelFilter::Warn)
    .level_for("vello", LevelFilter::Warn)
    .chain(std::io::stdout())
    .apply()
    .unwrap();

  cb_bar::run(cb_bar::Config {
    make_bar: || cb_bar::Bar {
      left_modules:   vec![
        cb_builtin::Hypr { primary: oklch(0.7, 0.2, 310.0), secondary: GRAY }.into()
      ],
      center_modules: vec![
        cb_builtin::Player { primary: oklch(1.0, 0.0, 0.0), secondary: GRAY }.into()
      ],
      right_modules:  vec![
        cb_builtin::Bluetooth { primary: oklch(0.7, 0.19, 270.0), secondary: GRAY }.into(),
        cb_builtin::NetworkManager { primary: oklch(0.7, 0.18, 220.0), secondary: GRAY }.into(),
        cb_builtin::Pulse { primary: oklch(0.7, 0.2, 310.0), secondary: GRAY }.into(),
        cb_builtin::Temp { primary: oklch(0.7, 0.2, 70.0), secondary: GRAY }.into(),
        cb_builtin::CpuFreq { primary: oklch(0.85, 0.17, 100.0), secondary: GRAY }.into(),
        cb_builtin::Cpu { primary: oklch(0.7, 0.17, 20.0), secondary: GRAY }.into(),
        cb_builtin::Mem { primary: oklch(0.7, 0.19, 140.0), secondary: GRAY }.into(),
        cb_builtin::Battery { primary: oklch(0.75, 0.15, 180.0), secondary: GRAY }.into(),
        cb_builtin::Clock { primary: Color::WHITE, secondary: GRAY }.into(),
      ],
    },
  });
}
