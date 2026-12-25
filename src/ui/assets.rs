//! Icons, fonts, and the logo that ship inside the binary.

use std::{borrow::Cow, sync::Arc};

use gpui_kit::{
    App, AssetSource, Result, SharedString,
    assets::{Assets as KitAssets, icon_assets},
};
use image::RgbaImage;

/// Names of the whole Lucide catalog. Only what [`ProductIcons`] lists can be drawn.
pub(crate) use gpui_kit::assets::IconName as Lucide;

icon_assets!(
    pub(crate) ProductIcons,
    [
        AppWindow,
        Archive,
        ArrowDownUp,
        ArrowRight,
        CalendarDays,
        Check,
        ChevronDown,
        ChevronLeft,
        ChevronRight,
        ChevronUp,
        CircleAlert,
        CircleCheck,
        CircleStop,
        ClipboardPaste,
        ClipboardType,
        CloudDownload,
        Copy,
        Crop,
        Ellipsis,
        ExternalLink,
        Eye,
        EyeOff,
        File,
        FileArchive,
        FileCode,
        FileImage,
        FileText,
        FileUp,
        Files,
        Film,
        FolderOpen,
        Image,
        ImageOff,
        Info,
        Keyboard,
        LayoutGrid,
        Link,
        Link2Off,
        List,
        ListX,
        Lock,
        Maximize2,
        Monitor,
        Music,
        Play,
        RotateCcw,
        RotateCcwClock,
        ScanSearch,
        Search,
        SearchX,
        Settings,
        Shield,
        Trash,
        TriangleAlert,
        Upload,
        Video,
        Volume2,
        Wifi,
        X,
    ]
);

/// The logo for the title bar: gear and network, drawn for 20 to 24 pixels.
pub(crate) const MARK: &str = "sharer/mark.svg";

/// Everything the interface loads by path: the product's icons, then those of the kit.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == MARK {
            return Ok(Some(Cow::Borrowed(include_bytes!("../../assets/mark.svg"))));
        }

        match ProductIcons.load(path)? {
            Some(bytes) => Ok(Some(bytes)),
            // The kit reports an unknown path as an error, so it has to be the last one.
            None => KitAssets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = ProductIcons.list(path)?;

        paths.extend(KitAssets.list(path)?);

        Ok(paths)
    }
}

/// The logo in its original size, 256 x 256 pixels.
const LOGO: &[u8] = include_bytes!("../../assets/sharer.png");

/// The logo as the icon of the window. Only X11 takes it from here.
pub(crate) fn window_icon() -> Option<Arc<RgbaImage>> {
    if !cfg!(target_os = "linux") {
        return None;
    }

    // A window without an icon still works.
    let logo = image::load_from_memory(LOGO).ok()?;

    Some(Arc::new(logo.into_rgba8()))
}

/// Make the bundled fonts available. Without them the system font is used.
pub(crate) fn load_fonts(cx: &App) -> Result<()> {
    cx.text_system().add_fonts(vec![
        Cow::Borrowed(include_bytes!("../../assets/fonts/Archivo-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../../assets/fonts/Archivo-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../../assets/fonts/Archivo-SemiBold.ttf")),
        Cow::Borrowed(include_bytes!(
            "../../assets/fonts/ArchivoFigures-Regular.ttf"
        )),
    ])
}
