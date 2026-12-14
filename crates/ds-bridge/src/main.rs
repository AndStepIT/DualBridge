use clap::Parser;
use ds_bridge::{start_bridge, BridgeConfig};
use std::time::Duration;

#[derive(Parser)]
#[command(name = "dsbridge", about = "DualSense BT → виртуальный USB DualSense (USB/IP)")]
struct Args {
    #[arg(long, default_value = "127.0.0.1:3240")]
    listen: String,
    #[arg(long)]
    attach: bool,
    #[arg(long, default_value_t = 2.0)]
    gain: f32,
    #[arg(long)]
    no_restore_audio: bool,
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let handle = start_bridge(BridgeConfig {
        listen_addr: args.listen,
        gain: args.gain,
        auto_attach: args.attach,
        restore_audio: !args.no_restore_audio,
    });
    let mut last_status = String::new();
    loop {
        let snap = handle.snapshot();
        if snap.status_text != last_status {
            eprintln!("[bridge] {}", snap.status_text);
            last_status = snap.status_text;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}
