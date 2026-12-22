//! Clasificación por extensión real (la última). El receptor la calcula por su cuenta: nunca confía en lo que declara
//! el emisor.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Category {
    Image,
    Video,
    Audio,
    Document,
    Text,
    Archive,
    Program,
    Script,
    Shortcut,
    DiskImage,
    Other,
}

const EXTENSIONS: [(Category, &[&str]); 10] = [
    (
        Category::Program,
        &[
            "exe",
            "msi",
            "msix",
            "msixbundle",
            "appx",
            "appxbundle",
            "msp",
            "msu",
            "com",
            "scr",
            "pif",
            "cpl",
            "dll",
            "sys",
            "jar",
            "application",
            "appref-ms",
            "gadget",
            "app",
            "apk",
            "deb",
            "rpm",
            "appimage",
            "flatpakref",
            "pkg",
            "msc",
        ],
    ),
    (
        Category::Script,
        &[
            "bat",
            "cmd",
            "ps1",
            "psm1",
            "psd1",
            "vbs",
            "vbe",
            "vb",
            "js",
            "jse",
            "wsf",
            "wsh",
            "wsc",
            "sct",
            "hta",
            "reg",
            "inf",
            "scf",
            "chm",
            "sh",
            "command",
            "py",
            "pyw",
            "xll",
            "settingcontent-ms",
            "library-ms",
            "diagcab",
        ],
    ),
    (Category::Shortcut, &["lnk", "url", "website", "desktop", "webloc"]),
    // Históricamente usadas para esquivar la marca de origen.
    (Category::DiskImage, &["iso", "img", "vhd", "vhdx", "dmg"]),
    (
        Category::Document,
        &[
            "pdf", "doc", "docx", "docm", "dotx", "xls", "xlsx", "xlsm", "xlsb", "ppt", "pptx", "pptm", "ppsx", "odt", "ods",
            "odp", "rtf", "epub", "mobi", "pages", "numbers", "key", "vsdx", "pub", "dwg", "dxf",
        ],
    ),
    (
        Category::Image,
        &[
            "jpg", "jpeg", "png", "gif", "webp", "avif", "bmp", "heic", "heif", "svg", "tif", "tiff", "psd", "raw", "cr2", "nef",
            "dng", "ico", "ai",
        ],
    ),
    (Category::Video, &["mp4", "m4v", "mov", "mkv", "avi", "webm", "wmv", "mpg", "mpeg", "3gp", "mts"]),
    (Category::Audio, &["mp3", "wav", "flac", "ogg", "opus", "m4a", "aac", "wma", "aiff", "mid"]),
    (Category::Archive, &["zip", "7z", "rar", "tar", "gz", "tgz", "xz", "bz2", "zst"]),
    (
        Category::Text,
        &["txt", "md", "csv", "tsv", "json", "xml", "log", "yml", "yaml", "toml", "ini", "srt", "html", "htm", "css"],
    ),
];

/// Separa el nombre de su extensión real: la que va después del último punto.
pub fn split_extension(name: &str) -> (&str, &str) {
    name.rsplit_once('.').unwrap_or((name, ""))
}

pub fn extension(name: &str) -> String {
    split_extension(name).1.to_ascii_lowercase()
}

pub fn categorize(name: &str) -> Category {
    let ext = extension(name);
    EXTENSIONS.iter().find(|(_, list)| list.contains(&ext.as_str())).map_or(Category::Other, |(category, _)| *category)
}

impl Category {
    /// ¿Puede ejecutar código al abrirlo con doble clic?
    pub fn is_dangerous(self) -> bool {
        matches!(self, Self::Program | Self::Script | Self::Shortcut | Self::DiskImage)
    }

    /// Las familias con las que se filtra en la interfaz.
    pub fn family(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Document | Self::Text => "document",
            Self::Archive => "archive",
            Self::Program | Self::Script | Self::Shortcut | Self::DiskImage => "program",
            Self::Other => "other",
        }
    }
}

pub fn is_dangerous(name: &str) -> bool {
    categorize(name).is_dangerous()
}

/// Doble extensión engañosa, como `factura.pdf.exe`: la penúltima parece inocente y la última es peligrosa.
pub fn has_misleading_extension(name: &str) -> bool {
    is_dangerous(name)
        && matches!(
            categorize(split_extension(name).0),
            Category::Document | Category::Image | Category::Video | Category::Audio | Category::Text | Category::Archive
        )
}

pub fn guess_mime(name: &str) -> Option<&'static str> {
    Some(match extension(name).as_str() {
        "pdf" => "application/pdf",
        "txt" | "log" | "ini" | "srt" | "toml" | "yml" | "yaml" => "text/plain",
        "md" => "text/markdown",
        "csv" => "text/csv",
        "json" => "application/json",
        "xml" => "application/xml",
        "html" | "htm" => "text/html",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "svg" => "image/svg+xml",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" | "opus" => "audio/ogg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "flac" => "audio/flac",
        "zip" => "application/zip",
        "7z" => "application/x-7z-compressed",
        "exe" => "application/vnd.microsoft.portable-executable",
        "apk" => "application/vnd.android.package-archive",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => return None,
    })
}
