//! [`Image`] as a described component: a picture by its address.

use crate::pictures::Pictures;
use tilo_ui_base::{component::Component, component::Described};

use super::{Image, ImageFit, PictureSource, Source};

tilo_ui_base::choice!(ImageFit, "ImageFit", {
    Contain => "contain",
    Cover => "cover",
    Fill => "fill",
    Actual => "actual",
});

/// A picture: artwork, a photo, a cover, read from its address.
#[derive(Component, Default)]
#[component(name = "Image", role = "Image", label = "alt")]
pub struct ImageProps {
    /// Where the picture's bytes are: a content address (`tilo-blob://<hash>`) or a URL.
    #[component(required, positional)]
    #[component(data)]
    pub src: String,
    /// What the picture shows, as assistive technology announces it; without one it is
    /// decorative.
    #[component(required)]
    pub alt: Option<String>,
    /// How it fills its box: `contain`, `cover`, `fill`, or `actual` for its own size.
    pub fit: Option<ImageFit>,
    /// When src is empty, print the portrait jacket a media grid gives this title.
    /// A supplied picture that fails to load still reports the error.
    pub jacket_title: Option<String>,
    /// The byline on the generated jacket.
    pub jacket_author: Option<String>,
    /// The id whose destination takes its pointer and its keys, when the picture is something a
    /// person points and types into — another machine's screen, a stream it runs. Nothing when
    /// the picture is just looked at.
    pub input: Option<String>,
    /// The window's pictures, which load its bytes; a host hands them in.
    #[component(skip)]
    pub pictures: Option<Pictures>,
}

impl ImageProps {
    fn take_source(&mut self) -> Source {
        if self.src.is_empty()
            && let Some(title) = self.jacket_title.take()
        {
            return Source::Jacket {
                title,
                author: self.jacket_author.take().unwrap_or_default(),
            };
        }
        Source::Loading {
            pictures: self.pictures.take().unwrap_or_else(Pictures::window),
            picture: PictureSource {
                src: std::mem::take(&mut self.src),
            },
        }
    }

    fn apply(self, image: &mut Image) {
        image.set_alt(self.alt);
        image.set_fit(self.fit.unwrap_or(ImageFit::Contain));
        image.set_input(self.input);
    }
}

impl Described for Image {
    type Props = ImageProps;

    fn from_props(_key: &str, mut props: ImageProps) -> Self {
        let mut image = Self::from_source(props.take_source()).placed_in_content();
        props.apply(&mut image);
        image
    }

    fn set_props(&mut self, mut props: ImageProps) -> bool {
        self.set_source(props.take_source());
        props.apply(self);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_ui_base::widget::Widget;

    #[test]
    fn removing_artwork_restores_the_jacket_without_a_picture_request() {
        let preview = |src: &str, title: &str| ImageProps {
            src: src.into(),
            jacket_title: Some(title.into()),
            jacket_author: Some("Sofia Ahn".into()),
            alt: Some(title.into()),
            ..Default::default()
        };
        let mut image = Image::from_props("cover", preview("", "Winter Sea"));
        let size = image.intrinsic_size();
        assert!(size.1 > size.0 && size.0 > 0);
        assert!(image.picture().is_none());
        assert!(image.set_props(preview("cover.png", "Winter Sea")));
        assert_eq!(image.picture().unwrap().src, "cover.png");
        assert!(image.set_props(preview("", "The Winter Sea")));
        assert!(image.picture().is_none());
        assert!(!image.needs_redraw());
        assert_eq!(image.intrinsic_size(), size);
        assert_eq!(image.alt(), Some("The Winter Sea"));
    }
}
