//! Top-down terrain previews from the Java Edition Anvil region format.

use std::{
    collections::HashMap,
    fs::File,
    io::{BufReader, Cursor, Read, Seek, SeekFrom},
};

use fastnbt::Value;
use image::{DynamicImage, ImageFormat, Rgb, RgbImage};

use super::nbt::{self, Compound, Compression};
use crate::files::{fs, RelPath, Root};

const WIDTH: u32 = 256;
const HEIGHT: u32 = 160;
const SECTOR: u64 = 4096;

struct Region {
    file: BufReader<File>,
    locations: [u8; 4096],
    len: u64,
}

impl Region {
    fn open(root: &Root, world: &str, x: i32, z: i32) -> Option<Self> {
        let path = RelPath::parse(&format!("{world}/region/r.{x}.{z}.mca")).ok()?;
        let (file, metadata) = fs::open_file(root, &path).ok()?;
        let mut file = BufReader::new(file);
        let mut locations = [0; 4096];
        file.read_exact(&mut locations).ok()?;
        Some(Self {
            file,
            locations,
            len: metadata.len(),
        })
    }

    fn chunk(&mut self, root: &Root, world: &str, x: i32, z: i32) -> Option<Compound> {
        let index = (x.rem_euclid(32) + 32 * z.rem_euclid(32)) as usize * 4;
        let location: [u8; 4] = self.locations.get(index..index + 4)?.try_into().ok()?;
        let offset = u64::from(u32::from_be_bytes(location) >> 8) * SECTOR;
        let sectors = u64::from(location[3]);
        if offset < 2 * SECTOR || sectors == 0 || offset.checked_add(sectors * SECTOR)? > self.len {
            return None;
        }
        self.file.seek(SeekFrom::Start(offset)).ok()?;
        let mut header = [0; 5];
        self.file.read_exact(&mut header).ok()?;
        let length = u64::from(u32::from_be_bytes(header[..4].try_into().ok()?));
        if length == 0 || length + 4 > sectors * SECTOR {
            return None;
        }
        let external = header[4] & 128 != 0;
        let compression = match header[4] & 127 {
            1 => Compression::Gzip,
            2 => Compression::Zlib,
            3 => Compression::Raw,
            _ => return None,
        };
        if external {
            let path = RelPath::parse(&format!("{world}/region/c.{x}.{z}.mcc")).ok()?;
            let (file, metadata) = fs::open_file(root, &path).ok()?;
            if metadata.len() > 8 * 1024 * 1024 {
                return None;
            }
            nbt::decode(file, compression).map(|(_, data)| data)
        } else {
            nbt::decode(self.file.by_ref().take(length - 1), compression).map(|(_, data)| data)
        }
    }
}

struct Section<'a> {
    y: i32,
    palette: Vec<&'a str>,
    data: &'a [i64],
    padded: bool,
}

impl<'a> Section<'a> {
    fn from_nbt(value: &'a Value, padded: bool) -> Option<Self> {
        let section = nbt::compound(value)?;
        let y = nbt::integer(section.get("Y")?)?;
        let (palette, data) =
            if let Some(states) = section.get("block_states").and_then(nbt::compound) {
                (states.get("palette")?, states.get("data"))
            } else {
                (section.get("Palette")?, section.get("BlockStates"))
            };
        let Value::List(palette) = palette else {
            return None;
        };
        let palette = palette
            .iter()
            .map(|value| match nbt::compound(value)?.get("Name")? {
                Value::String(name) => Some(name.as_str()),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()?;
        let data = match data {
            Some(Value::LongArray(array)) => &array[..],
            None if palette.len() == 1 => &[],
            _ => return None,
        };
        Some(Self {
            y,
            palette,
            data,
            padded,
        })
    }

    fn block(&self, x: usize, y: usize, z: usize) -> Option<&str> {
        if self.palette.len() == 1 {
            return self.palette.first().copied();
        }
        let bits =
            (usize::BITS - self.palette.len().saturating_sub(1).leading_zeros()).max(4) as usize;
        let index = (y * 16 + z) * 16 + x;
        let value = if self.padded {
            let per_long = 64 / bits;
            (*self.data.get(index / per_long)? as u64) >> ((index % per_long) * bits)
        } else {
            let offset = index * bits;
            let word = offset / 64;
            let shift = offset % 64;
            let first = (*self.data.get(word)? as u64) >> shift;
            if shift + bits > 64 {
                first | ((*self.data.get(word + 1)? as u64) << (64 - shift))
            } else {
                first
            }
        };
        self.palette
            .get((value & ((1u64 << bits) - 1)) as usize)
            .copied()
    }
}

fn sections(chunk: &Compound) -> Vec<Section<'_>> {
    let level = chunk.get("Level").and_then(nbt::compound).unwrap_or(chunk);
    let list = level.get("sections").or_else(|| level.get("Sections"));
    let Some(Value::List(list)) = list else {
        return Vec::new();
    };
    let padded = chunk
        .get("DataVersion")
        .and_then(nbt::integer)
        .is_none_or(|v| v >= 2529);
    let mut sections: Vec<_> = list
        .iter()
        .filter_map(|v| Section::from_nbt(v, padded))
        .collect();
    sections.sort_unstable_by_key(|s| std::cmp::Reverse(s.y));
    sections
}

fn block_color(name: &str) -> Option<[u8; 3]> {
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    let rgb = match name {
        "air" | "cave_air" | "void_air" | "light" | "barrier" | "short_grass" | "tall_grass" => {
            return None
        }
        "water" | "bubble_column" | "kelp" | "kelp_plant" | "seagrass" | "tall_seagrass" => {
            [54, 105, 179]
        }
        "snow" | "snow_block" | "powder_snow" | "quartz_block" => [235, 242, 247],
        "ice" | "packed_ice" | "blue_ice" | "frosted_ice" => [133, 198, 229],
        "grass_block" | "moss_block" | "moss_carpet" => [107, 154, 68],
        "sand" | "sandstone" | "smooth_sandstone" | "end_stone" => [220, 207, 151],
        "red_sand" | "red_sandstone" | "terracotta" => [187, 111, 63],
        "lava" | "magma_block" => [237, 110, 30],
        "dirt" | "coarse_dirt" | "rooted_dirt" | "farmland" | "mud" => [131, 98, 68],
        "netherrack" | "nether_bricks" => [124, 54, 59],
        "deepslate" | "blackstone" | "obsidian" => [63, 63, 69],
        "stone" | "cobblestone" | "gravel" | "andesite" => [127, 124, 121],
        name if name.ends_with("_leaves") || name.ends_with("_sapling") => [57, 110, 52],
        name if name.ends_with("_log") || name.ends_with("_wood") || name.ends_with("_planks") => {
            [153, 114, 68]
        }
        name if name.ends_with("_wool") || name.ends_with("_concrete") => [183, 162, 140],
        _ => [139, 137, 132],
    };
    Some(rgb)
}

fn top(sections: &[Section<'_>], x: usize, z: usize) -> Option<Rgb<u8>> {
    for section in sections {
        if section.palette.len() == 1
            && section
                .palette
                .first()
                .is_none_or(|name| block_color(name).is_none())
        {
            continue;
        }
        for y in (0..16).rev() {
            if let Some(rgb) = section.block(x, y, z).and_then(block_color) {
                let height = section.y.saturating_mul(16).saturating_add(y as i32);
                let shade = (92 + height / 7).clamp(77, 120);
                return Some(Rgb(
                    rgb.map(|value| (i32::from(value) * shade / 100).min(255) as u8)
                ));
            }
        }
    }
    None
}

pub fn render(root: &Root, world: &str, x: i32, z: i32, span: i32) -> image::ImageResult<Vec<u8>> {
    let mut image = RgbImage::from_pixel(WIDTH, HEIGHT, Rgb([12, 21, 34]));
    let (left, top_z) = (x - span / 2, z - span * HEIGHT as i32 / (2 * WIDTH as i32));
    let right = left + span - 1;
    let bottom = top_z + span * HEIGHT as i32 / WIDTH as i32 - 1;
    let pixels = |chunk: i32, start: i32, dimension: u32| {
        let begin = ((chunk * 16 - start) * WIDTH as i32 + span - 1).div_euclid(span);
        let end = (((chunk + 1) * 16 - start) * WIDTH as i32 + span - 1).div_euclid(span);
        begin.clamp(0, dimension as i32) as u32..end.clamp(0, dimension as i32) as u32
    };
    let mut regions = HashMap::new();
    for cz in top_z.div_euclid(16)..=bottom.div_euclid(16) {
        for cx in left.div_euclid(16)..=right.div_euclid(16) {
            let region = (cx.div_euclid(32), cz.div_euclid(32));
            let Some(data) = regions
                .entry(region)
                .or_insert_with(|| Region::open(root, world, region.0, region.1))
                .as_mut()
                .and_then(|region| region.chunk(root, world, cx, cz))
            else {
                continue;
            };
            let sections = sections(&data);
            for pz in pixels(cz, top_z, HEIGHT) {
                let block_z = (top_z + pz as i32 * span / WIDTH as i32).rem_euclid(16) as usize;
                for px in pixels(cx, left, WIDTH) {
                    let block_x = (left + px as i32 * span / WIDTH as i32).rem_euclid(16) as usize;
                    if let Some(color) = top(&sections, block_x, block_z) {
                        image.put_pixel(px, pz, color);
                    }
                }
            }
        }
    }
    let mut output = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(image).write_to(&mut output, ImageFormat::Png)?;
    Ok(output.into_inner())
}

#[test]
fn renders_palette_and_skips_air() {
    let mut section = Section {
        y: 4,
        palette: vec!["minecraft:grass_block"],
        data: &[],
        padded: true,
    };
    assert!(top(std::slice::from_ref(&section), 1, 1).is_some());
    section.palette[0] = "minecraft:air";
    assert!(top(&[section], 1, 1).is_none());
}
