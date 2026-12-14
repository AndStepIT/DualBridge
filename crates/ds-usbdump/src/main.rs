//! Снимает дескрипторы USB-устройства Sony DualSense (эталон для виртуального устройства).
use anyhow::{anyhow, Result};
use nusb::MaybeFuture;
use std::fmt::Write as _;

fn hex(b: &[u8]) -> String {
    let mut s = String::new();
    for (i, x) in b.iter().enumerate() {
        if i % 16 == 0 && i != 0 {
            s.push('\n');
        }
        write!(s, "0x{x:02X}, ").unwrap();
    }
    s
}

fn main() -> Result<()> {
    let out_dir = std::env::args().nth(1).unwrap_or_else(|| "captures".into());
    std::fs::create_dir_all(&out_dir)?;
    let mut found = false;
    for info in nusb::list_devices().wait()? {
        if info.vendor_id() != 0x054C {
            continue;
        }
        println!(
            "найден {:04X}:{:04X} {:?} / {:?} serial={:?}",
            info.vendor_id(),
            info.product_id(),
            info.manufacturer_string(),
            info.product_string(),
            info.serial_number()
        );
        let dev = info.open().wait().map_err(|e| anyhow!("open: {e}"))?;
        let dd = dev.device_descriptor();
        println!("device descriptor: {:02X?}", dd.as_bytes());
        std::fs::write(format!("{out_dir}/device.bin"), dd.as_bytes())?;
        std::fs::write(format!("{out_dir}/device.rs.txt"), hex(dd.as_bytes()))?;
        for (n, cfg) in dev.configurations().enumerate() {
            let b = cfg.as_bytes();
            println!("configuration #{n}: {} байт", b.len());
            std::fs::write(format!("{out_dir}/config{n}.bin"), b)?;
            std::fs::write(format!("{out_dir}/config{n}.rs.txt"), hex(b))?;
            for d in cfg.descriptors() {
                let b = d.as_bytes();
                println!("  type=0x{:02X} len={:3}  {:02X?}", d.descriptor_type(), b.len(), b);
            }
        }
        found = true;
    }
    if !found {
        return Err(anyhow!("DualSense (VID 054C) по USB не найден"));
    }
    Ok(())
}
