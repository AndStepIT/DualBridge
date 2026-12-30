use clap::Parser;
use ds_bridge::{start_bridge, BridgeConfig};
use std::time::Duration;

#[derive(Parser)]
#[command(
    name = "dsbridge",
    about = "DualSense BT → виртуальный USB DualSense (USB/IP)"
)]
struct Args {
    #[arg(long, default_value = "127.0.0.1:3240")]
    listen: String,
    #[arg(long)]
    attach: bool,
    #[arg(long, default_value_t = 2.0)]
    gain: f32,
    #[arg(long)]
    no_restore_audio: bool,
    #[arg(long)]
    no_hide_bt: bool,
    /// Эмулировать HD-вибрацию по звуку Windows или выбранной игры
    #[arg(long)]
    audio_haptics: bool,
    /// Шаги и короткие удары, % (0 — только бас)
    #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u8).range(0..=200))]
    impact_strength: u8,
    /// Передавать обычную вибрацию напрямую, приостанавливая звук
    #[arg(long)]
    prefer_rumble: bool,
    /// Сила обычной вибрации при смешивании со звуком, %
    #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u8).range(50..=200))]
    rumble_strength: u8,
    /// Ограничить эмуляцию звуком игры (полный путь к EXE)
    #[arg(long, requires = "audio_haptics")]
    audio_app: Option<std::path::PathBuf>,
}

fn main() -> anyhow::Result<()> {
    if ds_bridge::run_guard_if_requested() {
        return Ok(());
    }
    let args = Args::parse();
    let handle = start_bridge(BridgeConfig {
        listen_addr: args.listen,
        gain: args.gain,
        auto_attach: args.attach,
        restore_audio: !args.no_restore_audio,
        hide_bt: !args.no_hide_bt,
        audio_haptics: args.audio_haptics,
        impact_strength: args.impact_strength,
        mix_rumble: !args.prefer_rumble,
        rumble_strength: args.rumble_strength,
        audio_app: args.audio_app,
    });
    let mut last_status = String::new();
    let mut last_hide_status = None;
    loop {
        let snap = handle.snapshot();
        if snap.status_text != last_status {
            eprintln!("[bridge] {}", snap.status_text);
            last_status = snap.status_text;
        }
        if let Some(status) = snap.hide_status {
            if last_hide_status.as_ref() != Some(&status) {
                eprintln!("[HidHide] {status:?}");
                last_hide_status = Some(status);
            }
        }
        if args.audio_haptics && snap.bt_connected {
            eprintln!(
                "[audio] {:?} native={} L={:.2} R={:.2} packets={} rumble={} mixed={} error={:?}",
                snap.audio_status,
                snap.native_active,
                snap.level_l,
                snap.level_r,
                snap.haptic_packets,
                snap.game_rumble,
                snap.mixed,
                snap.last_error
            );
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}
