//! Kind artwork for a file without a thumbnail. The silhouette is independent
//! of app artwork so a document never looks like a launcher on the canvas.
use super::Icon;
use super::{Affine, FOLD, INK, Layer, PAPER, Rect, SHADE, SKY, Scene};

const PAGE: &[Layer] = &[
    (SHADE, "M4 4Q4 1 7 1H14L20 7V21Q20 24 17 24H7Q4 24 4 21Z"),
    (
        [155, 174, 204, 255],
        "M4 3Q4 0 7 0H14L20 6V20Q20 23 17 23H7Q4 23 4 20Z",
    ),
    (
        PAPER,
        "M4.5 3Q4.5 .5 7 .5H14L19.5 6V20Q19.5 22.5 17 22.5H7Q4.5 22.5 4.5 20Z",
    ),
    (FOLD, "M14 .5L19.5 6H16Q14 6 14 4Z"),
    (SHADE, "M13.5 .5H14V4Q14 6 16 6H19.5V7H16Q13.5 7 13.5 4Z"),
];
const DIRECTORY: &[Layer] = &[
    (SHADE, "M1 7H23V19Q23 22 20 22H4Q1 22 1 19Z"),
    (
        [26, 99, 208, 255],
        "M1 5Q1 3 3 3H8Q9 3 10 4L11 5H21Q23 5 23 7V18H1Z",
    ),
    (FOLD, "M2 8Q2 6 4 6H20Q22 6 22 8V17H2Z"),
    (PAPER, "M2 9Q2 7 4 7H20Q22 7 22 9V17H2Z"),
    (
        SKY,
        "M1 11Q1 9 3 9H9L12 7.5H21Q23 7.5 23 9.5V18Q23 21 20 21H4Q1 21 1 18Z",
    ),
    (
        [92, 185, 255, 255],
        "M1 11Q1 9 3 9H9L12 7.5H21Q23 7.5 23 9.5V13L1 18Z",
    ),
];
const BUNDLE: &[Layer] = &[
    (SHADE, "M2 6H22V20Q22 22 20 22H4Q2 22 2 20Z"),
    ([194, 119, 49, 255], "M2 5H22V19Q22 21 20 21H4Q2 21 2 19Z"),
    ([245, 178, 87, 255], "M2 9H22V18Q22 20 20 20H4Q2 20 2 18Z"),
    ([255, 205, 125, 255], "M1 5Q1 3 3 3H21Q23 3 23 5V8H1Z"),
    ([126, 68, 25, 255], "M9 11H15V13H9Z"),
];
const TEXT: &[Layer] = &[
    (SKY, "M7 8H13V10H7Z"),
    (INK, "M7 12H17V13H7ZM7 15H17V16H7ZM7 18H14V19H7Z"),
];
// A broad band survives at list size. At preview size the three
// letters and folded end read separately against the page.
const PDF: &[Layer] = &[
    ([148, 32, 46, 255], "M2 18H5V21L2 19Z"),
    (
        [203, 47, 65, 255],
        "M2 11Q2 10 3 10H18Q19 10 19 11V18Q19 19 18 19H3Q2 19 2 18Z",
    ),
    (
        PAPER,
        "M4 17V12H7Q8 12 8 13V14.5Q8 15.5 7 15.5H5.2V17ZM5.2 13V14.5H6.8V13Z",
    ),
    (
        PAPER,
        "M9 12H11Q13 12 13 14V15Q13 17 11 17H9ZM10.2 13V16H11Q11.8 16 11.8 15V14Q11.8 13 11 13Z",
    ),
    (PAPER, "M14 17V12H17.5V13H15.2V14H17V15H15.2V17Z"),
];
const AUDIO: &[Layer] = &[(
    [217, 55, 101, 255],
    "M10 9L17 7V16A2.2 2.2 0 1 1 15.5 14V10L11.5 11V18A2.2 2.2 0 1 1 10 16Z",
)];
const MOVIE: &[Layer] = &[
    (
        [112, 79, 212, 255],
        "M6 10Q6 8 8 8H16Q18 8 18 10V17Q18 19 16 19H8Q6 19 6 17Z",
    ),
    (PAPER, "M10.5 10.5L15 13.5L10.5 16.5Z"),
];
const PHOTO: &[Layer] = &[
    ([136, 210, 249, 255], "M6 8H18V19H6Z"),
    (PAPER, "M9 10A1.4 1.4 0 1 0 9.01 10Z"),
    ([22, 146, 138, 255], "M6 17L10 13L12 15L15 11L18 14V19H6Z"),
];
const DATA: &[Layer] = &[
    ([21, 153, 103, 255], "M6 8H18V19H6Z"),
    (
        PAPER,
        "M7 11H10V14H7ZM11 11H17V14H11ZM7 15H10V18H7ZM11 15H17V18H11Z",
    ),
];
const CODE: &[Layer] = &[(
    INK,
    "M10 10L11 11L8 14L11 17L10 18L6 14ZM14 10L18 14L14 18L13 17L16 14L13 11Z",
)];

fn artwork(icon: Icon) -> Option<(&'static [Layer], &'static [Layer])> {
    let mark = match icon {
        Icon::Folder | Icon::FolderOpen => return Some((DIRECTORY, &[])),
        Icon::Archive | Icon::FileArchive => return Some((BUNDLE, &[])),
        Icon::File => return Some((PAGE, &[])),
        Icon::Music | Icon::FileAudio => AUDIO,
        Icon::Image | Icon::FileImage => PHOTO,
        Icon::Film | Icon::FileVideo => MOVIE,
        Icon::Table => DATA,
        Icon::FileText => TEXT,
        Icon::FilePdf => PDF,
        Icon::FileCode => CODE,
        _ => return None,
    };
    Some((PAGE, mark))
}

/// Paint in the same 24-unit view box as the corresponding SVG.
pub fn paint(scene: &mut Scene, transform: Affine, rect: Rect, icon: Icon) -> bool {
    let Some((base, detail)) = artwork(icon) else {
        return false;
    };
    super::paint_layers(
        scene,
        transform,
        rect,
        icon,
        base.iter().chain(detail),
        super::Artwork::Preview,
    );
    true
}

/// Leave the standard glyph visible when no preview exists.
pub fn write_svg(out: &mut String, icon: Icon) {
    if let Some((base, detail)) = artwork(icon) {
        super::write_layers(out, base.iter().chain(detail), super::Face::Plain);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::icons::icon_for_path;
    use std::path::Path;

    #[test]
    fn a_folder_and_its_files_remain_distinguishable_without_thumbnails() {
        let mut scene = Scene::new();
        let mut previews = std::collections::HashSet::new();
        for name in [
            "Originals",
            "draft.txt",
            "proof.PdF",
            "sound.wav",
            "scene.mp4",
            "photo.JPG",
            "costs.csv",
            "main.rs",
            "bundle.zip",
            "unknown",
        ] {
            let icon = icon_for_path(Path::new(name), name == "Originals");
            let mut svg = String::new();
            write_svg(&mut svg, icon);
            assert!(svg.contains("<path"), "{name}");
            assert!(previews.insert(svg), "{name} has no distinct artwork");
            assert!(paint(
                &mut scene,
                Affine::IDENTITY,
                Rect::new(0., 0., 48., 48.),
                icon
            ));
        }
        let mut fallback = String::new();
        write_svg(&mut fallback, Icon::Plus);
        assert!(fallback.is_empty());
        assert!(!paint(
            &mut scene,
            Affine::IDENTITY,
            Rect::new(0., 0., 48., 48.),
            Icon::Plus
        ));
    }
}
