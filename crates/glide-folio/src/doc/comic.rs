use std::fs::File;
use std::io::{BufReader, Cursor, Read};
use std::path::{Path, PathBuf};

use image::RgbaImage;
use image::imageops::FilterType;

use super::{Engine, Format, Info, Link, OpenError, Opened, PageText, Size};

const POINTS_PER_PIXEL: f32 = 0.5;
const IMAGE_EXTENSIONS: [&str; 6] = ["jpg", "jpeg", "png", "webp", "gif", "bmp"];

enum Source {
    Zip(Box<zip::ZipArchive<BufReader<File>>>, Vec<String>),
    Folder(Vec<PathBuf>),
    Tiff(PathBuf, Vec<(u32, u32)>),
}

pub struct ImageEngine {
    source: Source,
    opened: Opened,
    cache: Option<(usize, RgbaImage)>,
}

#[must_use]
pub fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    let key = |s: &str| {
        let mut parts: Vec<(String, u64)> = Vec::new();
        let mut digits = String::new();
        let mut letters = String::new();
        for c in s.to_lowercase().chars() {
            if c.is_ascii_digit() {
                if !letters.is_empty() {
                    parts.push((std::mem::take(&mut letters), 0));
                }
                digits.push(c);
            } else {
                if !digits.is_empty() {
                    parts.push((String::new(), digits.parse().unwrap_or(0)));
                    digits.clear();
                }
                letters.push(c);
            }
        }
        if !digits.is_empty() {
            parts.push((String::new(), digits.parse().unwrap_or(0)));
        }
        if !letters.is_empty() {
            parts.push((letters, 0));
        }
        parts
    };
    key(a).cmp(&key(b))
}

fn is_image(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| IMAGE_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
        && !name.split('/').any(|part| part.starts_with('.') || part == "__MACOSX")
}

#[must_use]
pub fn is_zip(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("cbz"))
}

const HEAD: u64 = 64 * 1024;

fn measure(mut source: impl Read) -> Option<(u32, u32)> {
    let size =
        |bytes: &[u8]| image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?.into_dimensions().ok();
    let mut bytes = Vec::new();
    source.by_ref().take(HEAD).read_to_end(&mut bytes).ok()?;
    size(&bytes).or_else(|| {
        source.read_to_end(&mut bytes).ok()?;
        size(&bytes)
    })
}

type TiffDecoder = tiff::decoder::Decoder<std::io::BufReader<std::fs::File>>;

fn tiff_decoder(path: &Path) -> Result<TiffDecoder, OpenError> {
    let file = std::fs::File::open(path).map_err(|e| OpenError::Io(e.to_string()))?;
    tiff::decoder::Decoder::new(std::io::BufReader::new(file)).map_err(|_| OpenError::Damaged)
}

fn tiff_sizes(path: &Path) -> Result<Vec<(u32, u32)>, OpenError> {
    let mut decoder = tiff_decoder(path)?;
    let mut sizes = Vec::new();
    loop {
        sizes.push(decoder.dimensions().map_err(|_| OpenError::Damaged)?);
        if !decoder.more_images() || decoder.next_image().is_err() {
            break;
        }
    }
    // One page is decoded to refuse a kind of file no page of which could be shown.
    tiff_page(path, 0).ok_or(OpenError::Damaged)?;
    Ok(sizes)
}

fn tiff_page(path: &Path, index: usize) -> Option<RgbaImage> {
    let mut decoder = tiff_decoder(path).ok()?;
    decoder.seek_to_image(index).ok()?;
    let (w, h) = decoder.dimensions().ok()?;
    let colour = decoder.colortype().ok()?;
    let pixels: Vec<u8> = match decoder.read_image().ok()? {
        tiff::decoder::DecodingResult::U8(bytes) => bytes,
        tiff::decoder::DecodingResult::U16(words) => words.iter().map(|w| (w >> 8) as u8).collect(),
        _ => return None,
    };
    match colour {
        tiff::ColorType::Gray(_) => {
            image::GrayImage::from_raw(w, h, pixels).map(|g| image::DynamicImage::ImageLuma8(g).to_rgba8())
        }
        tiff::ColorType::RGB(_) => {
            image::RgbImage::from_raw(w, h, pixels).map(|g| image::DynamicImage::ImageRgb8(g).to_rgba8())
        }
        tiff::ColorType::RGBA(_) => RgbaImage::from_raw(w, h, pixels),
        _ => None,
    }
}

fn extract(path: &Path) -> Result<Vec<PathBuf>, OpenError> {
    use super::convert::{TOOL_TIMEOUT, cache_dir, cache_key, find, prune, run, scratch, touch};
    let root = cache_dir();
    let target = root.join(cache_key(path));
    if target.is_dir() {
        touch(&target);
    } else {
        let tool = find(&["bsdtar", "7z", "unrar"])
            .ok_or_else(|| OpenError::Missing { tool: "bsdtar".into(), package: "libarchive".into() })?;
        std::fs::create_dir_all(&root).map_err(|e| OpenError::Io(e.to_string()))?;
        prune(&root);
        let work = scratch(&target);
        std::fs::create_dir_all(&work).map_err(|e| OpenError::Io(e.to_string()))?;
        let mut command = std::process::Command::new(&tool);
        match tool.file_name().and_then(|n| n.to_str()) {
            Some("7z") => command.arg("x").arg("-y").arg(format!("-o{}", work.display())).arg("--").arg(path),
            Some("unrar") => command.arg("x").arg("-o+").arg("--").arg(path).arg(&work),
            _ => command.arg("-xf").arg(path).arg("-C").arg(&work),
        };
        if !run(&mut command, TOOL_TIMEOUT) {
            let _ = std::fs::remove_dir_all(&work);
            return Err(OpenError::Damaged);
        }
        if std::fs::rename(&work, &target).is_err() {
            let _ = std::fs::remove_dir_all(&work);
            if !target.is_dir() {
                return Err(OpenError::Damaged);
            }
        }
    }
    let mut found = Vec::new();
    let mut stack = vec![target];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).map_err(|e| OpenError::Io(e.to_string()))?.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_symlink() {
                continue;
            }
            if kind.is_dir() {
                stack.push(path);
            } else if path.to_str().is_some_and(is_image) {
                found.push(path);
            }
        }
    }
    found.sort_by(|a, b| natural(&a.to_string_lossy(), &b.to_string_lossy()));
    Ok(found)
}

impl ImageEngine {
    pub fn open(path: &Path, format: Format) -> Result<Self, OpenError> {
        let source = if format == Format::Tiff {
            Source::Tiff(path.to_path_buf(), tiff_sizes(path)?)
        } else if is_zip(path) {
            let file = File::open(path).map_err(|e| OpenError::Io(e.to_string()))?;
            let archive = zip::ZipArchive::new(BufReader::new(file)).map_err(|_| OpenError::Damaged)?;
            let mut names: Vec<String> =
                archive.file_names().flatten().filter(|n| is_image(n)).map(String::from).collect();
            names.sort_by(|a, b| natural(a, b));
            Source::Zip(Box::new(archive), names)
        } else {
            Source::Folder(extract(path)?)
        };
        let mut engine = Self {
            source,
            opened: Opened {
                format,
                pages: Vec::new(),
                labels: Vec::new(),
                info: Info { print: true, copy: true, ..Info::default() },
                outline: Vec::new(),
                fields: Vec::new(),
                notes: Vec::new(),
                bookmarks: Vec::new(),
                broken: Vec::new(),
                reflow: None,
                view_only: None,
                right_to_left: false,
            },
            cache: None,
        };
        let count = engine.count();
        if count == 0 {
            return Err(OpenError::Damaged);
        }
        for index in 0..count {
            let size = engine.dimensions(index);
            if size.is_none() {
                engine.opened.broken.push(index);
            }
            let (w, h) = size.unwrap_or((1240, 1754));
            engine.opened.pages.push(Size { w: w as f32 * POINTS_PER_PIXEL, h: h as f32 * POINTS_PER_PIXEL });
            engine.opened.labels.push((index + 1).to_string());
        }
        Ok(engine)
    }

    fn count(&self) -> usize {
        match &self.source {
            Source::Zip(_, names) => names.len(),
            Source::Folder(files) => files.len(),
            Source::Tiff(_, sizes) => sizes.len(),
        }
    }

    fn bytes(&mut self, index: usize) -> Option<Vec<u8>> {
        match &mut self.source {
            Source::Zip(archive, names) => {
                let mut entry = archive.by_name(names.get(index)?).ok()?;
                let mut out = Vec::new();
                entry.read_to_end(&mut out).ok()?;
                Some(out)
            }
            Source::Folder(files) => std::fs::read(files.get(index)?).ok(),
            Source::Tiff(..) => None,
        }
    }

    fn dimensions(&mut self, index: usize) -> Option<(u32, u32)> {
        match &mut self.source {
            Source::Zip(archive, names) => measure(archive.by_name(names.get(index)?).ok()?),
            Source::Folder(files) => measure(File::open(files.get(index)?).ok()?),
            Source::Tiff(_, sizes) => sizes.get(index).copied(),
        }
    }

    fn decode(&mut self, index: usize) -> Option<RgbaImage> {
        if let Some((at, image)) = &self.cache
            && *at == index
        {
            return Some(image.clone());
        }
        let image = if let Source::Tiff(path, _) = &self.source {
            tiff_page(path, index)?
        } else {
            image::load_from_memory(&self.bytes(index)?).ok()?.to_rgba8()
        };
        self.cache = Some((index, image.clone()));
        Some(image)
    }
}

impl Engine for ImageEngine {
    fn opened(&self) -> &Opened {
        &self.opened
    }

    fn render(&mut self, page: usize, scale: f32) -> Option<RgbaImage> {
        let size = *self.opened.pages.get(page)?;
        let image = self.decode(page)?;
        let w = (size.w * scale).round().max(1.0) as u32;
        let h = (size.h * scale).round().max(1.0) as u32;
        if (w, h) == image.dimensions() {
            return Some(image);
        }
        Some(image::imageops::resize(&image, w, h, FilterType::Triangle))
    }

    fn text(&mut self, _: usize) -> PageText {
        PageText::default()
    }

    fn links(&mut self, _: usize) -> Vec<Link> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn pages_sort_naturally() {
        let mut names = vec!["p10.png", "p2.png", "p1.png"];
        names.sort_by(|a, b| natural(a, b));
        assert_eq!(names, ["p1.png", "p2.png", "p10.png"]);
    }

    #[test]
    fn a_cbz_opens_its_images_as_pages() {
        let dir = std::env::temp_dir().join(format!("glide-folio-cbz-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("book.cbz");
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        for (name, shade) in [("10.png", 10u8), ("2.png", 200u8), ("notes.txt", 0)] {
            writer.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            if shade > 0 {
                let mut bytes = Vec::new();
                image::RgbaImage::from_pixel(40, 60, image::Rgba([shade, shade, shade, 255]))
                    .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
                    .unwrap();
                writer.write_all(&bytes).unwrap();
            } else {
                writer.write_all(b"x").unwrap();
            }
        }
        writer.finish().unwrap();
        let mut engine = ImageEngine::open(&path, Format::Comic).expect("opens");
        assert_eq!(engine.opened().pages.len(), 2);
        assert_eq!(engine.opened().pages[0], Size { w: 20.0, h: 30.0 });
        let first = engine.render(0, 2.0).unwrap();
        assert_eq!(first.dimensions(), (40, 60));
        assert_eq!(first.get_pixel(0, 0).0[0], 200);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_size_is_read_from_the_head_or_from_the_whole_image() {
        let mut jpeg = Vec::new();
        image::RgbImage::from_pixel(40, 60, image::Rgb([9, 9, 9]))
            .write_to(&mut Cursor::new(&mut jpeg), image::ImageFormat::Jpeg)
            .unwrap();
        let mut late = jpeg[..2].to_vec();
        for _ in 0..2 {
            late.extend([0xff, 0xe1, 0xff, 0xff]);
            late.resize(late.len() + 65_533, 0);
        }
        late.extend(&jpeg[2..]);
        assert_eq!(measure(Cursor::new(&jpeg)), Some((40, 60)));
        assert_eq!(measure(Cursor::new(&late)), Some((40, 60)));
        assert_eq!(measure(Cursor::new(b"not an image")), None);
    }

    #[test]
    fn a_tiff_decodes_the_page_that_is_asked_for() {
        use tiff::encoder::{TiffEncoder, colortype::Gray8};
        let dir = std::env::temp_dir().join(format!("glide-folio-tiff-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("scan.tiff");
        let mut writer = TiffEncoder::new(std::fs::File::create(&path).unwrap()).unwrap();
        writer.write_image::<Gray8>(4, 6, &[10; 24]).unwrap();
        writer.write_image::<Gray8>(8, 2, &[200; 16]).unwrap();
        drop(writer);
        let mut engine = ImageEngine::open(&path, Format::Tiff).expect("opens");
        let sizes: Vec<_> = engine.opened().pages.iter().map(|page| (page.w, page.h)).collect();
        assert_eq!(sizes, [(2.0, 3.0), (4.0, 1.0)]);
        assert_eq!(engine.render(1, 2.0).unwrap().get_pixel(0, 0).0, [200, 200, 200, 255]);
        assert_eq!(engine.render(0, 2.0).unwrap().get_pixel(0, 0).0, [10, 10, 10, 255]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
