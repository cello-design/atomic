//! Pack the PNG sizes rendered by Atomic itself without decoding or resampling.
use std::{fs, io, path::Path};
pub fn package(root: &Path) -> io::Result<()> {
    let sizes = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256];
    let mut ico = vec![0, 0, 1, 0, sizes.len() as u8, 0];
    let mut payload = Vec::new();
    for px in sizes {
        let png = fs::read(root.join(format!("win-{px}.png")))?;
        let offset = 6 + sizes.len() * 16 + payload.len();
        ico.extend([px as u8, px as u8, 0, 0, 1, 0, 32, 0]);
        ico.extend((png.len() as u32).to_le_bytes());
        ico.extend((offset as u32).to_le_bytes());
        payload.extend(png);
    }
    ico.extend(payload);
    fs::write(root.join("Atomic.ico"), ico)?;
    let mut icns = b"icns\0\0\0\0".to_vec();
    for (kind, px) in [
        ("icp4", 16),
        ("icp5", 32),
        ("icp6", 64),
        ("ic07", 128),
        ("ic08", 256),
        ("ic09", 512),
        ("ic10", 1024),
        ("ic11", 32),
        ("ic12", 64),
        ("ic13", 256),
        ("ic14", 512),
    ] {
        let png = fs::read(root.join(format!("mac-{px}.png")))?;
        icns.extend(kind.as_bytes());
        icns.extend((png.len() as u32 + 8).to_be_bytes());
        icns.extend(png);
    }
    let size = (icns.len() as u32).to_be_bytes();
    icns[4..8].copy_from_slice(&size);
    fs::write(root.join("Atomic.icns"), icns)
}

#[cfg(not(test))]
fn main() -> io::Result<()> {
    package(Path::new("out/icon-build"))
}
