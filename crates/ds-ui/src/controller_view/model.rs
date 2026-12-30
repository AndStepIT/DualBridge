//! Offline-packed mesh and original UV maps. See assets/controller/CREDITS.md.
//! All data is local, decoded once and released after the GPU upload.
use flate2::read::ZlibDecoder;
use std::io::Read;

const PACKED: &[u8] = include_bytes!("../../assets/controller/mesh.z");
pub const STRIDE: usize = 24;
pub const MAP_SIZE: i32 = 1024;
pub const MAPS: i32 = 5;

pub struct Mesh {
    payload: Vec<u8>,
    split: usize,
    pub opaque: i32,
    pub count: i32,
}

impl Mesh {
    pub fn load() -> Result<Self, String> {
        let mut payload = Vec::with_capacity(2_200_000);
        ZlibDecoder::new(PACKED)
            .read_to_end(&mut payload)
            .map_err(|e| e.to_string())?;
        if payload.len() < 12 {
            return Err("Отсутствует заголовок 3D-модели".into());
        }
        let word = |i: usize| u32::from_le_bytes(payload[i..i + 4].try_into().unwrap()) as usize;
        let vertices = word(0);
        let opaque = word(4);
        let count = word(8);
        let split = 12 + vertices * STRIDE;
        if vertices > 65536
            || split + count * 2 != payload.len()
            || opaque > count
            || count % 3 != 0
            || opaque % 3 != 0
            || payload[split..]
                .as_chunks::<2>()
                .0
                .iter()
                .any(|&b| u16::from_le_bytes(b) as usize >= vertices)
        {
            return Err("Повреждён файл 3D-модели".into());
        }
        Ok(Self {
            payload,
            split,
            opaque: opaque as i32,
            count: count as i32,
        })
    }

    pub fn vertices(&self) -> &[u8] {
        &self.payload[12..self.split]
    }
    pub fn indices(&self) -> &[u8] {
        &self.payload[self.split..]
    }
}

fn png(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    if img.width() != MAP_SIZE as u32 || img.height() != MAP_SIZE as u32 {
        return Err("Неверный размер карты материала".into());
    }
    Ok(img.into_rgba8().into_raw())
}

// Two albedos and three sets of tangent-space normals, roughness and
// fine grain. Reconstruct normal Z in the shader to save three GPU layers.
pub fn textures() -> Result<Vec<u8>, String> {
    macro_rules! map {
        ($name:literal) => {
            &include_bytes!(concat!("../../assets/controller/", $name, ".png"))[..]
        };
    }
    let mut pixels = Vec::with_capacity((MAP_SIZE * MAP_SIZE * MAPS * 4) as usize);
    pixels.extend(png(map!("shell"))?);
    pixels.extend(png(map!("controls"))?);
    // Store grain in UV space so it stays on the surface as the model
    // rotates. Hardware mip filtering removes it at small sizes.
    let mut noise = 0x9e3779b9_u32;
    // Decode one pair at a time to keep peak CPU memory bounded.
    for (normal, rough) in [
        (map!("shell-n"), map!("shell-mr")),
        (map!("controls-n"), map!("controls-mr")),
        (map!("rear-n"), map!("rear-mr")),
    ] {
        let normal = png(normal)?;
        let rough = png(rough)?;
        for (n, m) in normal
            .as_chunks::<4>()
            .0
            .iter()
            .zip(rough.as_chunks::<4>().0)
        {
            noise ^= noise << 13;
            noise ^= noise >> 17;
            noise ^= noise << 5;
            pixels.extend_from_slice(&[n[0], n[1], m[1], noise as u8]);
        }
    }
    Ok(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller_view::{Part, COUNT};
    #[test]
    fn packed_mesh_has_valid_materials_and_both_key_layers() {
        let mesh = Mesh::load().unwrap();
        let mut joints = [false; COUNT];
        let mut caps = [false; COUNT];
        for v in mesh.vertices().as_chunks::<STRIDE>().0 {
            let id = v[20] as usize;
            joints[id] = true;
            caps[id] |= v[23] != 0;
            assert!(v[22] <= 2 && (3..=29).contains(&v[21]));
            let norm = v[8..11]
                .iter()
                .map(|b| (*b as i8 as f32 / 127.).powi(2))
                .sum::<f32>();
            assert!((norm - 1.).abs() < 0.03);
        }
        assert!(joints[..Part::Finger1 as usize].iter().all(|v| *v));
        assert!(caps[Part::Triangle as usize..=Part::Left as usize]
            .iter()
            .all(|v| *v));
        for (i, &pair) in mesh.indices().as_chunks::<2>().0.iter().enumerate() {
            let ix = u16::from_le_bytes(pair) as usize;
            assert_eq!(
                mesh.vertices()[ix * STRIDE + 23] != 0,
                i >= mesh.opaque as usize
            );
        }
        assert!(mesh.count / 3 <= 112_000);
    }
    #[test]
    fn complete_texture_array() {
        assert_eq!(
            textures().unwrap().len(),
            (MAPS * MAP_SIZE * MAP_SIZE * 4) as usize
        );
    }
}
