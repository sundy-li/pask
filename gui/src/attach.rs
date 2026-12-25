//! Images attached to the next question: the composer's image button, which opens the
//! system's photo picker, and the strip of thumbnails above the input, each with a
//! button that removes it. Only 豆包 takes images (`Channel::supports_images`); the other
//! channels answer such a question with an error.

use base64::Engine as _;
use nsh_core::element::ImageSrc;
use nsh_core::geometry::DevicePixels;
use nsh_core::picker::PickRequest;
use nsh_core::prelude::*;
use pask_cli::Image;

use crate::palette::Palette;

/// Whether this build can attach images: not the web build, whose `pask-web` takes none.
pub const ENABLED: bool = !cfg!(target_arch = "wasm32");
/// At most this many images go with one question.
pub const MAX_IMAGES: usize = 4;
/// Picked photos are scaled down to this longer side, which keeps uploads small.
const MAX_SIDE: i32 = 1600;

fn pal() -> Palette {
    Palette::for_dark(dark())
}

/// A picture outline; `currentColor` takes the view's text color.
const IMAGE_ICON_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="16" rx="3"/><circle cx="9" cy="10" r="1.8"/><path d="M21 16l-5-5-9 9"/></svg>"##;

/// A `data:` URI of `img`, for its thumbnail.
pub fn data_uri(img: &Image) -> String {
    format!("data:{};base64,{}", img.mime(), base64::engine::general_purpose::STANDARD.encode(&img.bytes))
}

/// Opens the photo picker and adds what the user picks to `attachments`, up to
/// [`MAX_IMAGES`] in all.
pub fn pick(attachments: Signal<Vec<Image>>, notice: Signal<Option<String>>) {
    let room = MAX_IMAGES.saturating_sub(attachments.get().len());
    if room == 0 {
        notice.set(Some(format!("一次最多发 {MAX_IMAGES} 张图片")));
        return;
    }
    spawn(async move {
        let mut request = PickRequest::new(room > 1, room as u32);
        request.max_dimension = Some(DevicePixels(MAX_SIDE));
        let picked = pick_images(request).await;
        let images: Vec<Image> = picked
            .into_iter()
            .filter(|f| !f.data.bytes().is_empty())
            .map(|f| Image { name: f.name, bytes: f.data.bytes().to_vec() })
            .collect();
        if !images.is_empty() {
            attachments.update(|a| {
                a.extend(images);
                a.truncate(MAX_IMAGES);
            });
        }
    });
}

/// The composer's image button.
pub fn image_button(
    test_id: &'static str,
    attachments: Signal<Vec<Image>>,
    notice: Signal<Option<String>>,
    size: f32,
) -> impl IntoElement {
    view()
        .test_id(test_id)
        .w(px(size))
        .h(px(size))
        .flex_shrink_0()
        .rounded(px(999.0))
        .items_center()
        .justify_center()
        .cursor_pointer()
        .label("添加图片")
        .on_press(move || pick(attachments, notice))
        .child(
            svg(ImageSrc::svg_markup(IMAGE_ICON_SVG))
                .w(px(size * 0.55))
                .h(px(size * 0.55))
                .text_color(move || pal().text_primary),
        )
}

/// The thumbnails of the images waiting to be sent, shown while there are any.
pub fn preview_strip(attachments: Signal<Vec<Image>>) -> impl IntoElement {
    when(
        move || !attachments.get().is_empty(),
        move || {
            view()
                .test_id("attachment-strip")
                .flex_row()
                .gap(px(8.0))
                .px(px(14.0))
                .pb(px(6.0))
                .child(each(
                    move || attachments.get().into_iter().enumerate().collect::<Vec<_>>(),
                    |(i, img)| format!("{i}:{}:{}", img.name, img.bytes.len()),
                    move |item: ReadSignal<(usize, Image)>, _| {
                        let (i, img) = item.get();
                        thumbnail(attachments, i, &img)
                    },
                ))
        },
    )
}

fn thumbnail(attachments: Signal<Vec<Image>>, index: usize, img: &Image) -> impl IntoElement + use<> {
    let uri = data_uri(img);
    view()
        .w(px(56.0))
        .h(px(56.0))
        .child(
            image(ImageSrc::from(uri))
                .w(px(56.0))
                .h(px(56.0))
                .rounded(px(10.0))
                .border_1()
                .border_color(move || pal().border_subtle)
                .object_fit(ResizeMode::Cover),
        )
        .child(
            view()
                .test_id("attachment-remove")
                .absolute()
                .top(px(-6.0))
                .right(px(-6.0))
                .w(px(22.0))
                .h(px(22.0))
                .rounded(px(999.0))
                .items_center()
                .justify_center()
                .bg(move || pal().text_primary)
                .cursor_pointer()
                .label("移除图片")
                .on_press(move || {
                    attachments.update(|a| {
                        if index < a.len() {
                            a.remove(index);
                        }
                    })
                })
                .child(text("×").text_size(px(14.0)).text_color(move || pal().canvas)),
        )
}

/// Thumbnails of the images sent with a question, for its bubble.
pub fn sent_images(uris: Vec<String>, side: f32) -> impl IntoElement {
    view().flex_row().flex_wrap().gap(px(6.0)).children(uris.into_iter().map(move |uri| {
        image(ImageSrc::from(uri))
            .w(px(side))
            .h(px(side))
            .rounded(px(10.0))
            .object_fit(ResizeMode::Cover)
    }))
}
