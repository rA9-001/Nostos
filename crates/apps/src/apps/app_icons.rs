//! Where a program's icon is, tried in order of how much the answer can be trusted. Each step is a
//! weaker claim about what the program looks like than the one above it, so the first hit wins.

use nostos_machine::services::file_icons::{self, IconPixels};
use nostos_sys::com::{self, ComGuard};
use nostos_sys::{WinResult, paths};
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapSource, IWICImagingFactory,
    WICBitmapInterpolationModeFant, WICConvertBitmapSource, WICDecodeMetadataCacheOnDemand,
};
use windows::core::{Interface, PCWSTR};

use super::app_removal;
use super::installed_apps::{AppSource, InstalledApp};
use super::installed_version::is_exe;
use super::{msi_products, package_assets};
use crate::{files, walk};

/// How a file has to be read to get pixels out of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconKind {
    /// An icon resource inside an .ico, .exe or .dll.
    Resource,
    /// An ordinary image file: a package's PNG logo.
    Image,
    /// Not a file at all: the icon Windows draws for a kind of file, named by its extension.
    FileType,
}

/// A file that carries a program's artwork, and how to read it.
#[derive(Clone, Debug, PartialEq)]
pub struct AppIcon {
    pub path: String,
    pub kind: IconKind,
}

/// The best artwork for a program, or `None` when it ships none anywhere reachable.
pub fn for_app(app: &InstalledApp) -> Option<AppIcon> {
    let resource = |path: String| AppIcon { path, kind: IconKind::Resource };
    let product = app.msi_product_code();

    // 1. What the publisher nominated in their uninstall key. An explicit answer.
    existing(app.icon_path.as_deref())
        .map(|p| resource(p.to_string()))
        // 2. What Windows Installer cached at install time. An MSI very often has nothing else.
        .or_else(|| msi_products::find_icon(product).map(resource))
        // 3. A packaged app's own logo.
        .or_else(|| {
            let root = app.install_location.as_deref().filter(|_| app.source == AppSource::Store);
            let path = package_assets::find_logo(app.key(), Some(root?))?;
            Some(AppIcon { path, kind: IconKind::Image })
        })
        // 4. The program's own uninstaller, usually branded even when nothing else is.
        .or_else(|| uninstaller(app).map(resource))
        // 5. The biggest executable where it was installed.
        .or_else(|| biggest_executable(app.install_location.as_deref()).map(resource))
        // 6. An installer package that ships no artwork (the Visual C++ runtimes, for a start) is
        //    drawn as an installer package, which is what Programs and Features does too.
        .or_else(|| product.map(|_| AppIcon { path: ".msi".into(), kind: IconKind::FileType }))
}

/// The program's uninstaller, when it is the program's own and not one of Windows'. Taking
/// msiexec.exe here would draw every MSI as the Windows Installer. The rule is where the file
/// lives rather than what it is called, which covers rundll32, cmd and powershell as well.
pub fn uninstaller(app: &InstalledApp) -> Option<String> {
    let command = app_removal::command_for(app)?;
    let path = existing(Some(&command.file))?;
    (!files::below(path, &files::text(paths::windows()))).then(|| path.to_string())
}

/// Something to take an icon from in the install folder. The biggest, because crash handlers and
/// updaters live in these folders too and rarely carry the program's artwork.
pub fn biggest_executable(folder: Option<&str>) -> Option<String> {
    let folder = folder.filter(|f| !f.is_empty())?;
    let mut best: Option<(i64, String)> = None;
    walk::list_text(folder, |entry| {
        if !entry.is_folder() && best.as_ref().is_none_or(|(size, _)| entry.size() > *size) {
            let name = String::from_utf16_lossy(entry.name());
            if is_exe(&name) {
                best = Some((entry.size(), files::join(folder, &name)));
            }
        }
    });
    best.map(|(_, path)| path)
}

/// Checked rather than assumed: asked about a path that is gone, the shell answers with a blank
/// page, and that would end the search two steps before a real icon.
fn existing(path: Option<&str>) -> Option<&str> {
    path.filter(|p| files::file_exists(p))
}

/// A program's icon as pixels, at most `largest` on a side for the ones that come as pictures.
/// `None` is not a failure: the row draws a monogram instead.
pub fn read_icon(app: &InstalledApp, largest: u32) -> Option<IconPixels> {
    let icon = for_app(app)?;
    match icon.kind {
        IconKind::Image => read_png(&icon.path, largest),
        IconKind::FileType => file_icons::try_read_file_type(&icon.path),
        IconKind::Resource => file_icons::try_read_resource(&icon.path),
    }
}

/// An image file as premultiplied BGRA, scaled down when it is larger than asked for: a package's
/// logo can be 1240 pixels wide, for a row that draws 28.
pub fn read_png(path: &str, largest: u32) -> Option<IconPixels> {
    let _com = ComGuard::mta();
    decode(path, largest.max(1)).ok()
}

fn decode(path: &str, largest: u32) -> nostos_core::Result<IconPixels> {
    let factory: IWICImagingFactory = com::create(&CLSID_WICImagingFactory)?;
    let name = files::wide_path(path);
    unsafe {
        let decoder = factory
            .CreateDecoderFromFilename(PCWSTR(name.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)
            .win()?;
        let frame: IWICBitmapSource = decoder.GetFrame(0).win()?.cast().win()?;
        // Before scaling, so that a see-through pixel's hidden colour does not bleed into its
        // neighbours.
        let mut image = WICConvertBitmapSource(&GUID_WICPixelFormat32bppPBGRA, &frame).win()?;
        let (mut width, mut height) = (0, 0);
        image.GetSize(&mut width, &mut height).win()?;

        let longest = width.max(height);
        if longest > largest {
            let scaled = |side: u32| (u64::from(side) * u64::from(largest) / u64::from(longest)).max(1) as u32;
            (width, height) = (scaled(width), scaled(height));
            let scaler = factory.CreateBitmapScaler().win()?;
            scaler.Initialize(&image, width, height, WICBitmapInterpolationModeFant).win()?;
            image = scaler.cast().win()?;
        }
        let mut pixels = vec![0; width as usize * height as usize * 4];
        image.CopyPixels(std::ptr::null(), width * 4, &mut pixels).win()?;
        Ok(IconPixels { width, height, pixels })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    const MSI: &str = "MsiExec.exe /X{ad8a2fa1-06e7-4b0d-927d-6e54b3d31028}";

    fn app(uninstall: &str, icon: Option<&str>) -> InstalledApp {
        InstalledApp {
            id: "machine:Contoso Widget".into(),
            name: "Contoso Widget".into(),
            uninstall_command: Some(uninstall.into()),
            icon_path: icon.map(String::from),
            ..Default::default()
        }
    }

    fn real() -> String {
        files::text(paths::current_exe())
    }

    #[test]
    fn what_the_publisher_nominated_wins_and_falls_through_when_its_file_has_gone() {
        let uninstall = format!("\"{}\" /uninstall", real());
        let nominated = Folder::new();
        let icon = nominated.file("widget.ico", 8);
        for (icon, expected) in [(icon.as_str(), icon.clone()), (r"C:\Program Files\Contoso\gone\widget.exe", real())] {
            let found = for_app(&app(&uninstall, Some(icon))).unwrap();
            assert_eq!((found.path, found.kind), (expected, IconKind::Resource));
        }
    }

    #[test]
    fn an_installer_package_with_no_artwork_is_drawn_as_one_and_anything_else_gets_no_icon() {
        assert_eq!(for_app(&app(MSI, None)), Some(AppIcon { path: ".msi".into(), kind: IconKind::FileType }));
        assert_eq!(for_app(&app(r"C:\Program Files\Contoso\gone\unins000.exe", None)), None);
    }

    #[test]
    fn only_a_programs_own_uninstaller_that_is_still_there_stands_for_it() {
        for command in [
            MSI,
            r"C:\Windows\System32\msiexec.exe /X{ad8a2fa1-06e7-4b0d-927d-6e54b3d31028}",
            r"C:\Windows\System32\rundll32.exe advpack.dll,LaunchINFSection widget.inf,Uninstall",
            r"C:\Program Files\Contoso\gone\unins000.exe",
        ] {
            assert_eq!(uninstaller(&app(command, None)), None, "{command}");
        }
        assert_eq!(uninstaller(&app(&format!("\"{}\" /S", real()), None)), Some(real()));
    }

    #[test]
    fn the_biggest_executable_in_a_folder_is_the_one_taken() {
        let root = Folder::new();
        root.file("aaa-helper.exe", 64);
        root.file("data.bin", 9999);
        let widget = root.file("widget.EXE", 4096);
        assert_eq!(biggest_executable(Some(root.root())), Some(widget));
        for nothing in [None, Some(""), Some(r"C:\Program Files\Contoso\no-such-folder")] {
            assert_eq!(biggest_executable(nothing), None);
        }
    }

    /// Four pixels: red, half-transparent green, blue, and one that is not there.
    #[test]
    fn a_png_comes_back_premultiplied_and_no_larger_than_asked_for() {
        const PNG: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, 0x49, 0x48, 0x44, 0x52, 0, 0, 0, 2, 0, 0, 0,
            2, 8, 6, 0, 0, 0, 0x72, 0xB6, 0x0D, 0x24, 0, 0, 0, 0x1D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x01, 0x01, 0x12, 0,
            0xED, 0xFF, 0, 0xFF, 0, 0, 0xFF, 0, 0xFF, 0, 0x80, 0, 0, 0, 0xFF, 0xFF, 0, 0, 0, 0,
        ];
        let root = Folder::new();
        let path = root.path("logo.png");
        std::fs::write(&path, png(PNG)).unwrap();
        let icon = read_png(&path, 64).unwrap();
        assert_eq!((icon.width, icon.height), (2, 2));
        assert_eq!(icon.pixels, [0, 0, 255, 255, 0, 128, 0, 128, 255, 0, 0, 255, 0, 0, 0, 0]);
        let small = read_png(&path, 1).unwrap();
        assert_eq!((small.width, small.height, small.pixels.len()), (1, 1, 4));

        assert_eq!(read_png(&root.file("not a picture.png", 40), 64), None);
        assert_eq!(read_png(&root.path("nothing.png"), 64), None);
    }

    /// Finishes the picture above with the checksums a PNG has to carry.
    fn png(start: &[u8]) -> Vec<u8> {
        let crc = |bytes: &[u8]| {
            !bytes.iter().fold(u32::MAX, |crc, &b| {
                (0..8).fold(crc ^ u32::from(b), |c, _| if c & 1 == 1 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 })
            })
        };
        let raw = &start[start.len() - 18..];
        let (a, b) =
            raw.iter().fold((1u32, 0u32), |(a, b), &x| ((a + u32::from(x)) % 65521, (b + a + u32::from(x)) % 65521));
        let mut png = start.to_vec();
        png.extend(((b << 16) | a).to_be_bytes());
        let data = crc(&png[37..]);
        png.extend(data.to_be_bytes());
        png.extend([0, 0, 0, 0]);
        png.extend(b"IEND");
        png.extend(crc(b"IEND").to_be_bytes());
        png
    }
}
